//! Throwaway (#562, GPU trees trial): where the time of the Plants goes. Not for main.
//!
//! Each thread keeps one clock. A [`scope`] gives the time from now on to a kind of Plant and a
//! stage, and gives the clock back to the scope outside when it drops, so every second is counted
//! once. With [`MODE`] at [`OFF`] a scope costs one atomic load.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Instant;

pub const OFF: u8 = 0;
pub const TIMED: u8 = 1;
/// [`TIMED`], and each tree's Voxel-part tests are run again, a part of the work at a time. The
/// totals of such a run are not used.
pub const REPLAY: u8 = 2;

pub static MODE: AtomicU8 = AtomicU8::new(OFF);
/// Turns the bark's relief off, for the replay that measures it.
pub static NO_RELIEF: AtomicBool = AtomicBool::new(false);

/// Trees (giants, trees, middle storey), ground cover's Plants, hanging and water Plants, and
/// grass blades, which are ground cover without shapes.
pub const KINDS: usize = 4;
pub const TREES: usize = 0;
pub const COVER: usize = 1;
pub const WATER: usize = 2;
pub const BLADES: usize = 3;

pub const STAGES: usize = 11;
pub const TERRAIN: usize = 0;
pub const FIND: usize = 1;
pub const GROW: usize = 2;
pub const CHOOSE: usize = 3;
pub const TEST: usize = 4;
pub const REST: usize = 5;
/// The candidates of a cube and the ground under each (a part of finding).
pub const SITES: usize = 6;
/// What a tree's place does to its shape: its neighbours and the ground (a part of growing).
pub const HABIT: usize = 7;
/// Not Plant work: what the loader asks about a brick and its children ([`ANSWERS`]), the water
/// entries, and the crystals.
pub const ANSWERS: usize = 8;
pub const ENTRY: usize = 9;
pub const CRYSTALS: usize = 10;

#[derive(Clone, Copy, Default, Debug)]
pub struct Counts {
    /// Calls of `claim_plants` with a Plant near.
    pub bricks: u64,
    /// Calls of `claim_plants` with a part near.
    pub bricks_with_parts: u64,
    pub plants: u64,
    pub parts: u64,
    /// Voxels in the parts' own spheres: the pairs that a GPU would look at.
    pub pairs: u64,
    /// Of those, the ones that reach the shape test.
    pub tests: u64,
    pub hits: u64,
    pub cubes_found: u64,
    pub cubes_made: u64,
    pub grown: u64,
}

/// The seconds of the replays: the list alone, shape without bark relief, shape, shape and holes,
/// that and the Material.
pub const REPLAYS: usize = 5;

#[derive(Clone, Copy, Default, Debug)]
pub struct Stats {
    pub secs: [[f64; STAGES]; KINDS],
    pub counts: [Counts; KINDS],
    pub replay: [[f64; REPLAYS]; KINDS],
}

impl Stats {
    pub fn add(&mut self, other: &Stats) {
        for k in 0..KINDS {
            for (a, b) in self.secs[k].iter_mut().zip(other.secs[k]) {
                *a += b;
            }
            for (a, b) in self.replay[k].iter_mut().zip(other.replay[k]) {
                *a += b;
            }
            let (a, b) = (&mut self.counts[k], other.counts[k]);
            a.bricks += b.bricks;
            a.bricks_with_parts += b.bricks_with_parts;
            a.plants += b.plants;
            a.parts += b.parts;
            a.pairs += b.pairs;
            a.tests += b.tests;
            a.hits += b.hits;
            a.cubes_found += b.cubes_found;
            a.cubes_made += b.cubes_made;
            a.grown += b.grown;
        }
    }
}

struct Clock {
    /// The kind of Plant, and the stage, that has the time now.
    now: (usize, Option<usize>),
    mark: Instant,
    stats: Stats,
}

impl Clock {
    fn turn(&mut self, to: (usize, Option<usize>)) -> (usize, Option<usize>) {
        let at = Instant::now();
        if let (kind, Some(stage)) = self.now {
            self.stats.secs[kind][stage] += at.duration_since(self.mark).as_secs_f64();
        }
        self.mark = at;
        std::mem::replace(&mut self.now, to)
    }
}

thread_local! {
    static CLOCK: RefCell<Clock> = RefCell::new(Clock {
        now: (TREES, None),
        mark: Instant::now(),
        stats: Stats::default(),
    });
}

pub struct Scope(Option<(usize, Option<usize>)>);

impl Drop for Scope {
    fn drop(&mut self) {
        if let Some(before) = self.0 {
            CLOCK.with_borrow_mut(|c| {
                c.turn(before);
            });
        }
    }
}

#[inline]
pub fn mode() -> u8 {
    MODE.load(Ordering::Relaxed)
}

/// Gives the time from now to `stage` of `kind`, or of the kind outside with `None`.
#[inline]
#[must_use]
pub fn scope(kind: Option<usize>, stage: usize) -> Scope {
    if mode() == OFF {
        return Scope(None);
    }
    Scope(Some(CLOCK.with_borrow_mut(|c| {
        let kind = kind.unwrap_or(c.now.0);
        c.turn((kind, Some(stage)))
    })))
}

/// Adds to the counts of the kind that has the time now.
#[inline]
pub fn counts(add: impl FnOnce(&mut Counts)) {
    if mode() != OFF {
        CLOCK.with_borrow_mut(|c| {
            let kind = c.now.0;
            add(&mut c.stats.counts[kind]);
        });
    }
}

/// Adds the seconds of a replay, and takes its time out of the stage that has the clock.
pub fn replayed(seconds: [f64; REPLAYS]) {
    CLOCK.with_borrow_mut(|c| {
        let kind = c.now.0;
        for (a, b) in c.stats.replay[kind].iter_mut().zip(seconds) {
            *a += b;
        }
    });
}

/// This thread's stats, which start again from nothing.
pub fn take() -> Stats {
    CLOCK.with_borrow_mut(|c| std::mem::take(&mut c.stats))
}
