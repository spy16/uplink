//! The review loop: which open PRs it picks up on its own, from
//! `[reviews.auto]` in the workspace's config.
//!
//! ```toml
//! [reviews.auto]
//! approve = true
//! max_live = 3
//! search_secs = 300
//! since = "2026-12-07"
//! bots = false
//! [[reviews.auto.rule]]
//! repos = ["feed", "web"]
//! authors = ["alex"]
//! paths = ["proto/**"]
//! ```

use std::collections::BTreeSet;

use globset::{GlobBuilder, GlobSetBuilder};
use serde::Deserialize;

// ===== constants =====

const MAX_LIVE: usize = 3;
const SEARCH_SECS: u64 = 300;

// ===== public types =====

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Auto {
    /// May approve a clean PR on its own; else approvals wait for you.
    pub approve: bool,
    /// Auto reviews waiting on a first draft or a redraft at once.
    pub max_live: usize,
    /// The least time between two searches for PRs to pick up.
    pub search_secs: u64,
    /// `YYYY-MM-DD`: a PR last updated before it is never picked up.
    pub since: Option<String>,
    /// Whether PRs that bots open are picked up.
    pub bots: bool,
    pub rule: Vec<Rule>,
}

/// Matches a PR when every field it sets matches.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Rule {
    /// `repo` under `[github] org`, or `owner/repo`. None set means every
    /// repo of the org.
    pub repos: Vec<String>,
    pub authors: Vec<String>,
    /// Globs over the PR's changed files; one file matching is enough.
    pub paths: Vec<String>,
}

// ===== public API =====

impl Auto {
    /// Search qualifiers that between them find every PR a rule can match:
    /// one per repo, else one per author within the org.
    pub fn scopes(&self, org: Option<&str>) -> Vec<String> {
        let mut out = BTreeSet::new();
        for r in &self.rule {
            if !r.repos.is_empty() {
                out.extend(
                    r.repos
                        .iter()
                        .filter_map(|repo| full(repo, org))
                        .map(|f| format!("repo:{f}")),
                );
            } else if let Some(org) = org {
                if r.authors.is_empty() {
                    out.insert(format!("org:{org}"));
                }
                out.extend(r.authors.iter().map(|a| format!("org:{org} author:{a}")));
            }
        }
        out.into_iter().collect()
    }

    /// The first rule that matches `key` by `author` changing `files`,
    /// numbered from 1. `files` is `None` when they were not fetched.
    pub fn rule_for(
        &self,
        key: &str,
        author: &str,
        files: Option<&[String]>,
        org: Option<&str>,
    ) -> Option<usize> {
        self.rule
            .iter()
            .position(|r| r.covers(key, author, org) && r.touches(files))
            .map(|i| i + 1)
    }

    /// Whether only `key`'s files can tell if a rule matches it.
    pub fn wants_files(&self, key: &str, author: &str, org: Option<&str>) -> bool {
        self.rule
            .iter()
            .any(|r| !r.paths.is_empty() && r.covers(key, author, org))
    }
}

impl Rule {
    /// Whether the PR's repo and author match.
    pub fn covers(&self, key: &str, author: &str, org: Option<&str>) -> bool {
        let Some((repo, _)) = key.rsplit_once('#') else {
            return false;
        };
        let repo_ok = if self.repos.is_empty() {
            let owner = repo.split('/').next().unwrap_or_default();
            org.is_some_and(|o| owner.eq_ignore_ascii_case(o))
        } else {
            self.repos
                .iter()
                .any(|r| full(r, org).is_some_and(|f| f.eq_ignore_ascii_case(repo)))
        };
        repo_ok
            && (self.authors.is_empty()
                || self.authors.iter().any(|a| a.eq_ignore_ascii_case(author)))
    }

    /// Whether one of `files` matches a glob; true when the rule names none.
    pub fn touches(&self, files: Option<&[String]>) -> bool {
        if self.paths.is_empty() {
            return true;
        }
        let Some(files) = files else { return false };
        let mut set = GlobSetBuilder::new();
        for p in &self.paths {
            if let Ok(g) = GlobBuilder::new(p).literal_separator(true).build() {
                set.add(g);
            }
        }
        set.build()
            .is_ok_and(|set| files.iter().any(|f| set.is_match(f)))
    }
}

impl Default for Auto {
    fn default() -> Self {
        Self {
            approve: false,
            max_live: MAX_LIVE,
            search_secs: SEARCH_SECS,
            since: None,
            bots: false,
            rule: Vec::new(),
        }
    }
}

// ===== private =====

/// `owner/repo` for a repo as a rule names it.
fn full(repo: &str, org: Option<&str>) -> Option<String> {
    if repo.contains('/') {
        Some(repo.to_string())
    } else {
        org.map(|o| format!("{o}/{repo}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORG: Option<&str> = Some("acme");

    fn rule(repos: &[&str], authors: &[&str], paths: &[&str]) -> Rule {
        let own = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
        Rule {
            repos: own(repos),
            authors: own(authors),
            paths: own(paths),
        }
    }

    #[test]
    fn a_rule_matches_when_every_field_it_sets_matches() {
        let repos = rule(&["feed", "other/web"], &[], &[]);
        assert!(repos.covers("acme/feed#1", "anyone", ORG));
        assert!(repos.covers("other/web#1", "anyone", ORG), "owner/repo");
        assert!(repos.covers("Acme/MDP#1", "anyone", ORG), "any case");
        assert!(!repos.covers("acme/web#1", "anyone", ORG));
        assert!(
            !repos.covers("acme/feed#1", "anyone", None),
            "a bare repo needs the org"
        );

        let both = rule(&["feed"], &["alex"], &[]);
        assert!(both.covers("acme/feed#1", "Alex", ORG));
        assert!(!both.covers("acme/feed#1", "bob", ORG));
        assert!(!both.covers("acme/web#1", "alex", ORG));

        let authors = rule(&[], &["alex"], &[]);
        assert!(authors.covers("acme/anything#1", "alex", ORG));
        assert!(
            !authors.covers("elsewhere/x#1", "alex", ORG),
            "the org's repos only"
        );
        assert!(!authors.covers("acme/x#1", "alex", None));
    }

    #[test]
    fn paths_match_a_changed_file_by_glob() {
        let paths = rule(&["feed"], &[], &["proto/**", "migrations/*.sql"]);
        let files = |f: &[&str]| f.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(paths.touches(Some(&files(&["src/a.rs", "proto/v1/order.proto"]))));
        assert!(paths.touches(Some(&files(&["migrations/001.sql"]))));
        assert!(
            !paths.touches(Some(&files(&["migrations/old/001.sql"]))),
            "* stays in a folder"
        );
        assert!(!paths.touches(Some(&files(&["src/proto.rs"]))));
        assert!(!paths.touches(None), "files unknown");
        assert!(rule(&["feed"], &[], &[]).touches(None));

        let auto = Auto {
            rule: vec![paths, rule(&[], &["alex"], &[])],
            ..Auto::default()
        };
        assert!(auto.wants_files("acme/feed#1", "bob", ORG));
        assert_eq!(auto.rule_for("acme/feed#1", "bob", None, ORG), None);
        let proto = files(&["proto/x.proto"]);
        assert_eq!(
            auto.rule_for("acme/feed#1", "bob", Some(&proto), ORG),
            Some(1)
        );
        assert_eq!(auto.rule_for("acme/feed#1", "alex", None, ORG), Some(2));
    }

    #[test]
    fn scopes_search_each_repo_else_each_author_in_the_org() {
        let auto = Auto {
            rule: vec![
                rule(&["feed", "web"], &["alex"], &[]),
                rule(&["feed"], &[], &[]),
                rule(&[], &["bob"], &[]),
            ],
            ..Auto::default()
        };
        assert_eq!(
            auto.scopes(ORG),
            ["org:acme author:bob", "repo:acme/web", "repo:acme/feed"]
        );
        assert!(Auto::default().scopes(ORG).is_empty());
    }
}
