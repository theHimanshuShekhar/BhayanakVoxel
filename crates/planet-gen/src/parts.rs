//! Throwaway (#787): where the time of making a brick goes, by kind of work.
//!
//! Off unless [`enable`] is called, which only the `far_cost` example does: a [`Scope`] then does
//! nothing but read one flag, and no brick is different either way. Each thread counts its own.
//! A scope is booked its **own** time: what the scopes inside it took is booked to them. The clock
//! is the wall clock, so read the figures on a machine that does nothing else.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

/// Kinds of work. The first two are what a surface skin would surely remove; the next three it
/// might.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Plain ground: heights, Material and filling a brick, with no river, lake, Formation or
    /// Cave near.
    Ground,
    /// Deciding that a brick is all air or all one solid thing, without filling it.
    Proof,
    /// Looking for water, Formations or Caves near a brick, and finding none.
    Search,
    /// Filling a brick that has a river or lake near.
    WetGround,
    /// Filling a brick that has a Formation or a Cave near.
    CarvedGround,
    Plants,
    /// Formations, Caves and crystals.
    Formations,
    Water,
    /// Answers about a brick outside the family being made (only `far_cost` books this).
    Beside,
    /// Whatever is in none of the others.
    Rest,
}

/// The number of [`Part`]s.
pub const PARTS: usize = 10;

static ENABLED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static TOTALS: Cell<[u64; PARTS]> = const { Cell::new([0; PARTS]) };
    /// Nanoseconds of the scopes inside the one that is open.
    static INSIDE: Cell<u64> = const { Cell::new(0) };
    /// An open [`whole`] scope: the scopes inside it count nothing.
    static SEALED: Cell<bool> = const { Cell::new(false) };
}

pub fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
}

/// This thread's nanoseconds by part since the last take.
pub fn take() -> [u64; PARTS] {
    TOTALS.replace([0; PARTS])
}

/// Counts from here to its drop.
#[must_use]
pub struct Scope(Option<Open>);

struct Open {
    part: Part,
    began: Instant,
    outside: u64,
    seals: bool,
}

fn open(part: Part, seals: bool) -> Scope {
    if !ENABLED.load(Ordering::Relaxed) || SEALED.get() {
        return Scope(None);
    }
    SEALED.set(seals);
    Scope(Some(Open {
        part,
        began: Instant::now(),
        outside: INSIDE.replace(0),
        seals,
    }))
}

/// A scope of `part`.
pub fn scope(part: Part) -> Scope {
    open(part, false)
}

/// A scope of `part` that has everything done inside it, whatever scopes are in there.
pub fn whole(part: Part) -> Scope {
    open(part, true)
}

impl Scope {
    /// Books this scope's own time, all of it, to `part` instead.
    pub fn book(&mut self, part: Part) {
        if let Some(open) = &mut self.0 {
            open.part = part;
        }
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        let Some(open) = self.0.take() else { return };
        let took = u64::try_from(open.began.elapsed().as_nanos()).unwrap_or(u64::MAX);
        let mut totals = TOTALS.get();
        totals[open.part as usize] += took.saturating_sub(INSIDE.get());
        TOTALS.set(totals);
        INSIDE.set(open.outside + took);
        if open.seals {
            SEALED.set(false);
        }
    }
}
