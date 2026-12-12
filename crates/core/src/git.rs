//! The workspace kept in its git remote: what the `.gitignore` lets through
//! is committed, rebased on the upstream and pushed.

use std::path::Path;

use crate::spawn::{self, Env};
use crate::{Error, Result, time};

// ===== public API =====

/// One pass; how many files it committed. A rebase that conflicts is undone,
/// leaving the local commit for you to reconcile.
pub fn sync(root: &Path, env: &Env) -> Result<usize> {
    git(env, root, &["rev-parse", "--abbrev-ref", "@{u}"])?;
    let changed = git(env, root, &["status", "--porcelain"])?.lines().count();
    if changed > 0 {
        let (y, mo, d, h, mi) = time::civil_local(time::now_ms());
        let message = format!("sync: {y}-{mo:02}-{d:02} {h:02}:{mi:02}");
        git(env, root, &["add", "-A"])?;
        git(env, root, &["commit", "-q", "-m", &message])?;
    }
    if let Err(e) = git(env, root, &["pull", "-q", "--rebase", "--autostash"]) {
        let _ = git(env, root, &["rebase", "--abort"]);
        return Err(e);
    }
    if git(env, root, &["rev-list", "--count", "@{u}..HEAD"])?.trim() != "0" {
        git(env, root, &["push", "-q"])?;
    }
    Ok(changed)
}

// ===== private =====

/// Stdout; on failure, the last line git wrote to stderr.
fn git(env: &Env, dir: &Path, args: &[&str]) -> Result<String> {
    let out = spawn::command("git", env)
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| Error::Git(e.to_string()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let line = stderr.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("");
        return Err(Error::Git(line.trim().to_string()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn env() -> Env {
        [
            ("GIT_AUTHOR_NAME", "t"),
            ("GIT_AUTHOR_EMAIL", "t@t"),
            ("GIT_COMMITTER_NAME", "t"),
            ("GIT_COMMITTER_EMAIL", "t@t"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    fn clone(remote: &Path, to: &Path) -> PathBuf {
        let parent = to.parent().unwrap();
        git(
            &env(),
            parent,
            &[
                "clone",
                "-q",
                remote.to_str().unwrap(),
                to.to_str().unwrap(),
            ],
        )
        .unwrap();
        to.to_path_buf()
    }

    #[test]
    fn sync_pushes_changes_and_undoes_a_conflicting_rebase() {
        let tmp = std::env::temp_dir().join(format!("uplink-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let remote = tmp.join("remote.git");
        git(
            &env(),
            &tmp,
            &["init", "-q", "--bare", "-b", "main", "remote.git"],
        )
        .unwrap();
        let a = clone(&remote, &tmp.join("a"));
        std::fs::write(a.join("n.md"), "one\n").unwrap();
        git(&env(), &a, &["add", "-A"]).unwrap();
        git(&env(), &a, &["commit", "-qm", "init"]).unwrap();
        git(&env(), &a, &["push", "-q", "-u", "origin", "main"]).unwrap();
        let b = clone(&remote, &tmp.join("b"));

        std::fs::write(a.join("n.md"), "from a\n").unwrap();
        assert_eq!(sync(&a, &env()).unwrap(), 1);
        std::fs::write(b.join("n.md"), "from b\n").unwrap();
        assert!(sync(&b, &env()).is_err());
        assert!(!b.join(".git/rebase-merge").exists());
        assert_eq!(std::fs::read_to_string(b.join("n.md")).unwrap(), "from b\n");

        std::fs::write(a.join("other.md"), "x\n").unwrap();
        sync(&a, &env()).unwrap();
        let log = git(&env(), &remote, &["log", "--oneline"]).unwrap();
        assert_eq!(log.lines().count(), 3);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
