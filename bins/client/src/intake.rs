//! The region step between the loader and the scene (#577).
//!
//! The loader's arrivals are held in the store as they come, and the scene takes them into its
//! tree a **loading region** at a time: the children of a 4³ block of bricks, 8³ bricks of the
//! level below. Arrival order scatters the children of one batch over many of the scene's own
//! regions (8³ bricks), and each is then packed, uploaded and its structure built again for every
//! batch that touches it. A loading region holds the children for exactly one of them.
//!
//! A region is taken in when no brick of it is still asked for, when it has a brick in the near
//! bubble (the ground at the camera's feet is never held), when a maker has handed a region of its
//! own over whole ([`Intake::handed_over`]), or when its oldest brick has waited [`HOLD`]. Regions that are ready are taken in the order of the loader's queue: the region with
//! the most urgent brick first, but one that is begun is finished before the next unless a near
//! one is ready. Within a region the bricks come a scene region at a time, which matters when a
//! bench run makes the loading region larger ([`set_region_shift`]).
//!
//! What is held is each brick's key, 24 bits of answers and its urgency: the bricks are the
//! store's. So it needs no budget of its own. The scene thread receives from the loader what the ready regions
//! will not fill of its next batch, and a few besides so that new near ground is seen
//! ([`Intake::to_receive`]). It takes the few only while fewer than
//! [`crate::loader::MAX_AHEAD`] are held, which bounds how far the workers run ahead.
//!
//! A call of [`Intake::take`] costs what has come since the last one and what it takes, not all
//! that waits: a brick's urgency is asked once and kept, the ready regions are kept in their order,
//! and the held ones are looked at again only when a brick comes to them, when nothing of them is
//! still coming ([`Intake::stopped_waiting`]) or when their hold is over. The urgencies are asked
//! again only when the caller's `version` of what they are made of changes.
//!
//! Nothing here knows who made the bricks. The step is all of what a region is here: a builder that
//! makes a region's tree on the loader's threads would take [`Intake::take`]'s place.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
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

/// The loading region's size as a shift.
pub fn region_shift() -> u32 {
    REGION_SHIFT.load(Ordering::Relaxed)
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
    /// A region job handed it over whole, though more of it was still asked for.
    pub whole: u64,
    /// Its oldest brick had waited the hold.
    pub held: u64,
}

/// A ready region's place in the order: whether it has a brick near, whether it is begun, and its
/// most urgent brick. The greater goes first.
type Rank<U> = (bool, bool, U);

/// A brick held, and its urgency and whether it is near, once asked.
#[derive(Debug)]
struct Waiting<U> {
    brick: Finished,
    urgency: Option<(U, bool)>,
}

#[derive(Debug)]
struct Held<U> {
    /// When the oldest brick held here arrived.
    since: Instant,
    /// Whether it has been ready once: what is left of it stays ready.
    ready: bool,
    /// Whether some of it has been taken: the rest comes before other regions.
    started: bool,
    /// Whether it is in [`Intake::touched`], to be looked at by the next call.
    touched: bool,
    /// Whether a region job has handed it over whole, to make it ready.
    whole: bool,
    bricks: Vec<Waiting<U>>,
    /// Whether `bricks` is in the order it is taken in, from the back.
    sorted: bool,
    /// How many of `bricks`, from the front, have their urgency, asked at `version`.
    ranked: usize,
    version: u64,
    /// How many of those are near, and the most urgent of them all.
    near: usize,
    best: Option<U>,
    /// Its place in [`Intake::order`], if it is ready and there.
    place: Option<Rank<U>>,
}

impl<U: Ord + Clone> Held<U> {
    fn new(since: Instant) -> Self {
        Self {
            since,
            ready: false,
            started: false,
            touched: false,
            whole: false,
            bricks: Vec::new(),
            sorted: true,
            ranked: 0,
            version: 0,
            near: 0,
            best: None,
            place: None,
        }
    }

    /// Asks the urgency of the bricks that have none yet, and of all of them again if `version`
    /// is not the one they were asked at.
    fn rank(&mut self, version: u64, urgency: &impl Fn(Key) -> (U, bool)) {
        if self.version != version {
            self.version = version;
            self.ranked = 0;
            self.near = 0;
            self.best = None;
        }
        for waiting in &mut self.bricks[self.ranked..] {
            let (urgent, near) = urgency(waiting.brick.key);
            self.near += usize::from(near);
            if self.best.as_ref().is_none_or(|best| *best < urgent) {
                self.best = Some(urgent.clone());
            }
            waiting.urgency = Some((urgent, near));
        }
        self.ranked = self.bricks.len();
    }

    /// Takes out the next brick in the order; the bricks are ranked and sorted.
    fn pop(&mut self) -> Option<Finished> {
        let waiting = self.bricks.pop()?;
        self.ranked -= 1;
        self.near -= usize::from(waiting.urgency.is_some_and(|(_, near)| near));
        Some(waiting.brick)
    }

    /// After some were taken: the most urgent of those left, from what each was asked.
    fn find_best(&mut self) {
        let urgencies = self.bricks.iter().filter_map(|w| w.urgency.as_ref());
        self.best = urgencies.map(|(urgent, _)| urgent).max().cloned();
    }
}

/// The bricks that wait for their regions. `U` is how urgent a brick is: the greater is sooner.
#[derive(Debug)]
pub struct Intake<U> {
    /// The longest a brick waits: [`HOLD`], or what a test sets.
    pub hold: Duration,
    pub made_ready: MadeReady,
    /// The loading region's size when this was made ([`set_region_shift`]).
    shift: u32,
    regions: BTreeMap<Region, Held<U>>,
    held: HashSet<Key>,
    /// The ready regions, in the order they are taken: the greatest rank first, then by place, the
    /// same whatever order the bricks came in and however many are taken at a time.
    order: BTreeSet<(Reverse<Rank<U>>, Region)>,
    /// The regions to look at in the next call.
    touched: Vec<Region>,
    /// The regions in the order they began to be held, with when: for the hold.
    holding: VecDeque<(Instant, Region)>,
    /// The bricks in ready regions.
    ready_bricks: usize,
    /// The `version` of the last call.
    version: u64,
}

impl<U> Default for Intake<U> {
    fn default() -> Self {
        Self {
            hold: HOLD,
            made_ready: MadeReady::default(),
            shift: REGION_SHIFT.load(Ordering::Relaxed),
            regions: BTreeMap::new(),
            held: HashSet::new(),
            order: BTreeSet::new(),
            touched: Vec::new(),
            holding: VecDeque::new(),
            ready_bricks: 0,
            version: 0,
        }
    }
}

impl<U: Ord + Clone> Intake<U> {
    /// Holds `brick`, which arrived at `now`, no earlier than the bricks before it. One held
    /// already is not held twice.
    pub fn push(&mut self, brick: Finished, now: Instant) {
        if !self.held.insert(brick.key) {
            return;
        }
        let region = block(brick.key, self.shift);
        let held = self.regions.entry(region).or_insert_with(|| {
            self.holding.push_back((now, region));
            Held::new(now)
        });
        held.bricks.push(Waiting {
            brick,
            urgency: None,
        });
        held.sorted = false;
        self.ready_bricks += usize::from(held.ready);
        if !held.touched {
            held.touched = true;
            self.touched.push(region);
        }
    }

    /// Nothing of `region` is still coming, though no brick came with the news (its asks were
    /// given up on): the next call looks at it.
    pub fn stopped_waiting(&mut self, region: Region) {
        if let Some(held) = self.regions.get_mut(&region)
            && !held.ready
            && !held.touched
        {
            held.touched = true;
            self.touched.push(region);
        }
    }

    /// A maker has handed all it was asked for of `region` over: what is held of it waits for
    /// nothing, though more of it may have been asked for since. The next call takes it in.
    pub fn handed_over(&mut self, region: Region) {
        if let Some(held) = self.regions.get_mut(&region)
            && !held.ready
        {
            held.whole = true;
            if !held.touched {
                held.touched = true;
                self.touched.push(region);
            }
        }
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
            .flat_map(|held| held.bricks.iter().map(|w| w.brick.key))
            .collect()
    }

    /// How many of the loader's arrivals to receive for a batch of `most`: what the ready regions
    /// will not fill. While fewer than `ahead` are held it is never less than `few`, so that a
    /// new brick near the camera is seen though what is ready fills batch after batch.
    pub fn to_receive(&self, most: usize, few: usize, ahead: usize) -> usize {
        let few = few.min(ahead.saturating_sub(self.len()));
        most.saturating_sub(self.ready_bricks).max(few)
    }

    /// Whether `key`'s children wait here to be taken in.
    pub fn holds(&self, key: Key) -> bool {
        self.held.contains(&key)
    }

    /// Moves up to `most` bricks of the regions that are ready to the end of `out`: those with a
    /// brick near first, then one that was begun and not finished, then the most urgent. A region
    /// is ready when `waiting` says nothing of it is still coming, when it holds a brick whose
    /// `urgency` is near (the second of what it returns), or when `age` says its oldest brick has
    /// waited [`Intake::hold`]. `urgency` is greater for the more urgent. It is asked once for a
    /// brick, and again only when `version` is not that of the last call; a held region's bricks
    /// are then asked again when a brick comes to it or it becomes ready.
    pub fn take(
        &mut self,
        most: usize,
        version: u64,
        age: impl Fn(Instant) -> Duration,
        waiting: impl Fn(Region) -> bool,
        urgency: impl Fn(Key) -> (U, bool),
        out: &mut Vec<Finished>,
    ) {
        if most == 0 {
            return;
        }
        if self.version != version {
            self.version = version;
            for (_, region) in &self.order {
                let held = self.regions.get_mut(region).expect("listed");
                if !held.touched {
                    held.touched = true;
                    self.touched.push(*region);
                }
            }
        }
        let mut touched = std::mem::take(&mut self.touched);
        for region in touched.drain(..) {
            self.look_at(region, &age, &waiting, &urgency);
        }
        self.touched = touched;
        while let Some(&(since, region)) = self.holding.front() {
            // Not one that is gone, ready, or begun to be held again since.
            if let Some(held) = self.regions.get(&region)
                && !held.ready
                && held.since == since
            {
                if age(since) < self.hold {
                    break;
                }
                self.look_at(region, &age, &waiting, &urgency);
            }
            self.holding.pop_front();
        }
        let mut left = most;
        while left > 0 {
            let Some((_, region)) = self.order.pop_first() else {
                break;
            };
            let held = self.regions.get_mut(&region).expect("listed");
            held.place = None;
            if !held.sorted {
                held.bricks.sort_unstable_by(|a, b| {
                    let of = |w: &Waiting<U>| (block(w.brick.key, SCENE_SHIFT), w.brick.key);
                    of(b).cmp(&of(a))
                });
                held.sorted = true;
            }
            for _ in 0..left.min(held.bricks.len()) {
                let brick = held.pop().expect("as many as it holds");
                self.held.remove(&brick.key);
                self.ready_bricks -= 1;
                out.push(brick);
                left -= 1;
            }
            if held.bricks.is_empty() {
                self.regions.remove(&region);
            } else {
                held.started = true;
                held.find_best();
                Self::list(&mut self.order, region, held);
            }
        }
    }

    /// Asks the urgencies that `region` lacks, makes it ready if a rule says so, and puts it in
    /// its place in the order.
    fn look_at(
        &mut self,
        region: Region,
        age: &impl Fn(Instant) -> Duration,
        waiting: &impl Fn(Region) -> bool,
        urgency: &impl Fn(Key) -> (U, bool),
    ) {
        // One that has been taken whole since it was touched is gone.
        let Some(held) = self.regions.get_mut(&region) else {
            return;
        };
        held.touched = false;
        held.rank(self.version, urgency);
        if !held.ready {
            let rule = if !waiting(region) {
                Some(&mut self.made_ready.complete)
            } else if held.near > 0 {
                Some(&mut self.made_ready.near)
            } else if held.whole {
                Some(&mut self.made_ready.whole)
            } else if age(held.since) >= self.hold {
                Some(&mut self.made_ready.held)
            } else {
                None
            };
            let Some(count) = rule else {
                return;
            };
            *count += 1;
            held.ready = true;
            self.ready_bricks += held.bricks.len();
        }
        Self::list(&mut self.order, region, held);
    }

    /// Puts a ready `region`, all of whose bricks are ranked, where its rank has it.
    fn list(order: &mut BTreeSet<(Reverse<Rank<U>>, Region)>, region: Region, held: &mut Held<U>) {
        if let Some(place) = held.place.take() {
            order.remove(&(Reverse(place), region));
        }
        let best = held.best.clone().expect("it holds a brick");
        let place = (held.near > 0, held.started, best);
        held.place = Some(place.clone());
        order.insert((Reverse(place), region));
    }
}

/// The brick over `key`: the one whose children it is one of.
pub fn parent_of((level, coord): Key) -> Key {
    (level + 1, BrickCoord::parent(coord))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn brick(level: usize, x: i32, y: i32, z: i32) -> Finished {
        Finished {
            key: (level, BrickCoord([x, y, z])),
            beside: BesideAnswers::default(),
        }
    }

    /// Takes all that is ready, nothing having waited `hold`, with `waiting` regions still coming
    /// and the bricks nearest the origin the most urgent.
    fn ready(intake: &mut Intake<i32>, most: usize, waiting: &[Region]) -> Vec<Key> {
        let mut out = Vec::new();
        intake.take(
            most,
            0,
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
        intake.take(8, 0, |_| Duration::ZERO, slow, near_the_origin, &mut out);
        assert_eq!(out, [brick(1, 0, 0, 0)], "the near one only");
        intake.take(8, 0, |_| HOLD, slow, near_the_origin, &mut out);
        assert_eq!(out, [brick(1, 0, 0, 0), brick(1, 20, 0, 0)]);
        let want = MadeReady {
            complete: 0,
            near: 1,
            whole: 0,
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
    fn a_batch_asks_the_urgency_of_what_has_come_not_of_all_that_waits() {
        let mut intake = Intake::default();
        let now = Instant::now();
        let asked = Cell::new(0);
        let urgency = |(_, coord): Key| {
            asked.set(asked.get() + 1);
            (-coord.0[0], false)
        };
        let coming = |_: Region| true;
        let mut out = Vec::new();
        let mut take = |intake: &mut Intake<i32>, most, version, age| {
            intake.take(most, version, |_| age, coming, urgency, &mut out);
            out.len()
        };
        // 100 regions that are held, 4 bricks each, one brick a batch.
        for i in 0..400 {
            intake.push(brick(1, (i % 100) * 4, i / 100, 0), now);
            assert_eq!(take(&mut intake, 8, 1, Duration::ZERO), 0);
        }
        assert_eq!(asked.get(), 400, "once each");
        // Their hold is over: all are ready, and are taken 3 a batch with nothing asked.
        for batch in 1..=100 {
            assert_eq!(take(&mut intake, 3, 1, HOLD), 3 * batch);
        }
        assert_eq!(asked.get(), 400);
        // A brick that comes to a ready region costs one.
        intake.push(brick(1, 99 * 4, 3, 3), now);
        take(&mut intake, 1, 1, HOLD);
        assert_eq!(asked.get(), 401);
        // What the urgencies are made of changed: what is ready and left is asked again, once.
        let left = intake.len();
        take(&mut intake, 1, 2, HOLD);
        assert_eq!(asked.get(), 401 + left);
        take(&mut intake, 1, 2, HOLD);
        assert_eq!(asked.get(), 401 + left);
    }

    #[test]
    fn a_new_version_orders_the_ready_regions_again() {
        let mut intake = Intake::default();
        let now = Instant::now();
        for x in 0..3 {
            intake.push(brick(1, x * 8, 0, 0), now);
            intake.push(brick(1, x * 8 + 1, 0, 0), now);
        }
        let take = |intake: &mut Intake<i32>, version, sign: i32| {
            let mut out = Vec::new();
            let urgency = |(_, coord): Key| (sign * coord.0[0], false);
            intake.take(1, version, |_| Duration::ZERO, |_| false, urgency, &mut out);
            out[0].key.1.0[0]
        };
        assert_eq!(take(&mut intake, 1, -1), 0);
        assert_eq!(take(&mut intake, 1, -1), 1, "the begun region is finished");
        assert_eq!(
            take(&mut intake, 2, 1),
            16,
            "now the far one is the most urgent"
        );
        assert_eq!(take(&mut intake, 3, -1), 17, "but it is begun");
        assert_eq!(take(&mut intake, 3, -1), 8);
    }

    #[test]
    fn a_region_that_stops_waiting_with_no_brick_is_ready() {
        let mut intake = Intake::default();
        let here = brick(1, 0, 0, 0);
        intake.push(here, Instant::now());
        assert_eq!(ready(&mut intake, 8, &[region_of(here.key)]), []);
        assert_eq!(ready(&mut intake, 8, &[]), [], "nothing told it");
        intake.stopped_waiting(region_of(here.key));
        assert_eq!(ready(&mut intake, 8, &[]), [here.key]);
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
            assert!(intake.is_empty());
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
