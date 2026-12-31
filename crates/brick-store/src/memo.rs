//! A source that remembers its own answers, for every thread (#309).
//!
//! [`BrickSource::solid_below`], [`BrickSource::air_below`] and the two answers of the bed within
//! reach of water ([`BrickSource::clear_water`] and [`BrickSource::water_in_reach`], ADR 0014) are
//! pure functions of a brick that take a microsecond or two to work out from the world map, and the same few bricks are asked
//! about again and again: by the loader's workers when they decide which children of a brick to
//! generate, and then by the scene thread when it decides what to draw of what they made. Each
//! thread remembered its own answers (`store::remembered`), so the scene thread, which is the
//! thread that every frame of a flight waits for, worked out again what a worker had worked out a
//! moment before: 1.5 to 2 s of its 8 to 9 s of a 10 s flight at 2 m (#309). Here the answers are
//! in one table that every thread reads and fills.
//!
//! It is a cache of pure functions, so what any thread is told is what asking would have told it,
//! whatever was asked before and by whom: nothing that is generated or drawn depends on it.
//! The table is direct-mapped (a brick takes the slot of the one that had it), split into shards
//! with a lock each that no thread waits for (a taken shard is a miss), and its size is read
//! from the machine: a share for each thread, between a floor and a ceiling.

use std::sync::Mutex;

use crate::brick::Brick;
use crate::coord::BrickCoord;
use crate::lod::BrickSource;
use crate::water::WaterEntry;

/// Slots for each thread of the machine.
const SLOTS_PER_THREAD: usize = 1 << 16;
/// The fewest slots (a 4-thread machine is at it: 4 MiB) and the most (32 MiB, 32 threads).
const FEWEST_SLOTS: usize = 1 << 18;
const MOST_SLOTS: usize = 1 << 21;
/// Shards of the table, each with a lock of its own.
const SHARDS: usize = 64;

/// How many slots the table has on a machine of `threads` threads: a share for each, at least
/// [`FEWEST_SLOTS`] and at most [`MOST_SLOTS`].
pub fn slots_for(threads: usize) -> usize {
    (threads.saturating_mul(SLOTS_PER_THREAD)).clamp(FEWEST_SLOTS, MOST_SLOTS)
}

/// What is known of one brick: which of its four answers are known, and what they are.
#[derive(Clone, Copy, Debug, Default)]
struct Slot {
    coord: [i32; 3],
    level: u8,
    /// Bit 0: `solid_below` is known; bit 1: it is true; bit 2: `air_below` is known; bit 3: true;
    /// bit 4: `clear_water` is known; bit 5: true; bit 6: `water_in_reach` is known; bit 7: true;
    /// bit 8: `see_through` is known; bit 9: true; bit 15: the slot is in use.
    bits: u16,
}

const USED: u16 = 1 << 15;

/// A source with the answers of `inner` remembered in a table shared by every thread.
#[derive(Debug)]
pub struct Memoized<S: BrickSource> {
    inner: S,
    shards: Vec<Mutex<Vec<Slot>>>,
    per_shard: usize,
}

impl<S: BrickSource> Memoized<S> {
    /// `inner`, with a table sized for the machine's threads (see [`slots_for`]).
    pub fn new(inner: S) -> Self {
        Self::with_slots(inner, slots_for(machine::threads()))
    }

    /// `inner`, with a table of about `slots` slots (a multiple of the shards, at least one each).
    pub fn with_slots(inner: S, slots: usize) -> Self {
        let per_shard = (slots / SHARDS).max(1).next_power_of_two();
        Self {
            inner,
            shards: (0..SHARDS).map(|_| Mutex::new(Vec::new())).collect(),
            per_shard,
        }
    }

    /// The source that answers are remembered for.
    pub fn inner(&self) -> &S {
        &self.inner
    }

    /// Slots in the table, over all the shards.
    pub fn slots(&self) -> usize {
        self.per_shard * SHARDS
    }

    fn place(&self, level: usize, coord: BrickCoord) -> (usize, usize) {
        let mut h = (level as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        for c in coord.0 {
            h = (h.rotate_left(21) ^ u64::from(c as u32)).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        }
        let h = h ^ (h >> 29);
        (
            (h >> 32) as usize % SHARDS,
            h as usize & (self.per_shard - 1),
        )
    }

    /// The answer in the table for `which` (0 for `solid_below`, 2 for `air_below`, 4 for
    /// `clear_water`, 6 for `water_in_reach`, 8 for `see_through`: the bit of "known"), if it is
    /// there; else `ask`, remembered.
    fn answer(
        &self,
        which: u16,
        level: usize,
        coord: BrickCoord,
        ask: impl FnOnce() -> bool,
    ) -> bool {
        let (shard, at) = self.place(level, coord);
        let known = 1 << which;
        let said = 2 << which;
        // No thread waits for a lock here: a thread that is held up while it has a shard (the
        // loader's workers run at the lowest priority) would hold up whichever thread wants the
        // shard, and the frame thread's click and the scene thread are among them. A shard that
        // is taken is a miss (the answer is worked out, which is what a miss costs) and the answer
        // is not kept (#309).
        {
            let Some(table) = self.try_shard(shard) else {
                return ask();
            };
            if let Some(slot) = table.get(at)
                && slot.bits & USED != 0
                && slot.level as usize == level
                && slot.coord == coord.0
                && slot.bits & known != 0
            {
                return slot.bits & said != 0;
            }
        }
        // Not under the lock: the answer takes a microsecond or two, and may use this table again.
        let answer = ask();
        let Some(mut table) = self.try_shard(shard) else {
            return answer;
        };
        if table.is_empty() {
            table.resize(self.per_shard, Slot::default());
        }
        let slot = &mut table[at];
        if slot.bits & USED == 0 || slot.level as usize != level || slot.coord != coord.0 {
            *slot = Slot {
                coord: coord.0,
                level: level as u8,
                bits: USED,
            };
        }
        slot.bits |= known | if answer { said } else { 0 };
        answer
    }

    /// The shard `shard`, if no other thread has it at this moment.
    fn try_shard(&self, shard: usize) -> Option<std::sync::MutexGuard<'_, Vec<Slot>>> {
        match self.shards[shard].try_lock() {
            Ok(table) => Some(table),
            Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => None,
        }
    }
}

impl<S: BrickSource> BrickSource for Memoized<S> {
    fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.inner.brick(level, coord)
    }

    fn solid_below(&self, level: usize, coord: BrickCoord) -> bool {
        self.answer(0, level, coord, || self.inner.solid_below(level, coord))
    }

    fn air_below(&self, level: usize, coord: BrickCoord) -> bool {
        self.answer(2, level, coord, || self.inner.air_below(level, coord))
    }

    fn builds_to_find_air(&self) -> bool {
        self.inner.builds_to_find_air()
    }

    fn clear_water(&self, level: usize, coord: BrickCoord) -> bool {
        self.answer(4, level, coord, || self.inner.clear_water(level, coord))
    }

    fn water_in_reach(&self, level: usize, coord: BrickCoord) -> bool {
        self.answer(6, level, coord, || self.inner.water_in_reach(level, coord))
    }

    fn see_through(&self, level: usize, coord: BrickCoord) -> bool {
        self.answer(8, level, coord, || self.inner.see_through(level, coord))
    }

    fn water(&self, level: usize, coord: BrickCoord, brick: &Brick) -> Option<WaterEntry> {
        self.inner.water(level, coord, brick)
    }

    fn mix_from(&self) -> usize {
        self.inner.mix_from()
    }

    fn trim_pages(&self) {
        self.inner.trim_pages()
    }

    fn guard_cell(
        &self,
        first: usize,
        top: usize,
        cell: BrickCoord,
    ) -> Vec<(usize, BrickCoord, Brick, bool)> {
        self.inner.guard_cell(first, top, cell)
    }

    fn two_pass(&self, level: usize) -> bool {
        self.inner.two_pass(level)
    }

    fn ground_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.inner.ground_brick(level, coord)
    }

    fn plant_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.inner.plant_brick(level, coord)
    }

    fn has_plants(&self, level: usize, coord: BrickCoord, ground: &Brick) -> bool {
        self.inner.has_plants(level, coord, ground)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Answers by arithmetic of the coordinate, and counts how often it is asked.
    #[derive(Debug, Default)]
    struct Counting {
        solid_asks: AtomicUsize,
        air_asks: AtomicUsize,
        clear_asks: AtomicUsize,
        reach_asks: AtomicUsize,
        trims: std::sync::Arc<AtomicUsize>,
    }

    fn truth(level: usize, coord: BrickCoord) -> (bool, bool) {
        let n = coord.0.iter().sum::<i32>() + level as i32;
        (n % 3 == 0, n % 5 == 0)
    }

    impl BrickSource for Counting {
        fn trim_pages(&self) {
            self.trims.fetch_add(1, Ordering::Relaxed);
        }

        fn brick(&self, _level: usize, _coord: BrickCoord) -> Brick {
            Brick::AIR
        }
        fn solid_below(&self, level: usize, coord: BrickCoord) -> bool {
            self.solid_asks.fetch_add(1, Ordering::Relaxed);
            truth(level, coord).0
        }
        fn air_below(&self, level: usize, coord: BrickCoord) -> bool {
            self.air_asks.fetch_add(1, Ordering::Relaxed);
            truth(level, coord).1
        }
        fn clear_water(&self, level: usize, coord: BrickCoord) -> bool {
            self.clear_asks.fetch_add(1, Ordering::Relaxed);
            (coord.0.iter().sum::<i32>() + level as i32) % 7 == 0
        }
        fn water_in_reach(&self, level: usize, coord: BrickCoord) -> bool {
            self.reach_asks.fetch_add(1, Ordering::Relaxed);
            (coord.0.iter().sum::<i32>() + level as i32) % 4 == 0
        }
    }

    /// The loader holds the store's source, which is this wrapper (#417): what it does not pass
    /// on never reaches the source.
    #[test]
    fn a_wrapped_source_is_asked_to_trim_its_pages() {
        let trims = std::sync::Arc::new(AtomicUsize::new(0));
        let mut store = crate::BrickStore::new();
        store.set_source(Counting {
            trims: trims.clone(),
            ..Counting::default()
        });
        store.source().expect("it was just set").trim_pages();
        assert_eq!(trims.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn an_answer_is_asked_for_once_and_is_what_asking_says() {
        let memo = Memoized::with_slots(Counting::default(), 1 << 20);
        for round in 0..3 {
            for x in 0..20 {
                for level in 0..3 {
                    let coord = BrickCoord([x, -x, 2 * x + 1]);
                    assert_eq!(memo.solid_below(level, coord), truth(level, coord).0);
                    assert_eq!(memo.air_below(level, coord), truth(level, coord).1);
                }
            }
            let asks = &memo.inner().solid_asks;
            assert_eq!(asks.load(Ordering::Relaxed), 60, "round {round}");
            assert_eq!(memo.inner().air_asks.load(Ordering::Relaxed), 60);
        }
    }

    #[test]
    fn the_water_answers_are_remembered_beside_the_others_and_never_mixed_up() {
        let memo = Memoized::with_slots(Counting::default(), 1 << 20);
        for _ in 0..3 {
            for x in 0..30 {
                let coord = BrickCoord([x, 2 * x, -x]);
                let n = coord.0.iter().sum::<i32>() + 1;
                assert_eq!(memo.clear_water(1, coord), n % 7 == 0);
                assert_eq!(memo.water_in_reach(1, coord), n % 4 == 0);
                assert_eq!(memo.solid_below(1, coord), truth(1, coord).0);
                assert_eq!(memo.air_below(1, coord), truth(1, coord).1);
            }
        }
        assert_eq!(memo.inner().clear_asks.load(Ordering::Relaxed), 30);
        assert_eq!(memo.inner().reach_asks.load(Ordering::Relaxed), 30);
        assert_eq!(memo.inner().solid_asks.load(Ordering::Relaxed), 30);
    }

    #[test]
    fn a_brick_that_takes_a_slot_gives_the_answer_of_the_brick_it_took_it_from_never() {
        // One slot a shard: every brick of a shard is in the same slot, and each is still told
        // its own answer.
        let memo = Memoized::with_slots(Counting::default(), 1);
        assert_eq!(memo.slots(), SHARDS);
        for _ in 0..3 {
            for x in 0..500 {
                let coord = BrickCoord([x, 3 * x, -x]);
                assert_eq!(memo.solid_below(1, coord), truth(1, coord).0);
                assert_eq!(memo.air_below(1, coord), truth(1, coord).1);
            }
        }
    }

    #[test]
    fn threads_are_told_what_asking_says_and_share_what_was_asked() {
        let memo = std::sync::Arc::new(Memoized::with_slots(Counting::default(), 1 << 20));
        let asked: Vec<_> = (0..4)
            .map(|t| {
                let memo = memo.clone();
                std::thread::spawn(move || {
                    for x in 0..2000 {
                        let coord = BrickCoord([x, x / 7, t]);
                        assert_eq!(memo.solid_below(0, coord), truth(0, coord).0);
                    }
                })
            })
            .collect();
        for handle in asked {
            handle.join().unwrap();
        }
        // Four threads asked about different bricks (their z differs), 8 000 in all, each once.
        // An answer is not kept when its shard was taken at that moment, so a few are asked
        // again by a pass that nobody else disturbs, and kept by it.
        assert!(memo.inner().solid_asks.load(Ordering::Relaxed) <= 8000);
        let pass = || {
            for t in 0..4 {
                for x in 0..2000 {
                    memo.solid_below(0, BrickCoord([x, x / 7, t]));
                }
            }
        };
        let threaded = memo.inner().solid_asks.load(Ordering::Relaxed);
        pass();
        let before = memo.inner().solid_asks.load(Ordering::Relaxed);
        // What the threads asked while they competed was kept: the undisturbed pass asks again
        // only for the answers dropped at a taken shard and for bricks that share a slot, a few
        // in a hundred, not the 8 000 a memo that kept nothing then would.
        let first = before - threaded;
        assert!(first < 800, "{first} of 8000 asked again after the threads");
        pass();
        // The table is direct-mapped: a few bricks that share a slot are asked again, the rest
        // (all but 1%) are not.
        let again = memo.inner().solid_asks.load(Ordering::Relaxed) - before;
        assert!(again < 80, "{again} of 8000 asked again");
    }

    #[test]
    fn the_table_has_a_floor_and_a_ceiling_from_the_machine() {
        assert_eq!(slots_for(1), FEWEST_SLOTS);
        assert_eq!(slots_for(4), FEWEST_SLOTS);
        assert_eq!(slots_for(8), 8 * SLOTS_PER_THREAD);
        assert_eq!(slots_for(32), MOST_SLOTS);
        assert_eq!(slots_for(1024), MOST_SLOTS);
        assert_eq!(slots_for(usize::MAX), MOST_SLOTS);
    }

    #[test]
    fn a_shard_that_another_thread_holds_is_not_waited_for_and_the_answer_is_what_asking_says() {
        let memo = Memoized::with_slots(Counting::default(), 1 << 20);
        let coord = BrickCoord([3, 4, 5]);
        let (shard, _) = memo.place(1, coord);
        let held = memo.shards[shard].lock().unwrap();
        // A blocking lock would never return here: this thread holds it.
        assert_eq!(memo.solid_below(1, coord), truth(1, coord).0);
        assert_eq!(memo.air_below(1, coord), truth(1, coord).1);
        drop(held);
        // Nothing was kept while it was held: the next ask works it out and keeps it.
        let asked = memo.inner().solid_asks.load(Ordering::Relaxed);
        assert_eq!(memo.solid_below(1, coord), truth(1, coord).0);
        assert_eq!(memo.solid_below(1, coord), truth(1, coord).0);
        assert_eq!(memo.inner().solid_asks.load(Ordering::Relaxed), asked + 1);
    }
}
