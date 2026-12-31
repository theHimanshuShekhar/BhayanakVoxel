//! Study counters for `bench --load-near` (#562): what every brick that the loader asks the
//! generator for turns out to be. Off unless [`start`] is called, and it changes nothing that is
//! generated or drawn: a [`Probe`] stands between the loader and its source and notes each brick.
//! Not for `main`.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use brick_store::{
    Brick, BrickCoord, BrickSource, BrickView, KELP_WATER_MATERIAL, WATER_MATERIAL, WaterEntry,
};
use render::lod::{Class, brick_distance};

static ON: AtomicBool = AtomicBool::new(false);
pub static ARRIVED_GROUND: AtomicU64 = AtomicU64::new(0);
pub static ARRIVED_PLANT: AtomicU64 = AtomicU64::new(0);
pub static ARRIVED_GUARD: AtomicU64 = AtomicU64::new(0);
pub static ARRIVED_HELD: AtomicU64 = AtomicU64::new(0);
static STATE: Mutex<Option<State>> = Mutex::new(None);
/// The radius of the sea in Voxels, as bits, set where the Planet is loaded.
pub static SEA: AtomicU64 = AtomicU64::new(0);

const RESULTS: [&str; 5] = [
    "air",
    "water, uniform",
    "solid, uniform",
    "mixed with water",
    "mixed, no water",
];
const WHYS: [&str; 4] = [
    "level 0 child, air not asked",
    "coarse child, air not proven",
    "ground pass of a two-pass level",
    "plant pass",
];
const PLANT_PASS: u8 = 3;

type Place = (u8, [i32; 3]);

#[derive(Default)]
struct Tally {
    n: u64,
    ns: u64,
}

impl Tally {
    fn add(&mut self, ns: u64) {
        self.n += 1;
        self.ns += ns;
    }
}

#[derive(Default)]
struct State {
    /// (level, result, why, made before, class).
    groups: BTreeMap<(u8, u8, u8, bool, u8), Tally>,
    /// Each brick that was made, by (place, plant pass): times made and last result.
    made: HashMap<(Place, bool), (u32, u8)>,
    /// Ground jobs by parent brick: times done.
    jobs: HashMap<Place, u32>,
    job_count: u64,
    /// Jobs by what they made: none, all air, part air, no air.
    job_kinds: [u64; 4],
    job_ns: u64,
    plant_jobs: u64,
    held_children: u64,
    skipped_children: u64,
    dropped_jobs: u64,
    sent_ground: u64,
}

pub fn start() {
    *STATE.lock().unwrap() = Some(State::default());
    ON.store(true, Ordering::SeqCst);
}

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// A source that notes every brick it makes, for one job.
#[derive(Debug)]
pub struct Probe<'a> {
    inner: &'a Arc<dyn BrickSource>,
    made: Mutex<Vec<(u8, [i32; 3], u8, u8, u64)>>,
    started: Instant,
}

impl<'a> Probe<'a> {
    pub fn new(inner: &'a Arc<dyn BrickSource>) -> Self {
        Self {
            inner,
            made: Mutex::new(Vec::with_capacity(8)),
            started: Instant::now(),
        }
    }

    fn note(
        &self,
        level: usize,
        coord: BrickCoord,
        why: u8,
        make: impl FnOnce() -> Brick,
    ) -> Brick {
        let started = Instant::now();
        let brick = make();
        let ns = started.elapsed().as_nanos() as u64;
        self.made
            .lock()
            .unwrap()
            .push((level as u8, coord.0, why, result(&brick), ns));
        brick
    }

    /// Ends a ground job: the children of `parent`, of which `held` were held already and `sent`
    /// were not air.
    pub fn ground_job(self, parent: (usize, BrickCoord), class: Class, held: u8, sent: usize) {
        let job_ns = self.started.elapsed().as_nanos() as u64;
        let made = self.made.into_inner().unwrap();
        let mut guard = STATE.lock().unwrap();
        let Some(state) = guard.as_mut() else { return };
        state.job_count += 1;
        state.job_ns += job_ns;
        *state.jobs.entry((parent.0 as u8, parent.1.0)).or_default() += 1;
        state.held_children += u64::from(held.count_ones());
        state.skipped_children += 8 - u64::from(held.count_ones()) - made.len() as u64;
        state.sent_ground += sent as u64;
        let air = made.iter().filter(|m| m.3 == 0).count();
        let kind = if made.is_empty() {
            0
        } else if air == made.len() {
            1
        } else if air > 0 {
            2
        } else {
            3
        };
        state.job_kinds[kind] += 1;
        for (level, coord, why, result, ns) in made {
            state.add(level, coord, why, result, class, ns);
        }
    }

    pub fn plant_job(self) {
        let made = self.made.into_inner().unwrap();
        let mut guard = STATE.lock().unwrap();
        let Some(state) = guard.as_mut() else { return };
        state.plant_jobs += 1;
        for (level, coord, why, result, ns) in made {
            state.add(level, coord, why, result, Class::Drawn, ns);
        }
    }
}

impl State {
    fn add(&mut self, level: u8, coord: [i32; 3], why: u8, result: u8, class: Class, ns: u64) {
        let seen = self
            .made
            .entry(((level, coord), why == PLANT_PASS))
            .or_insert((0, result));
        seen.0 += 1;
        seen.1 = result;
        let again = seen.0 > 1;
        self.groups
            .entry((level, result, why, again, class as u8))
            .or_default()
            .add(ns);
    }
}

pub fn dropped() {
    if let Some(state) = STATE.lock().unwrap().as_mut() {
        state.dropped_jobs += 1;
    }
}

fn result(brick: &Brick) -> u8 {
    let water = |m: brick_store::Material| m == WATER_MATERIAL || m == KELP_WATER_MATERIAL;
    match brick.view() {
        BrickView::Air => 0,
        BrickView::Solid(m) if water(m) => 1,
        BrickView::Solid(_) => 2,
        BrickView::Mixed { palette, .. } if palette.iter().any(|&m| water(m)) => 3,
        BrickView::Mixed { .. } => 4,
    }
}

impl BrickSource for Probe<'_> {
    fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
        let why = u8::from(level > 0);
        self.note(level, coord, why, || self.inner.brick(level, coord))
    }
    fn two_pass(&self, level: usize) -> bool {
        self.inner.two_pass(level)
    }
    fn ground_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.note(level, coord, 2, || self.inner.ground_brick(level, coord))
    }
    fn plant_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.note(level, coord, PLANT_PASS, || {
            self.inner.plant_brick(level, coord)
        })
    }
    fn has_plants(&self, level: usize, coord: BrickCoord, ground: &Brick) -> bool {
        self.inner.has_plants(level, coord, ground)
    }
    fn solid_below(&self, level: usize, coord: BrickCoord) -> bool {
        self.inner.solid_below(level, coord)
    }
    fn air_below(&self, level: usize, coord: BrickCoord) -> bool {
        self.inner.air_below(level, coord)
    }
    fn clear_water(&self, level: usize, coord: BrickCoord) -> bool {
        self.inner.clear_water(level, coord)
    }
    fn see_through(&self, level: usize, coord: BrickCoord) -> bool {
        self.inner.see_through(level, coord)
    }
    fn builds_to_find_air(&self) -> bool {
        self.inner.builds_to_find_air()
    }
    fn water_in_reach(&self, level: usize, coord: BrickCoord) -> bool {
        self.inner.water_in_reach(level, coord)
    }
    fn water(&self, level: usize, coord: BrickCoord, brick: &Brick) -> Option<WaterEntry> {
        self.inner.water(level, coord, brick)
    }
    fn trim_pages(&self) {
        self.inner.trim_pages();
    }
    fn guard_cell(
        &self,
        first: usize,
        top: usize,
        cell: BrickCoord,
    ) -> Vec<(usize, BrickCoord, Brick, bool)> {
        self.inner.guard_cell(first, top, cell)
    }
}

/// Stops counting and prints what was counted. `camera` is in Voxels; `source` answers the
/// questions asked afterwards about the bricks that were made.
pub fn report(place: &str, source: &Arc<dyn BrickSource>, camera: [f64; 3]) {
    ON.store(false, Ordering::SeqCst);
    let sea = f64::from_bits(SEA.load(Ordering::Relaxed));
    let Some(state) = STATE.lock().unwrap().take() else {
        return;
    };
    let total: u64 = state.groups.values().map(|t| t.n).sum();
    let ns: u64 = state.groups.values().map(|t| t.ns).sum();
    println!(
        "STUDY {place} total made {total}, {:.1} worker-s",
        ns as f64 / 1e9
    );
    println!(
        "STUDY {place} arrived ground {}, plant {}, guard {}, already held {}; sent ground {}",
        ARRIVED_GROUND.load(Ordering::Relaxed),
        ARRIVED_PLANT.load(Ordering::Relaxed),
        ARRIVED_GUARD.load(Ordering::Relaxed),
        ARRIVED_HELD.load(Ordering::Relaxed),
        state.sent_ground
    );
    println!(
        "STUDY {place} ground jobs {} (parents {}), {:.1} worker-s in all; made none {}, all air {}, part air {}, no air {}; children held {}, skipped by a proof {}; plant jobs {}; dropped jobs {}",
        state.job_count,
        state.jobs.len(),
        state.job_ns as f64 / 1e9,
        state.job_kinds[0],
        state.job_kinds[1],
        state.job_kinds[2],
        state.job_kinds[3],
        state.held_children,
        state.skipped_children,
        state.plant_jobs,
        state.dropped_jobs
    );
    let times = |counts: &mut dyn Iterator<Item = u32>| {
        let mut bins = [0u64; 6];
        for n in counts {
            bins[match n {
                1 => 0,
                2 => 1,
                3..=4 => 2,
                5..=16 => 3,
                17..=64 => 4,
                _ => 5,
            }] += 1;
        }
        format!(
            "x1 {}, x2 {}, x3-4 {}, x5-16 {}, x17-64 {}, more {}",
            bins[0], bins[1], bins[2], bins[3], bins[4], bins[5]
        )
    };
    println!(
        "STUDY {place} bricks by times made: {}",
        times(&mut state.made.values().map(|v| v.0))
    );
    println!(
        "STUDY {place} parents by times done: {}",
        times(&mut state.jobs.values().copied())
    );
    for ((level, result, why, again, class), t) in &state.groups {
        println!(
            "STUDY {place} group\tlevel {level}\t{}\t{}\t{}\tclass {}\t{}\t{:.3}",
            RESULTS[*result as usize],
            WHYS[*why as usize],
            if *again { "made before" } else { "first time" },
            ["prefetch", "margin", "drawn"][*class as usize],
            t.n,
            t.ns as f64 / 1e9
        );
    }
    post(place, &state, source, camera, sea);
}

/// What is asked after the load, of the bricks that were made: where the air is, whether the level
/// 0 air could have been proven, what its parents were, and how many full bricks are hidden.
fn post(place: &str, state: &State, source: &Arc<dyn BrickSource>, camera: [f64; 3], sea: f64) {
    let mut height: BTreeMap<(u8, &str), u64> = BTreeMap::new();
    let mut distance: BTreeMap<(&str, bool), u64> = BTreeMap::new();
    let mut parents: BTreeMap<(u8, &str), u64> = BTreeMap::new();
    let mut full: BTreeMap<(u8, u8, bool), u64> = BTreeMap::new();
    // One air brick of level 0 in 16, by its place: asked again, and timed.
    let (mut asked, mut proven, mut ask_ns) = (0u64, 0u64, 0u64);
    for (&((level, coord), plant), &(times, result)) in &state.made {
        if plant {
            continue;
        }
        let times = u64::from(times);
        let at = BrickCoord(coord);
        let width = f64::from(8u32 << level);
        let centre = coord.map(|c| (f64::from(c) + 0.5) * width);
        let above = centre.iter().map(|c| c * c).sum::<f64>().sqrt() - sea;
        let metres = brick_distance(camera, level as usize, at) / 20.0;
        let far = match metres {
            m if m < 25.0 => "0-25 m",
            m if m < 100.0 => "25-100 m",
            m if m < 400.0 => "100-400 m",
            m if m < 1600.0 => "400-1600 m",
            _ => "over 1600 m",
        };
        *distance.entry((far, result == 0)).or_default() += times;
        if result == 0 {
            let over = match above / 20.0 {
                h if h < 0.0 => "a below sea level",
                h if h < 0.4 => "b 0-0.4 m over the sea",
                h if h < 1.6 => "c 0.4-1.6 m",
                h if h < 6.4 => "d 1.6-6.4 m",
                h if h < 25.6 => "e 6.4-26 m",
                _ => "f over 26 m",
            };
            *height.entry((level, over)).or_default() += times;
            let parent = state
                .made
                .get(&((level + 1, at.parent().0), false))
                .map_or("not made here", |v| RESULTS[v.1 as usize]);
            *parents.entry((level, parent)).or_default() += times;
            let pick = (coord[0].wrapping_mul(7) ^ coord[1].wrapping_mul(13) ^ coord[2]) & 15;
            if level == 0 && pick == 0 {
                let started = Instant::now();
                let air = source.air_below(0, at);
                ask_ns += started.elapsed().as_nanos() as u64;
                asked += 1;
                proven += u64::from(air);
            }
        } else if result == 1 || result == 2 {
            // A full brick is hidden if its six neighbours are full.
            let hidden = (0..6).all(|face| {
                let mut next = coord;
                next[face / 2] += if face % 2 == 0 { -1 } else { 1 };
                state
                    .made
                    .get(&((level, next), false))
                    .is_some_and(|v| v.1 == 1 || v.1 == 2)
                    || source.solid_below(level as usize, BrickCoord(next))
            });
            *full.entry((level, result, hidden)).or_default() += times;
        }
    }
    println!(
        "STUDY {place} level 0 air bricks asked again: {asked}, air_below proves {proven}, {:.1} us an ask",
        ask_ns as f64 / 1e3 / asked.max(1) as f64
    );
    for ((level, over), n) in height {
        println!("STUDY {place} air by height\tlevel {level}\t{over}\t{n}");
    }
    for ((far, air), n) in distance {
        println!("STUDY {place} made by distance\t{far}\tair {air}\t{n}");
    }
    for ((level, parent), n) in parents {
        println!("STUDY {place} air by parent\tlevel {level}\t{parent}\t{n}");
    }
    for ((level, result, hidden), n) in full {
        println!(
            "STUDY {place} full bricks\tlevel {level}\t{}\thidden {hidden}\t{n}",
            RESULTS[result as usize]
        );
    }
}
