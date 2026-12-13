//! The queue — what needs you, and in what order.
//!
//! This is the product, so it lives in core rather than in whatever is
//! drawing it. What is on you is an [`Item`], and [`order`] sorts items for
//! every view: what cannot wait, then what you have not opened since it
//! became yours, then the rest by **when you last looked** — a thing you
//! keep skipping rises, and a thing you just touched sinks.
//!
//! Last-seen is per-machine and churns every time you hop, so it lives in
//! `.uplink/` — unlike `working`, which a hook writes from outside the app and
//! the watcher has to see.

use uplink_md::Mark;

use crate::unit::{Turn, Unit};

// ===== public types =====

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// Yours now — the ring you hop through.
    OnYou,
    /// Someone else owes you the next task.
    Owed,
    /// Put down until a time, or indefinitely.
    Deferred,
    /// A standing unit that does not want you right now.
    Pinned,
}

/// Why an item is where it is among what is on you. In order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Focus {
    /// An agent on a dialog, or a task marked urgent or blocked.
    Now,
    /// Not opened since it became yours.
    New,
    Seen,
}

/// One thing for you to do — a `@you` task, or an agent's dialog — as
/// [`order`] reads it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Item {
    pub mark: Option<Mark>,
    /// Its agent is on a dialog.
    pub asking: bool,
    /// When it became yours, ms.
    pub since: Option<i64>,
    /// When you last opened its unit; `None` means never.
    pub seen: Option<i64>,
}

pub struct Entry {
    pub unit: Unit,
    pub turn: Turn,
    pub lane: Lane,
    /// Its agent's session is up.
    pub live: bool,
    /// What the unit waits on.
    pub item: Item,
}

#[derive(Default)]
pub struct Queue {
    pub on_you: Vec<Entry>,
    pub owed: Vec<Entry>,
    pub deferred: Vec<Entry>,
    pub pinned: Vec<Entry>,
}

// ===== public API =====

impl Entry {
    /// Its agent is mid-turn.
    pub fn working(&self) -> bool {
        self.turn == Turn::Agent
    }
}

/// Sorts what is on you: [`Focus::Now`] with dialogs first, then urgent,
/// then blocked; [`Focus::New`] and those by longest waiting; [`Focus::Seen`]
/// by longest since you looked.
pub fn order<T>(items: &mut [T], item: impl Fn(&T) -> Item) {
    items.sort_by_key(|t| item(t).rank());
}

impl Item {
    /// It changed after you last opened its unit.
    pub fn unread(&self) -> bool {
        self.since > self.seen
    }

    pub fn focus(&self) -> Focus {
        match self.mark {
            _ if self.asking => Focus::Now,
            Some(Mark::Urgent | Mark::Blocked) => Focus::Now,
            _ if self.unread() => Focus::New,
            _ => Focus::Seen,
        }
    }

    fn rank(&self) -> (Focus, u8, i64) {
        let focus = self.focus();
        let weight = match self.mark {
            _ if self.asking => 0,
            Some(Mark::Urgent) => 1,
            _ => 2,
        };
        let age = match focus {
            Focus::Seen => self.seen,
            Focus::Now | Focus::New => self.since,
        };
        (focus, weight, age.unwrap_or(0))
    }
}

impl Queue {
    /// Sorts every unit into its lane. `live` answers whether a unit's session
    /// is actually running — without it a crashed session would hold a unit in
    /// `working` forever.
    pub fn build(
        units: Vec<Unit>,
        seen: impl Fn(&str) -> Option<i64>,
        changed: impl Fn(&Unit) -> Option<i64>,
        live: impl Fn(&Unit) -> bool,
    ) -> Self {
        let mut q = Queue::default();
        for unit in units {
            let live = live(&unit);
            let turn = unit.turn(live);
            // A unit whose agent is mid-turn stays in the lane it will be in
            // when the turn ends.
            let after = match turn {
                Turn::Agent => unit.turn(false),
                ref t => t.clone(),
            };
            let lane = match &after {
                Turn::Done => continue,
                // Idle at its prompt is where a standing unit lives, not a
                // turn of yours.
                Turn::You | Turn::Waiting(_) if unit.pinned() && !unit.calls_you() => Lane::Pinned,
                Turn::Waiting(_) => Lane::Owed,
                Turn::Clock => Lane::Deferred,
                Turn::You | Turn::Agent => Lane::OnYou,
            };
            let entry = Entry {
                item: Item {
                    mark: unit.mark(),
                    asking: live && unit.asking(),
                    since: changed(&unit),
                    seen: seen(&unit.slug),
                },
                unit,
                turn,
                lane,
                live,
            };
            match lane {
                Lane::OnYou => q.on_you.push(entry),
                Lane::Owed => q.owed.push(entry),
                Lane::Deferred => q.deferred.push(entry),
                Lane::Pinned => q.pinned.push(entry),
            }
        }
        order(&mut q.on_you, |e| e.item);
        q.owed.sort_by_key(|e| e.item.seen.unwrap_or(0));
        // Deferred reads as a calendar, so it is ordered by return date; the
        // ones with no date sit at the end because nothing brings them back.
        q.deferred
            .sort_by_key(|e| e.unit.until().unwrap_or(i64::MAX));
        for lane in [&mut q.on_you, &mut q.owed, &mut q.deferred, &mut q.pinned] {
            lane.sort_by_key(Entry::working);
        }
        q
    }

    /// The next thing to look at, which is the whole point of `⌘⇧J`.
    pub fn next(&self) -> Option<&Entry> {
        self.on_you.iter().find(|e| !e.working())
    }

    pub fn len(&self) -> usize {
        self.on_you.len() + self.owed.len() + self.deferred.len() + self.pinned.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_cannot_wait_then_unread_then_longest_ignored() {
        let item = |mark, asking, since, seen| Item {
            mark,
            asking,
            since: Some(since),
            seen,
        };
        let mut items = vec![
            ("seen-lately", item(None, false, 10, Some(90))),
            (
                "seen-long-ago",
                item(Some(Mark::Deploy), false, 10, Some(20)),
            ),
            ("new", item(None, false, 50, Some(40))),
            (
                "new-waiting-longer",
                item(Some(Mark::Merge), false, 30, None),
            ),
            ("blocked", item(Some(Mark::Blocked), false, 5, Some(80))),
            ("urgent", item(Some(Mark::Urgent), false, 60, Some(70))),
            (
                "urgent-waiting-longer",
                item(Some(Mark::Urgent), false, 6, None),
            ),
            ("asking", item(None, true, 99, Some(99))),
        ];
        order(&mut items, |(_, i)| *i);

        let names: Vec<&str> = items.iter().map(|(n, _)| *n).collect();
        assert_eq!(
            names,
            [
                "asking",
                "urgent-waiting-longer",
                "urgent",
                "blocked",
                "new-waiting-longer",
                "new",
                "seen-long-ago",
                "seen-lately",
            ]
        );
        let focus: Vec<Focus> = items.iter().map(|(_, i)| i.focus()).collect();
        assert_eq!(focus[3..6], [Focus::Now, Focus::New, Focus::New]);
    }
}
