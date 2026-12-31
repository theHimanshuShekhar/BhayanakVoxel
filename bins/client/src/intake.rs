//! The region step between the loader and the scene (#577).
//!
//! The loader's arrivals are held in the store as they come, and the scene takes them into its
//! tree a **loading region** at a time: the children of a 4³ block of bricks, 8³ bricks of the
//! level below. Arrival order scatters the children of one batch over many of the scene's own
//! regions (8³ bricks), and each is then packed, uploaded and its structure built again for every
//! batch that touches it. A loading region holds the children for exactly one of them.
//!
//! A region is taken in when no brick of it is still asked for, when it has a brick in the near
//! bubble (the ground at the camera's feet is never held), or when its oldest brick has waited
//! [`HOLD`]. Regions that are ready are taken in the order of the loader's queue: the region with
//! the most urgent brick first, but one that is begun is finished before the next unless a near
//! one is ready. Within a region the bricks come a scene region at a time, which matters when a
//! bench run makes the loading region larger ([`set_region_shift`]).
//!
//! What is held is the keys and 24 bits of answers for each: the bricks are the store's. So it
//! needs no budget of its own. The scene thread receives from the loader what the ready regions
//! will not fill of its next batch, and a few besides so that new near ground is seen
//! ([`Intake::to_receive`]). It takes the few only while fewer than
//! [`crate::loader::MAX_AHEAD`] are held, which bounds how far the workers run ahead.
//!
//! The step is all of what a region is here: a builder that makes a region's tree on the loader's
//! threads would take [`Intake::take`]'s place.

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use brick_store::{BesideAnswers, BrickCoord};
use render::scene::REGION_BRICKS;
use render::scene::select::Key;

/// The bricks asked for along each edge of a loading region, as a shift: 4, whose children are
/// the bricks that are made, 8 a side (3.2 m at full detail, the size #768 measured). The one
/// place where the loading region's size is set. It is a setting and not a constant so that one
/// build can time another size ([`set_region_shift`]).
static REGION_SHIFT: AtomicU32 = AtomicU32::new(2);

/// The region a job of the loader makes with `--region-jobs`: 8 bricks a side counted in the
/// bricks **made** (3.2 m at level 0, #768), which are 4 asked for. The loading region above holds
/// 8 of them; #775 makes it this size too.
pub const JOB_REGION_SHIFT: u32 = 2;

/// The same of one of the scene's regions, whose bricks are the children of half as many along
/// each edge.
const SCENE_SHIFT: u32 = (REGION_BRICKS / 2).trailing_zeros();

/// The longest that a brick waits for the rest of its region.
pub const HOLD: Duration = Duration::from_millis(50);

/// A loading region: the level of the bricks asked for, and their place in units of the region.
pub type Region = (usize, [i32; 3]);

fn block((level, coord): Key, shift: u32) -> Region {
    (level, coord.0.map(|c| c >> shift))
}

/// The loading region of the brick `key`.
pub fn region_of(key: Key) -> Region {
    block(key, REGION_SHIFT.load(Ordering::Relaxed))
}

/// Sets the loading region's size, for the bench's `--region-shift` only: 2 makes regions of 8
/// made bricks a side, 3 of 16. Call it before a loader is made, as it counts by region.
pub fn set_region_shift(shift: u32) {
    REGION_SHIFT.store(shift, Ordering::Relaxed);
}

/// A brick whose children the store holds, waiting to be taken into the scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finished {
    pub key: Key,
    pub beside: BesideAnswers,
}

/// How many regions each rule made ready, for the load measure.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MadeReady {
    /// Nothing of it was still coming: its last arrival had come.
    pub complete: u64,
    /// A brick of it was in the near bubble.
    pub near: u64,
    /// Its oldest brick had waited the hold.
    pub held: u64,
}

#[derive(Debug)]
struct Held {
    /// When the oldest brick held here arrived.
    since: Instant,
    /// Whether it has been ready once: what is left of it stays ready.
    ready: bool,
    /// How many of `bricks` have been looked at for a near one, while it is not ready.
    looked: usize,
    /// Whether some of it has been taken: the rest comes before other regions.
    started: bool,
    bricks: Vec<Finished>,
    /// Whether `bricks` is in the order it is taken in, from the back.
    sorted: bool,
}

/// The bricks that wait for their regions.
#[derive(Debug)]
pub struct Intake {
    /// The longest a brick waits: [`HOLD`], or what a test sets.
    pub hold: Duration,
    pub made_ready: MadeReady,
    /// The loading region's size when this was made ([`set_region_shift`]).
    shift: u32,
    regions: BTreeMap<Region, Held>,
    held: HashSet<Key>,
}

impl Default for Intake {
    fn default() -> Self {
        Self {
            hold: HOLD,
            made_ready: MadeReady::default(),
            shift: REGION_SHIFT.load(Ordering::Relaxed),
            regions: BTreeMap::new(),
            held: HashSet::new(),
        }
    }
}

impl Intake {
    /// Holds `brick`, which arrived at `now`. One held already is not held twice.
    pub fn push(&mut self, brick: Finished, now: Instant) {
        if !self.held.insert(brick.key) {
            return;
        }
        let held = self
            .regions
            .entry(block(brick.key, self.shift))
            .or_insert_with(|| Held {
                since: now,
                ready: false,
                looked: 0,
                started: false,
                bricks: Vec::new(),
                sorted: true,
            });
        held.bricks.push(brick);
        held.sorted = false;
    }

    /// The bricks held.
    pub fn len(&self) -> usize {
        self.held.len()
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// The bricks held, for the tests.
    #[cfg(test)]
    pub fn keys(&self) -> Vec<Key> {
        let regions = self.regions.values();
        regions
            .flat_map(|held| held.bricks.iter().map(|brick| brick.key))
            .collect()
    }

    /// The bricks left in the regions that were ready and were not all taken.
    fn ready_len(&self) -> usize {
        let ready = self.regions.values().filter(|held| held.ready);
        ready.map(|held| held.bricks.len()).sum()
    }

    /// How many of the loader's arrivals to receive for a batch of `most`: what the ready regions
    /// will not fill. While fewer than `ahead` are held it is never less than `few`, so that a
    /// new brick near the camera is seen though what is ready fills batch after batch.
    pub fn to_receive(&self, most: usize, few: usize, ahead: usize) -> usize {
        let few = few.min(ahead.saturating_sub(self.len()));
        most.saturating_sub(self.ready_len()).max(few)
    }

    /// Whether `key`'s children wait here to be taken in.
    pub fn holds(&self, key: Key) -> bool {
        self.held.contains(&key)
    }

    /// Moves up to `most` bricks of the regions that are ready to the end of `out`: those with a
    /// brick near first, then one that was begun and not finished, then the most urgent. A region
    /// is ready when `waiting` says nothing of it is still coming, when it holds a brick whose
    /// `urgency` is near (the second of what it returns), or when `age` says its oldest brick has
    /// waited [`Intake::hold`]. `urgency` is greater for the more urgent.
    pub fn take<U: Ord>(
        &mut self,
        most: usize,
        age: impl Fn(Instant) -> Duration,
        waiting: impl Fn(Region) -> bool,
        urgency: impl Fn(Key) -> (U, bool),
        out: &mut Vec<Finished>,
    ) {
        if most == 0 {
            return;
        }
        let hold = self.hold;
        let mut ready: Vec<((bool, bool, U), Region)> = Vec::new();
        for (&region, held) in &mut self.regions {
            if !held.ready {
                // A region that is still held has only its new bricks looked at, so a call
                // costs what has come and what is ready, not all that waits. A brick that the
                // camera comes near to while it is held waits for the hold, at most.
                let rule = if !waiting(region) {
                    Some(&mut self.made_ready.complete)
                } else if held.bricks[held.looked..]
                    .iter()
                    .any(|brick| urgency(brick.key).1)
                {
                    Some(&mut self.made_ready.near)
                } else if age(held.since) >= hold {
                    Some(&mut self.made_ready.held)
                } else {
                    None
                };
                if let Some(count) = rule {
                    *count += 1;
                    held.ready = true;
                }
                held.looked = held.bricks.len();
            }
            if !held.ready {
                continue;
            }
            let mut best: Option<U> = None;
            let mut near = false;
            for brick in &held.bricks {
                let (urgent, at_feet) = urgency(brick.key);
                near |= at_feet;
                best = best.max(Some(urgent));
            }
            if let Some(best) = best {
                ready.push(((near, held.started, best), region));
            }
        }
        // Then by place: the same whatever order the bricks came in, and however many are taken at
        // a time.
        ready.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let mut left = most;
        for (_, region) in ready {
            if left == 0 {
                break;
            }
            let held = self.regions.get_mut(&region).expect("listed above");
            if !held.sorted {
                held.bricks.sort_unstable_by(|a, b| {
                    (block(b.key, SCENE_SHIFT), b.key).cmp(&(block(a.key, SCENE_SHIFT), a.key))
                });
                held.sorted = true;
            }
            for _ in 0..left.min(held.bricks.len()) {
                let brick = held.bricks.pop().expect("as many as it holds");
                self.held.remove(&brick.key);
                out.push(brick);
                left -= 1;
            }
            if held.bricks.is_empty() {
                self.regions.remove(&region);
            } else {
                held.started = true;
            }
        }
    }
}

/// The brick over `key`: the one whose children it is one of.
pub fn parent_of((level, coord): Key) -> Key {
    (level + 1, BrickCoord::parent(coord))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brick(level: usize, x: i32, y: i32, z: i32) -> Finished {
        Finished {
            key: (level, BrickCoord([x, y, z])),
            beside: BesideAnswers::default(),
        }
    }

    /// Takes all that is ready, nothing having waited `hold`, with `waiting` regions still coming
    /// and the bricks nearest the origin the most urgent.
    fn ready(intake: &mut Intake, most: usize, waiting: &[Region]) -> Vec<Key> {
        let mut out = Vec::new();
        intake.take(
            most,
            |_| Duration::ZERO,
            |region| waiting.contains(&region),
            |(_, coord)| (-coord.0.iter().map(|c| c.abs()).sum::<i32>(), false),
            &mut out,
        );
        out.into_iter().map(|b| b.key).collect()
    }

    #[test]
    fn a_region_is_held_while_it_is_still_coming_and_taken_whole() {
        let mut intake = Intake::default();
        let now = Instant::now();
        let here = brick(1, 0, 0, 0);
        let coming = region_of(here.key);
        intake.push(here, now);
        intake.push(brick(1, 9, 0, 0), now);
        assert_eq!(ready(&mut intake, 100, &[coming]), [brick(1, 9, 0, 0).key]);
        intake.push(brick(1, 3, 3, 3), now);
        assert_eq!(
            ready(&mut intake, 100, &[]),
            [here.key, brick(1, 3, 3, 3).key]
        );
        assert!(intake.is_empty());
    }

    #[test]
    fn a_slow_region_holds_nothing_back_after_the_hold_or_near_the_camera() {
        let mut intake = Intake::default();
        let now = Instant::now();
        intake.push(brick(1, 0, 0, 0), now);
        intake.push(brick(1, 20, 0, 0), now);
        let slow = |_: Region| true;
        let mut out = Vec::new();
        let near_the_origin = |(_, coord): Key| (0, coord.0 == [0; 3]);
        intake.take(8, |_| Duration::ZERO, slow, near_the_origin, &mut out);
        assert_eq!(out, [brick(1, 0, 0, 0)], "the near one only");
        intake.take(8, |_| HOLD, slow, near_the_origin, &mut out);
        assert_eq!(out, [brick(1, 0, 0, 0), brick(1, 20, 0, 0)]);
        let want = MadeReady {
            complete: 0,
            near: 1,
            held: 1,
        };
        assert_eq!(intake.made_ready, want);
    }

    #[test]
    fn a_few_are_received_though_the_ready_regions_fill_the_batch() {
        let mut intake = Intake::default();
        let now = Instant::now();
        for x in 0..12 {
            intake.push(brick(1, x * 8, 0, 0), now);
        }
        assert_eq!(intake.to_receive(128, 8, 512), 128, "nothing is ready");
        // All are ready, and one is taken.
        assert_eq!(ready(&mut intake, 1, &[]).len(), 1);
        assert_eq!(intake.to_receive(128, 8, 512), 117, "what 11 ready leave");
        assert_eq!(intake.to_receive(8, 8, 512), 8, "a few");
        assert_eq!(intake.to_receive(8, 8, 14), 3, "no further ahead");
        assert_eq!(intake.to_receive(8, 8, 11), 0);
    }

    #[test]
    fn the_order_is_urgency_then_scene_region_whatever_order_they_came_in() {
        let mut keys: Vec<Finished> = (0..16)
            .flat_map(|x| (0..3).map(move |y| brick(2, x, y * 5, 0)))
            .collect();
        // At 2 a loading region is one scene region; at 3 it is eight, which is what the order
        // within a region is for.
        for shift in [2, 3] {
            order_at(shift, &mut keys);
        }
    }

    fn order_at(shift: u32, keys: &mut [Finished]) {
        let taken = |keys: &[Finished], most: usize| {
            let mut intake = Intake {
                shift,
                ..Intake::default()
            };
            let now = Instant::now();
            for &brick in keys {
                intake.push(brick, now);
                intake.push(brick, now);
            }
            assert_eq!(intake.len(), keys.len());
            let mut out = Vec::new();
            while !intake.is_empty() {
                out.extend(ready(&mut intake, most, &[]));
            }
            out
        };
        let first = taken(keys, 7);
        keys.reverse();
        assert_eq!(taken(keys, 7), first);
        keys.rotate_left(11);
        assert_eq!(taken(keys, 1000), first);
        assert_eq!(
            first[0],
            brick(2, 0, 0, 0).key,
            "the most urgent region first"
        );
        // Each scene region's bricks come together.
        let mut seen = Vec::new();
        for &key in &first {
            let scene = block(key, SCENE_SHIFT);
            if seen.last() != Some(&scene) {
                assert!(!seen.contains(&scene), "{scene:?} comes twice");
                seen.push(scene);
            }
        }
    }
}
