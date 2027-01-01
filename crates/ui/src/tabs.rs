//! The units you have open. Each keeps its page as you left it: where you
//! had scrolled to, what you opened, its shell.

use std::path::Path;

use serde::{Deserialize, Serialize};

// ===== constants =====

/// Past this many, the one you left longest ago goes.
const MOST: usize = 8;
/// One you did not look at for this long goes.
const UNUSED_MS: i64 = 24 * 60 * 60 * 1000;

// ===== public types =====

pub struct Tabs<P> {
    open: Vec<Tab<P>>,
    /// The units whose tabs you closed, the latest last.
    closed: Vec<String>,
}

pub struct Tab<P> {
    pub slug: String,
    /// When you last looked at it, ms.
    pub used: i64,
    /// None until you show it: after a restart only the name is back.
    pub page: Option<P>,
}

/// What a sweep does with a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Its unit is closed or deferred.
    Gone,
    /// It has a place of its own in the sidebar: kept, and not counted.
    Pinned,
    /// On show, its agent at work or asking, or a shell open in it.
    Busy,
    Idle,
}

#[derive(Serialize, Deserialize)]
struct Kept {
    slug: String,
    used: i64,
}

// ===== public API =====

impl<P> Default for Tabs<P> {
    fn default() -> Self {
        Self {
            open: Vec::new(),
            closed: Vec::new(),
        }
    }
}

impl<P> Tabs<P> {
    /// The tabs there were when the app last ran.
    pub fn load(path: &Path) -> Self {
        let kept: Vec<Kept> = std::fs::read(path)
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default();
        Self {
            open: kept
                .into_iter()
                .map(|k| Tab {
                    slug: k.slug,
                    used: k.used,
                    page: None,
                })
                .collect(),
            closed: Vec::new(),
        }
    }

    /// What [`load`](Self::load) reads.
    pub fn json(&self) -> String {
        let kept: Vec<Kept> = self
            .open
            .iter()
            .map(|t| Kept {
                slug: t.slug.clone(),
                used: t.used,
            })
            .collect();
        serde_json::to_string(&kept).unwrap_or_default()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Tab<P>> {
        self.open.iter()
    }

    pub fn page(&self, slug: &str) -> Option<&P> {
        self.open.iter().find(|t| t.slug == slug)?.page.as_ref()
    }

    /// Shows `page` in the unit's tab, a new last one if it has none.
    pub fn show(&mut self, slug: &str, page: P, now: i64) {
        match self.open.iter_mut().find(|t| t.slug == slug) {
            Some(t) => (t.page, t.used) = (Some(page), now),
            None => self.open.push(Tab {
                slug: slug.to_string(),
                used: now,
                page: Some(page),
            }),
        }
    }

    /// Closes the unit's tab; whether it had one.
    pub fn close(&mut self, slug: &str) -> bool {
        let Some(i) = self.open.iter().position(|t| t.slug == slug) else {
            return false;
        };
        self.open.remove(i);
        self.closed.retain(|s| s != slug);
        self.closed.push(slug.to_string());
        true
    }

    /// The unit whose tab you closed last and did not open since.
    pub fn reopen(&mut self) -> Option<String> {
        while let Some(slug) = self.closed.pop() {
            if !self.open.iter().any(|t| t.slug == slug) {
                return Some(slug);
            }
        }
        None
    }

    /// Drops the tabs that are over; whether there were any.
    pub fn sweep(&mut self, now: i64, standing: impl Fn(&Tab<P>) -> Standing) -> bool {
        let before = self.open.len();
        self.open.retain(|t| match standing(t) {
            Standing::Gone => false,
            Standing::Idle => now - t.used < UNUSED_MS,
            Standing::Pinned | Standing::Busy => true,
        });
        let counted = |t: &&Tab<P>| standing(t) != Standing::Pinned;
        while self.open.iter().filter(counted).count() > MOST {
            let oldest = self
                .open
                .iter()
                .enumerate()
                .filter(|(_, t)| standing(t) == Standing::Idle)
                .min_by_key(|(_, t)| t.used)
                .map(|(i, _)| i);
            match oldest {
                Some(i) => self.open.remove(i),
                None => break,
            };
        }
        self.open.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(slugs: &[&str]) -> Tabs<()> {
        let mut t = Tabs::default();
        for (i, slug) in slugs.iter().enumerate() {
            t.show(slug, (), i as i64);
        }
        t
    }

    fn slugs(t: &Tabs<()>) -> Vec<&str> {
        t.iter().map(|t| t.slug.as_str()).collect()
    }

    #[test]
    fn past_the_most_the_one_left_longest_goes_unless_it_is_busy() {
        let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
        let mut t = tabs(&names);
        t.show("b", (), 20);
        t.sweep(30, |t| match t.slug.as_str() {
            "a" => Standing::Busy,
            _ => Standing::Idle,
        });
        assert_eq!(slugs(&t), ["a", "b", "d", "e", "f", "g", "h", "i"]);
        let mut t = tabs(&names);
        assert!(!t.sweep(30, |t| match t.slug.as_str() {
            "i" => Standing::Pinned,
            _ => Standing::Idle,
        }));
    }

    #[test]
    fn a_day_unused_or_a_unit_that_is_gone_ends_a_tab() {
        let mut t = tabs(&["a", "b", "c", "d"]);
        t.show("c", (), UNUSED_MS);
        t.sweep(UNUSED_MS + 10, |t| match t.slug.as_str() {
            "a" => Standing::Busy,
            "c" => Standing::Gone,
            _ => Standing::Idle,
        });
        assert_eq!(slugs(&t), ["a"]);
    }

    #[test]
    fn the_tab_closed_last_comes_back_first() {
        let mut t = tabs(&["a", "b", "c"]);
        assert!(t.close("b") && t.close("a") && !t.close("a"));
        assert_eq!(t.reopen().as_deref(), Some("a"));
        assert_eq!(t.reopen().as_deref(), Some("b"));
        assert_eq!(t.reopen(), None);
        assert_eq!(slugs(&t), ["c"]);
    }
}
