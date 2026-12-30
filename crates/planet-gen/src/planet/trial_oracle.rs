//! THROWAWAY (#562 part 2a): measures what a load costs if the terrain cost nothing.
//!
//! `Record` keeps each brick's terrain result. `Free` gives it back for nothing (terrain heights
//! and brick fill are free: the lower bound). `GroundOnly` does the same, but still does on the
//! CPU what a Ground-only move leaves there: the Formations and Caves. `Verify` works each brick
//! out again, replays it too, and counts the bricks that differ.

// The map is only looked up, never walked.
#![allow(clippy::disallowed_types)]

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use super::{Brick, BrickCoord, OpenGround, Planet, Samples};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Off,
    Record,
    Free,
    GroundOnly,
    Verify,
}

static MODE: AtomicU8 = AtomicU8::new(0);
/// Bricks replayed, worked out because not recorded, worked out because an added Formation is
/// near, carved again, and found different by `Verify`.
static COUNTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
const HIT: usize = 0;
const MISS: usize = 1;
const ADDS: usize = 2;
const CARVED: usize = 3;
const DIFFER: usize = 4;

struct Carved {
    before: Brick,
    shallowest: f64,
    highest: f64,
}

struct Entry {
    brick: Brick,
    open: Option<OpenGround>,
    carved: Option<Carved>,
    /// Whether the added Formations were looked for.
    searched: bool,
    adds: bool,
}

/// What [`Planet::terrain_fresh`] notes of the brick it is working out.
#[derive(Default)]
pub(in crate::planet) struct Note {
    pub searched: bool,
    pub adds: bool,
    pub shallowest: f64,
    pub highest: f64,
    pub before: Option<Brick>,
}

thread_local! {
    static NOTE: std::cell::RefCell<Note> = std::cell::RefCell::new(Note::default());
    static RECORDING: Cell<bool> = const { Cell::new(false) };
}

type Key = (usize, BrickCoord);
type Shard = RwLock<HashMap<Key, Arc<Entry>>>;

fn shard(key: &Key) -> &'static Shard {
    static SHARDS: OnceLock<Vec<Shard>> = OnceLock::new();
    let shards = SHARDS.get_or_init(|| (0..256).map(|_| Shard::default()).collect());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(key, &mut hasher);
    &shards[std::hash::Hasher::finish(&hasher) as usize % shards.len()]
}

pub fn set_mode(mode: Mode) {
    MODE.store(mode as u8, Ordering::SeqCst);
}

fn mode() -> Mode {
    match MODE.load(Ordering::Relaxed) {
        1 => Mode::Record,
        2 => Mode::Free,
        3 => Mode::GroundOnly,
        4 => Mode::Verify,
        _ => Mode::Off,
    }
}

/// The counts since the last call: replayed, not recorded, adds worked out, carved, different.
pub fn take_counts() -> [u64; 5] {
    std::array::from_fn(|i| COUNTS[i].swap(0, Ordering::SeqCst))
}

fn count(which: usize) {
    COUNTS[which].fetch_add(1, Ordering::Relaxed);
}

/// Notes something of the brick being recorded.
pub(in crate::planet) fn note(f: impl FnOnce(&mut Note)) {
    if RECORDING.get() {
        NOTE.with(|note| f(&mut note.borrow_mut()));
    }
}

impl Planet {
    pub(in crate::planet) fn terrain_over(
        &self,
        level: usize,
        coord: BrickCoord,
        open: &mut Option<OpenGround>,
    ) -> Brick {
        match mode() {
            Mode::Off => self.terrain_fresh(level, coord, open),
            Mode::Record => self.record(level, coord, open),
            Mode::Verify => {
                let fresh = self.terrain_fresh(level, coord, open);
                if let Some(replayed) = self.replay(level, coord, &mut None, Mode::GroundOnly)
                    && replayed != fresh
                {
                    count(DIFFER);
                }
                fresh
            }
            replaying => match self.replay(level, coord, open, replaying) {
                Some(brick) => brick,
                None => self.record(level, coord, open),
            },
        }
    }

    fn record(&self, level: usize, coord: BrickCoord, open: &mut Option<OpenGround>) -> Brick {
        NOTE.with(|note| *note.borrow_mut() = Note::default());
        RECORDING.set(true);
        let brick = self.terrain_fresh(level, coord, open);
        RECORDING.set(false);
        let note = NOTE.take();
        count(MISS);
        let entry = Entry {
            brick: brick.clone(),
            open: *open,
            carved: note.before.map(|before| Carved {
                before,
                shallowest: note.shallowest,
                highest: note.highest,
            }),
            searched: note.searched,
            adds: note.adds,
        };
        let key = (level, coord);
        shard(&key)
            .write()
            .expect("not poisoned")
            .insert(key, Arc::new(entry));
        brick
    }

    fn replay(
        &self,
        level: usize,
        coord: BrickCoord,
        open: &mut Option<OpenGround>,
        mode: Mode,
    ) -> Option<Brick> {
        let key = (level, coord);
        let entry = shard(&key).read().expect("not poisoned").get(&key)?.clone();
        *open = entry.open;
        if mode == Mode::GroundOnly && entry.searched {
            let samples = Samples::new(level, coord);
            let adds = self.adds_near(&samples);
            debug_assert_eq!(!adds.is_empty(), entry.adds);
            if entry.adds {
                // An added Formation is near: the CPU works the whole brick out, as today.
                count(ADDS);
                return Some(self.terrain_fresh(level, coord, &mut None));
            }
            if let Some(carved) = &entry.carved {
                count(CARVED);
                let carvers = self.carvers_near(&samples, carved.shallowest, carved.highest);
                let mut brick = carved.before.clone();
                self.carve(&samples, &carvers, &mut brick);
                return Some(brick);
            }
        }
        count(HIT);
        Some(entry.brick.clone())
    }
}

/// Where the generator's time goes, each stage's own time only (a stage inside another is taken
/// out of the outer one), summed over the threads.
pub const STAGES: [&str; 13] = [
    "heights: ground bounds and rivers",
    "brick fill, per-Voxel heights and Material",
    "Caves",
    "Formations (search)",
    "terrain: shortcuts and the rest",
    "crystals and trees",
    "other plants",
    "proof: air below",
    "proof: solid below",
    "proof: water",
    "water entries",
    "has-plants check",
    "Guard cells (own work)",
];
pub const BOUNDS: usize = 0;
pub const FILL: usize = 1;
pub const CAVES: usize = 2;
pub const FORMATIONS: usize = 3;
pub const TERRAIN: usize = 4;
pub const TREES: usize = 5;
pub const PLANTS: usize = 6;
pub const AIR_PROOF: usize = 7;
pub const SOLID_PROOF: usize = 8;
pub const WATER_PROOF: usize = 9;
pub const WATER_ENTRY: usize = 10;
pub const HAS_PLANTS: usize = 11;
pub const GUARD: usize = 12;

/// Sharded by thread, so that the threads do not share counters.
#[repr(align(128))]
struct Row([AtomicU64; 16]);
static TIMES: [Row; 64] = [const { Row([const { AtomicU64::new(0) }; 16]) }; 64];

thread_local! {
    static CHILD: Cell<u64> = const { Cell::new(0) };
    static SHARD: usize = {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        NEXT.fetch_add(1, Ordering::Relaxed) as usize % 64
    };
}

pub fn timed<R>(stage: usize, f: impl FnOnce() -> R) -> R {
    let outer = CHILD.replace(0);
    let started = std::time::Instant::now();
    let result = f();
    let all = started.elapsed().as_nanos() as u64;
    let own = all.saturating_sub(CHILD.get());
    SHARD.with(|&shard| TIMES[shard].0[stage].fetch_add(own, Ordering::Relaxed));
    CHILD.set(outer + all);
    result
}

/// Each stage's worker-seconds since the last call.
pub fn take_times() -> [f64; 13] {
    std::array::from_fn(|stage| {
        TIMES
            .iter()
            .map(|row| row.0[stage].swap(0, Ordering::Relaxed))
            .sum::<u64>() as f64
            / 1e9
    })
}
