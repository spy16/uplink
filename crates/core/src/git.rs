//! The workspace kept in git: what the `.gitignore` lets through is
//! committed and, when there is a remote, rebased on the upstream and pushed.

use std::path::Path;

use crate::spawn::{self, Env};
use crate::{Error, Result, time};

// ===== public API =====

/// One pass; how many files it committed. Without a remote the commit is all
/// of it. A rebase that conflicts is undone, leaving the local commit for you
/// to reconcile.
pub fn sync(root: &Path, env: &Env) -> Result<usize> {
    let changed = git(env, root, &["status", "--porcelain"])?.lines().count();
    if changed > 0 {
        let (y, mo, d, h, mi) = time::civil_local(time::now_ms());
        let message = format!("sync: {y}-{mo:02}-{d:02} {h:02}:{mi:02}");
        git(env, root, &["add", "-A"])?;
        git(env, root, &["commit", "-q", "-m", &message])?;
    }
    if git(env, root, &["remote"])?.trim().is_empty() {
        return Ok(changed);
    }
    git(env, root, &["rev-parse", "--abbrev-ref", "@{u}"])?;
    if let Err(e) = git(env, root, &["pull", "-q", "--rebase", "--autostash"]) {
        let _ = git(env, root, &["rebase", "--abort"]);
        return Err(e);
    }
    if git(env, root, &["rev-list", "--count", "@{u}..HEAD"])?.trim() != "0" {
        git(env, root, &["push", "-q"])?;
    }
    Ok(changed)
}

/// How many files of the repository at `root` wait to be committed, and since
/// when, in ms: since the oldest of them was written, or the last commit when
/// that is later. None when nothing waits, or it is no repository.
pub fn uncommitted(root: &Path, env: &Env) -> Option<(usize, i64)> {
    let listed = git(env, root, &["status", "--porcelain", "-z", "-uall"]).ok()?;
    let mut written = Vec::new();
    let mut fields = listed.split('\0').filter(|f| !f.is_empty());
    while let Some(entry) = fields.next() {
        // A rename also says where it was.
        if entry.starts_with('R') || entry.starts_with('C') {
            fields.next();
        }
        let file = root.join(entry.get(3..).unwrap_or_default());
        let at = std::fs::metadata(file).and_then(|m| m.modified()).ok();
        let at = at.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        written.push(at.map_or(i64::MAX, |d| d.as_millis() as i64));
    }
    let oldest = *written.iter().min()?;
    let last = git(env, root, &["log", "-1", "--format=%ct"]).ok();
    let last = last.and_then(|s| s.trim().parse::<i64>().ok());
    let since = oldest.max(last.unwrap_or(0) * 1000).min(time::now_ms());
    Some((written.len(), since))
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

    #[test]
    fn without_a_remote_it_commits_and_changes_wait_since_the_last_commit() {
        let tmp = std::env::temp_dir().join(format!("uplink-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        assert_eq!(uncommitted(&tmp, &env()), None, "no repository");
        git(&env(), &tmp, &["init", "-q"]).unwrap();
        std::fs::write(tmp.join("a b.md"), "one\n").unwrap();
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(9 * 86_400);
        let file = std::fs::File::options()
            .write(true)
            .open(tmp.join("a b.md"))
            .unwrap();
        file.set_modified(long_ago).unwrap();
        let days = |since: i64| (time::now_ms() - since) / 86_400_000;
        let (files, since) = uncommitted(&tmp, &env()).unwrap();
        assert_eq!((files, days(since)), (1, 9));

        assert_eq!(sync(&tmp, &env()).unwrap(), 1);
        assert_eq!(uncommitted(&tmp, &env()), None);
        std::fs::write(tmp.join("a b.md"), "changed\n").unwrap();
        file.set_modified(long_ago).unwrap();
        let (_, since) = uncommitted(&tmp, &env()).unwrap();
        assert_eq!(days(since), 0, "it cannot wait longer than the last commit");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
