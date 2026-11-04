//! The queue — what needs you, longest-ignored first.
//!
//! This is the product, so it lives in core rather than in whatever is
//! drawing it. The ordering key is **when you last looked**, not when the
//! unit was created: a thing you keep skipping rises, and a thing you just
//! touched sinks, which is the behaviour hopping through a list needs.
//!
//! Last-seen is per-machine and churns every time you hop, so it lives in
//! `.uplink/` — unlike `working`, which a hook writes from outside the app and
//! the watcher has to see.

use crate::unit::{Turn, Unit};

// ===== public types =====

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// Yours now — the ring you hop through.
    OnYou,
    /// An agent is mid-turn.
    Working,
    /// Someone else owes you the next task.
    Owed,
    /// Put down until a time, or indefinitely.
    Deferred,
    /// A standing unit that does not want you right now.
    Pinned,
}

pub struct Entry {
    pub unit: Unit,
    pub turn: Turn,
    pub lane: Lane,
    /// Its agent's session is up.
    pub live: bool,
    /// When you last looked at it; `None` means never, which sorts first.
    pub seen: Option<i64>,
}

#[derive(Default)]
pub struct Queue {
    pub on_you: Vec<Entry>,
    pub working: Vec<Entry>,
    pub owed: Vec<Entry>,
    pub deferred: Vec<Entry>,
    pub pinned: Vec<Entry>,
}

// ===== public API =====

impl Queue {
    /// Sorts every unit into its lane. `live` answers whether a unit's session
    /// is actually running — without it a crashed session would hold a unit in
    /// `working` forever.
    pub fn build(
        units: Vec<Unit>,
        seen: impl Fn(&str) -> Option<i64>,
        live: impl Fn(&Unit) -> bool,
    ) -> Self {
        let mut q = Queue::default();
        for unit in units {
            let live = live(&unit);
            let turn = unit.turn(live);
            let lane = match &turn {
                Turn::Done => continue,
                // Idle at its prompt is where a standing unit lives, not a
                // turn of yours.
                Turn::You | Turn::Waiting(_) if unit.pinned() && !unit.calls_you() => Lane::Pinned,
                Turn::Agent => Lane::Working,
                Turn::Waiting(_) => Lane::Owed,
                Turn::Clock => Lane::Deferred,
                Turn::You => Lane::OnYou,
            };
            let entry = Entry {
                seen: seen(&unit.slug),
                unit,
                turn,
                lane,
                live,
            };
            match lane {
                Lane::OnYou => q.on_you.push(entry),
                Lane::Working => q.working.push(entry),
                Lane::Owed => q.owed.push(entry),
                Lane::Deferred => q.deferred.push(entry),
                Lane::Pinned => q.pinned.push(entry),
            }
        }
        for lane in [&mut q.on_you, &mut q.working, &mut q.owed] {
            lane.sort_by_key(|e| e.seen.unwrap_or(0));
        }
        // Deferred reads as a calendar, so it is ordered by return date; the
        // ones with no date sit at the end because nothing brings them back.
        q.deferred
            .sort_by_key(|e| e.unit.until().unwrap_or(i64::MAX));
        q
    }

    /// The next thing to look at, which is the whole point of `⌘⇧J`.
    pub fn next(&self) -> Option<&Entry> {
        self.on_you.first()
    }

    pub fn len(&self) -> usize {
        self.on_you.len()
            + self.working.len()
            + self.owed.len()
            + self.deferred.len()
            + self.pinned.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
