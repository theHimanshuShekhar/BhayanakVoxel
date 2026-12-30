//! THROWAWAY (#562 part 2a): measures what a load costs if the terrain cost nothing.
//!
//! `Record` keeps each brick's terrain result. `Free` gives it back for nothing (terrain heights
//! and brick fill are free: the lower bound). `GroundOnly` does the same, but still does on the
//! CPU what a Ground-only move leaves there: the Formations and Caves. `Verify` works each brick
//! out again, replays it too, and counts the bricks that differ.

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
                if let Some(replayed) = self.replay(level, coord, &mut None, Mode::GroundOnly) {
                    if replayed != fresh {
                        count(DIFFER);
                    }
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

