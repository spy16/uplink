//! Checkouts — a unit's working copy of a repo.
//!
//! A checkout is a git worktree of a canonical clone, one branch for its whole
//! life, under `.uplink/checkouts/<slug>/`: outside `units/`, so closing a unit
//! never deletes unpushed work with its scratch files, and gitignored, because
//! it is large and machine-local. Its branch is the unit's slug, or
//! `<slug>-<label>` for a second line of work in the same repo.
//!
//! Every checkout starts from a fresh fetch of the remote's default branch.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::spawn::{self, Env};
use crate::unit;
use crate::{Error, Result};

// ===== constants =====

/// Under `.uplink/`.
pub const DIR: &str = "checkouts";
/// Clones uplink made itself, for repos `[paths]` does not name. Under `.uplink/`.
pub const REPOS: &str = "repos";
/// Between a repo and its label in a checkout's folder name: never in a slug,
/// never in a GitHub repo name.
const LABEL_SEP: char = '@';

// ===== public types =====

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Checkout {
    pub repo: String,
    pub branch: String,
    pub path: PathBuf,
    /// Uncommitted changes in it.
    pub dirty: bool,
}

// ===== public API =====

/// Where a unit's checkouts live — also what its agent is given access to.
pub fn dir(internal: &Path, slug: &str) -> PathBuf {
    internal.join(DIR).join(slug)
}

/// The unit's checkout of `clone` (a repo called `repo`), created off a fresh
/// fetch if it does not exist yet. `label` names a second line of work.
pub fn create(
    internal: &Path,
    clone: &Path,
    repo: &str,
    slug: &str,
    label: Option<&str>,
    env: &Env,
) -> Result<Checkout> {
    let label = label.map(unit::slugify).filter(|l| !l.is_empty());
    let (leaf, branch) = match &label {
        Some(l) => (format!("{repo}{LABEL_SEP}{l}"), format!("{slug}-{l}")),
        None => (repo.to_string(), slug.to_string()),
    };
    let path = dir(internal, slug).join(&leaf);
    if !path.exists() {
        git(env, clone, &["fetch", "--quiet", "origin"])?;
        // A checkout folder deleted by hand is still registered in the clone.
        git(env, clone, &["worktree", "prune"])?;
        let base = default_branch(clone, env)?;
        let at = path.display().to_string();
        let head = format!("refs/heads/{branch}");
        let exists = git(env, clone, &["rev-parse", "--verify", "--quiet", &head]).is_ok();
        // --no-track: a new branch must not take the default branch as its
        // upstream, or a bare `git push` is pointed at main.
        let made = if exists {
            git(env, clone, &["worktree", "add", "--quiet", &at, &branch])
        } else {
            let new = [
                "worktree",
                "add",
                "--quiet",
                "--no-track",
                "-b",
                &branch,
                &at,
                &base,
            ];
            git(env, clone, &new)
        };
        made.map_err(|e| match e {
            Error::Invalid { value, .. } if value.contains("already") => Error::Invalid {
                what: format!("branch {branch}"),
                value: "already checked out elsewhere — use another --label".into(),
            },
            e => e,
        })?;
    }
    read(&path, repo, env)
}

/// Every checkout a unit has.
pub fn list(internal: &Path, slug: &str, env: &Env) -> Vec<Checkout> {
    let Ok(entries) = std::fs::read_dir(dir(internal, slug)) else {
        return Vec::new();
    };
    let mut out: Vec<Checkout> = entries
        .flatten()
        .filter(|e| e.path().join(".git").exists())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let repo = name.split(LABEL_SEP).next()?.to_string();
            read(&e.path(), &repo, env).ok()
        })
        .collect();
    out.sort_by(|a, b| a.branch.cmp(&b.branch));
    out
}

/// Removes a closed unit's checkouts that hold nothing git could lose: clean,
/// and every commit on some remote branch — its own, or the default branch it
/// merged into after its own was deleted. A squash merge leaves its commits
/// nowhere else, so that checkout stays. The branch stays either way. Returns
/// the ones it kept.
pub fn release(internal: &Path, slug: &str, env: &Env) -> Vec<Checkout> {
    let mut kept = Vec::new();
    for c in list(internal, slug, env) {
        let _ = git(env, &c.path, &["fetch", "--quiet", "--prune", "origin"]);
        let pushed = git(env, &c.path, &["branch", "--remotes", "--contains", "HEAD"])
            .is_ok_and(|b| !b.trim().is_empty());
        let at = c.path.display().to_string();
        if c.dirty || !pushed || git(env, &c.path, &["worktree", "remove", &at]).is_err() {
            kept.push(c);
        }
    }
    if kept.is_empty() {
        let _ = std::fs::remove_dir(dir(internal, slug));
    }
    kept
}

// ===== private =====

fn read(path: &Path, repo: &str, env: &Env) -> Result<Checkout> {
    let branch = match git(env, path, &["branch", "--show-current"])?.trim() {
        "" => "(detached)".to_string(),
        b => b.to_string(),
    };
    let dirty = !git(env, path, &["status", "--porcelain"])?
        .trim()
        .is_empty();
    Ok(Checkout {
        repo: repo.to_string(),
        branch,
        path: path.to_path_buf(),
        dirty,
    })
}

/// `origin/<default>`, asked of the remote: a recorded one goes stale when a
/// repo renames its default branch.
fn default_branch(clone: &Path, env: &Env) -> Result<String> {
    git(env, clone, &["remote", "set-head", "origin", "--auto"])?;
    let head = git(
        env,
        clone,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    )?;
    Ok(head.trim().to_string())
}

fn git(env: &Env, dir: &Path, args: &[&str]) -> Result<String> {
    let out = spawn::command("git", env)
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|e| Error::Invalid {
            what: "git".into(),
            value: e.to_string(),
        })?;
    if !out.status.success() {
        return Err(Error::Invalid {
            what: format!("git {}", args.first().unwrap_or(&"")),
            value: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    fn sh(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            ok.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&ok.stderr)
        );
    }

    #[test]
    fn a_checkout_is_a_fresh_branch_and_closing_keeps_unpushed_work() {
        let tmp = std::env::temp_dir().join(format!("uplink-checkout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let (origin, clone, internal) =
            (tmp.join("origin"), tmp.join("clone"), tmp.join(".uplink"));
        std::fs::create_dir_all(&origin).unwrap();
        sh(&origin, &["init", "--quiet", "--initial-branch=main"]);
        sh(
            &origin,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "root",
            ],
        );
        sh(
            &tmp,
            &[
                "clone",
                "--quiet",
                origin.to_str().unwrap(),
                clone.to_str().unwrap(),
            ],
        );

        let c = create(&internal, &clone, "feed", "candle-gap", None, &Env::new()).unwrap();
        assert_eq!(c.branch, "candle-gap");
        assert_eq!(c.path, internal.join(DIR).join("candle-gap").join("feed"));
        let second = create(
            &internal,
            &clone,
            "feed",
            "candle-gap",
            Some("Consumer cutover"),
            &Env::new(),
        )
        .unwrap();
        assert_eq!(second.branch, "candle-gap-consumer-cutover");
        assert_eq!(
            create(&internal, &clone, "feed", "candle-gap", None, &Env::new()).unwrap(),
            c,
            "idempotent"
        );
        assert_eq!(list(&internal, "candle-gap", &Env::new()).len(), 2);

        std::fs::write(c.path.join("wip.txt"), "x").unwrap();
        sh(
            &second.path,
            &["push", "--quiet", "origin", "candle-gap-consumer-cutover"],
        );
        let kept = release(&internal, "candle-gap", &Env::new());
        let kept: Vec<_> = kept.iter().map(|k| k.branch.as_str()).collect();
        assert_eq!(
            kept,
            ["candle-gap"],
            "the dirty one stays, the pushed one goes"
        );
        assert!(!second.path.exists());
        std::fs::remove_dir_all(&tmp).ok();
    }
}
