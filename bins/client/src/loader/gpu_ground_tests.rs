//! The GPU and the processor make one ground (#562, ADR 0003): with each maker alone, with both,
//! with regions that idle workers take back, and with a GPU that stops in the middle, at 1, 4 and
//! all threads, at level 0 and at a coarse level; and no hole where their regions meet. Each is a
//! test of its own, so that they run side by side.
//!
//! The places are borders: a region that the maker takes, next to one that it refuses, which the
//! processor makes by its own rule.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use brick_store::{
    BrickCoord, BrickSource, FamilyAsk, MakerPoll, Region, RegionAsk, RegionMaker, Withdraw,
};
use planet_gen::planet::{Planet, PlanetSource};
use planet_gen::world_map::WorldMap;
use render::fill::{cpu_fill, cpu_fill_edged};
use render::{Offscreen, Scene};

use super::super::{Arrival, Bands, BrickStore, Loader};
use super::tests::{assert_gone, settled};
use super::*;

/// A direction from the Planet's centre and the regions round the ground there.
struct Place {
    camera: [f64; 3],
    regions: Vec<Chosen>,
}

#[derive(Clone, Copy)]
struct Chosen {
    coord: [i32; 3],
    /// Whether the fill can make it; else the processor does.
    plain: bool,
}

const SHIFT: u32 = 3;
/// The coarse level looked at besides level 0.
const COARSE: usize = 2;

fn region_ask(level: usize, coord: [i32; 3]) -> RegionAsk {
    let region = Region {
        level,
        coord,
        shift: SHIFT,
    };
    RegionAsk {
        id: 0,
        region,
        epoch: 0,
        urgency: 0,
        families: (0..64)
            .map(|i| FamilyAsk {
                parent: BrickCoord(std::array::from_fn(|a| {
                    coord[a] * 4 + [i % 4, i / 4 % 4, i / 16][a]
                })),
                held: 0,
            })
            .collect(),
    }
}

/// The ground under the direction `up`, in Voxels from the centre: where "solid" ends.
fn ground(planet: &Planet, up: [f64; 3]) -> Option<[f64; 3]> {
    let length = up.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = up.map(|c| c / length);
    let at = |r: f64| up.map(|c| c * r);
    let solid = |r: f64| planet.solid_below(0, BrickCoord(at(r).map(|c| (c / 8.0).floor() as i32)));
    let radius = f64::from(planet.radius());
    let (mut low, mut high) = (radius * 0.9, radius * 1.1);
    if !solid(low) || solid(high) {
        return None;
    }
    while high - low > 4.0 {
        let middle = (low + high) / 2.0;
        if solid(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    Some(at(high))
}

/// The directions looked at: the Spawn, the faces, edges and corners of the cube, and points
/// spread evenly over the Planet.
fn directions(planet: &Planet) -> Vec<[f64; 3]> {
    let mut all = vec![
        planet.spawn(),
        [1.0, 0.1, 0.2],
        [-0.1, -1.0, 0.3],
        [0.2, 0.3, -1.0],
        [1.0, 1.0, 0.2],
        [0.4, -1.0, 1.0],
        [-1.0, 0.1, -1.0],
        [1.0, 1.0, 1.0],
        [-1.0, 1.0, -1.0],
    ];
    // Many: Caves and Vines are seldom at the ground.
    const SPREAD: u32 = 12_000;
    all.extend((0..SPREAD).map(|k| {
        // Out of the spiral's order, which starts at a pole: the first tries for a reason would
        // all be polar ground, and find no border for the water.
        let i = (k * 7_919) % SPREAD;
        let y = 1.0 - 2.0 * (f64::from(i) + 0.5) / f64::from(SPREAD);
        let turn = f64::from(i) * 2.399_963_229_728_653;
        let across = (1.0 - y * y).sqrt();
        [across * turn.cos(), y, across * turn.sin()]
    }));
    all
}

/// Whether the maker takes this region, as [`check`] says: whether with the vines' skin, and
/// whether with the layer beside it.
fn taken(planet: &Planet, level: usize, coord: [i32; 3]) -> Result<(bool, bool), NotPlain> {
    check(planet, &region_ask(level, coord), false)
}

/// The region of `level` that holds the point `at`, in Voxels of level 0.
fn region_at(level: usize, at: [f64; 3]) -> [i32; 3] {
    at.map(|c| (c / f64::from(64u32 << level)).floor() as i32)
}

/// The regions at the ground of a direction that are on a border of the two makers: each plain one
/// with a refused face neighbour, that neighbour, and why it is refused. `edged` says whether the
/// fill also classes the layer beside the plain one.
fn borders_at(
    planet: &Planet,
    level: usize,
    at: [f64; 3],
) -> Vec<([i32; 3], [i32; 3], NotPlain, bool)> {
    let home = region_at(level, at);
    let mut found = Vec::new();
    for step in 0..5 * 5 * 5 {
        let offset = [step % 5 - 2, step / 5 % 5 - 2, step / 25 - 2];
        let coord: [i32; 3] = std::array::from_fn(|a| home[a] + offset[a]);
        let ask = region_ask(level, coord);
        let Ok((_, edged)) = taken(planet, level, coord) else {
            continue;
        };
        let refused: Vec<_> = (0..6)
            .filter_map(|face: usize| {
                let mut next = coord;
                next[face / 2] += if face.is_multiple_of(2) { -1 } else { 1 };
                let why = taken(planet, level, next).err()?;
                Some((next, why))
            })
            .collect();
        // Regions that are all sky or all rock show nothing.
        if refused.is_empty()
            || cpu_fill(planet, box_of(&ask, false), machine::threads()).mixed() == 0
        {
            continue;
        }
        found.extend(
            refused
                .into_iter()
                .map(|(next, why)| (coord, next, why, edged)),
        );
    }
    found
}

/// Borders looked for round one reason to refuse before it is given up as rare.
const TRIES: usize = 60;

/// The ground of a direction, and the reasons to refuse a region right by it, if there is a plain
/// one right by it too: deep in a river's band, say, there is no border to look at.
fn near(planet: &Planet, level: usize, up: [f64; 3]) -> Option<([f64; 3], BTreeSet<String>)> {
    let camera = ground(planet, up)?;
    let home = region_at(level, camera);
    let asked: Vec<_> = (0..27)
        .map(|step| {
            let offset = [step % 3 - 1, step / 3 % 3 - 1, step / 9 - 1];
            let coord = std::array::from_fn(|a| home[a] + offset[a]);
            taken(planet, level, coord)
        })
        .collect();
    asked.iter().any(Result::is_ok).then(|| {
        let reasons = asked.into_iter().filter_map(Result::err);
        (camera, reasons.map(|why| format!("{why:?}")).collect())
    })
}

/// Places with borders, up to `most` for each reason to refuse and for each kind of edge.
fn places(planet: &Planet, level: usize, most: usize) -> (Vec<Place>, BTreeMap<String, usize>) {
    let ups = directions(planet);
    let looked = machine::par_map(&ups, 16, machine::threads(), |&up| near(planet, level, up));
    let mut of_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut tries: BTreeMap<String, usize> = BTreeMap::new();
    let mut places = Vec::new();
    for (camera, reasons) in looked.into_iter().flatten() {
        // Only by a reason that still lacks places and is still worth a look.
        let wanted = reasons.iter().any(|why| {
            let short = |layer| {
                let n = of_kind.get(&format!("{why}, layer {layer}"));
                n.is_none_or(|&n| n < most)
            };
            tries.get(why).is_none_or(|&n| n < TRIES) && (short("GPU") || short("CPU"))
        });
        if !wanted {
            continue;
        }
        for why in &reasons {
            *tries.entry(why.clone()).or_insert(0) += 1;
        }
        let mut regions: BTreeMap<[i32; 3], bool> = BTreeMap::new();
        for (plain, refused, why, edged) in borders_at(planet, level, camera) {
            let kind = format!("{why:?}, layer {}", if edged { "GPU" } else { "CPU" });
            let n = of_kind.entry(kind).or_insert(0);
            if *n >= most {
                continue;
            }
            *n += 1;
            regions.insert(plain, true);
            regions.insert(refused, false);
        }
        if regions.is_empty() {
            continue;
        }
        places.push(Place {
            camera,
            regions: regions
                .into_iter()
                .map(|(coord, plain)| Chosen { coord, plain })
                .collect(),
        });
    }
    (places, of_kind)
}

/// What a family reads as: the content of each child, and the water entries.
type Reads = BTreeMap<BrickCoord, ([u64; 8], Vec<(BrickCoord, WaterEntry)>)>;

/// The processor's ground of `level`, brick by brick, at the children asked of and beside them.
fn truth(planet: &Planet, level: usize, places: &[Place]) -> HashMap<BrickCoord, Brick> {
    let mut coords: Vec<BrickCoord> = Vec::new();
    for region in places.iter().flat_map(|p| &p.regions) {
        let first = region.coord.map(|c| (c << SHIFT) - 1);
        let side = (1 << SHIFT) + 2;
        coords.extend((0..side * side * side).map(|i| {
            BrickCoord([
                first[0] + i % side,
                first[1] + i / side % side,
                first[2] + i / side / side,
            ])
        }));
    }
    coords.sort_unstable();
    coords.dedup();
    let source = PlanetSource::new(planet.clone());
    let bricks = machine::par_map(&coords, 1, machine::threads(), |&c| source.brick(level, c));
    coords.into_iter().zip(bricks).collect()
}

/// A maker that gives no region back before it has made one, so that one load has regions of both
/// makers however slow the GPU is. With `late`, every other one of its answers is also held back
/// for longer than the workers take to run out of work, and it gives back any region: so idle
/// workers take some however fast the GPU is.
#[derive(Debug)]
struct Late {
    maker: GpuMaker,
    late: bool,
    /// Whether the loader has had a region from it.
    made: Arc<AtomicBool>,
    answers: usize,
    held: VecDeque<(Instant, RegionDone)>,
}

impl RegionMaker for Late {
    fn wanted_in_flight(&self) -> usize {
        self.maker.wanted_in_flight()
    }

    fn takes(&self, level: usize) -> bool {
        self.maker.takes(level)
    }

    fn ask(&mut self, batch: Vec<RegionAsk>) {
        self.maker.ask(batch);
    }

    fn cancel(&mut self, ids: &[u64]) {
        self.maker.cancel(ids);
    }

    fn withdraw(&self) -> Option<Withdraw> {
        let withdraw = self.maker.withdraw()?;
        let (made, late) = (self.made.clone(), self.late);
        Some(Arc::new(move |id| {
            // A late maker also gives back what it has begun; its answer is then ignored.
            made.load(Ordering::Relaxed) && (withdraw(id) || late)
        }))
    }

    fn poll(&mut self) -> MakerPoll {
        loop {
            match self.maker.poll() {
                MakerPoll::Done(done) => {
                    self.answers += 1;
                    let late = 5000 * u64::from(self.late && self.answers.is_multiple_of(2));
                    let due = Instant::now() + Duration::from_millis(late);
                    self.held.push_back((due, done));
                }
                MakerPoll::Gone => return MakerPoll::Gone,
                MakerPoll::NotYet => break,
            }
        }
        let now = Instant::now();
        let Some(due) = self.held.iter().position(|(due, _)| *due <= now) else {
            return MakerPoll::NotYet;
        };
        let done = self.held.remove(due).expect("found").1;
        if done.families.is_some() {
            self.made.store(true, Ordering::Relaxed);
        }
        MakerPoll::Done(done)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Processor,
    /// Only the regions the fill makes are asked for, and no CPU job runs.
    Gpu,
    Both,
    /// Both, with answers so late that workers take regions back.
    TakenBack,
    /// The GPU, which is stopped once it has regions; the processor makes what it has not
    /// answered and all that is left.
    Stopped,
}

struct Loaded {
    reads: Reads,
    held: usize,
    counts: RegionCounts,
}

/// The places with borders at one level, and the processor's ground there.
struct Borders {
    level: usize,
    planet: Planet,
    gpu: Offscreen,
    places: Vec<Place>,
    truth: HashMap<BrickCoord, Brick>,
}

fn borders(level: usize) -> Borders {
    let planet = Planet::new(WorldMap::for_tests(crate::SEED));
    let gpu = Offscreen::new(64, 36, &Scene::default()).expect("a GPU");
    let (places, kinds) = places(&planet, level, 2);
    println!("level {level}, borders: {kinds:?}, {} places", places.len());
    // Regions with the vines' skin, which the maker's builders lay.
    let skinned = (places.iter().flat_map(|p| &p.regions))
        .filter(|r| taken(&planet, level, r.coord).is_ok_and(|(skin, _)| skin))
        .count();
    println!("{skinned} regions with the vines' skin");
    assert!(skinned > 0, "no region with the vines' skin: {kinds:?}");
    // A border of each way that the processor's own rule differs from the maker's.
    for reason in ["Water", "Cave"] {
        assert!(
            kinds.keys().any(|k| k.starts_with(reason)),
            "no border with {reason}: {kinds:?}"
        );
    }
    let truth = truth(&planet, level, &places);
    Borders {
        level,
        planet,
        gpu,
        places,
        truth,
    }
}

/// Loads every place with one loader, and checks each family against the processor's ground as it
/// comes: a held brick has the processor's Voxels and water; one left out is air, or is said to be
/// solid and is full with full bricks on all six sides, whoever makes those.
fn load(borders: &Borders, by: By) -> Loaded {
    let Borders {
        level,
        planet,
        gpu,
        places,
        truth,
    } = borders;
    let level = *level;
    let source = Arc::new(PlanetSource::new(planet.clone()));
    let bands = Bands::with_d0(4096.0);
    let camera = places[0].camera;
    // The workers take one job each before the maker is offered any, and a place has only a few
    // regions: with few workers, both make some of every place, on a machine of any size.
    let mut loader = match by {
        By::Gpu | By::Stopped => Loader::stepped(source.clone(), camera, bands),
        By::Both => Loader::new(source.clone(), camera, bands, 2),
        _ => Loader::new(source.clone(), camera, bands, machine::loader_workers()),
    };
    loader.set_region_jobs(true);
    let mut handle = (by != By::Processor).then(|| {
        let (maker, handle) = maker();
        let device = gpu.side_device().expect("a second device");
        handle.start_in_background(move || Ok(device), planet.clone());
        assert_eq!(settled(&handle), MakerState::Running);
        if matches!(by, By::Both | By::TakenBack) {
            loader.set_maker(Box::new(Late {
                maker,
                late: by == By::TakenBack,
                made: Arc::default(),
                answers: 0,
                held: VecDeque::new(),
            }));
        } else {
            loader.set_maker(Box::new(maker));
        }
        handle
    });
    let mut reads = Reads::new();
    let mut held = 0;
    for place in places {
        let keys: Vec<(usize, BrickCoord)> = place
            .regions
            .iter()
            .filter(|r| by != By::Gpu || r.plain)
            .flat_map(|r| region_ask(level, r.coord).families)
            .map(|f| (level + 1, f.parent))
            // A family of two places comes once.
            .filter(|(_, parent)| !reads.contains_key(parent))
            .collect();
        loader.sync(place.camera, bands);
        loader.request(&BrickStore::new(), keys.iter().copied(), place.camera);
        if by == By::Stopped
            && let Some(handle) = handle.take()
        {
            // The maker has the regions from here on, and its stop leaves none of them out.
            loader.sync(place.camera, bands);
            let shared = handle.shared.clone();
            handle.stop();
            assert_gone(&shared);
        }
        let began = Instant::now();
        while loader.pending() > 0 {
            assert!(
                began.elapsed() < Duration::from_secs(300),
                "{by:?}: {} never came",
                loader.pending()
            );
            loader.sync(place.camera, bands);
            if by == By::Stopped {
                loader.step(32);
            }
            std::thread::sleep(Duration::from_millis(1));
            for arrival in loader.receive(usize::MAX) {
                let Arrival::Children {
                    key: (above, parent),
                    bricks,
                    water,
                    plants,
                    answers,
                } = arrival
                else {
                    panic!("{by:?}: only children were asked for");
                };
                assert_eq!(above, level + 1);
                assert!(plants.is_empty());
                held += bricks.len();
                let wet: Vec<(BrickCoord, WaterEntry)> = (bricks.iter())
                    .filter_map(|(c, ..)| Some((*c, source.water(level, *c, &truth[c])?)))
                    .collect();
                assert_eq!(water, wet, "{by:?}: other water under {parent:?}");
                let contents = std::array::from_fn(|i| {
                    let child = parent.children()[i];
                    let real = &truth[&child];
                    let solid = answers.solid_below(child);
                    assert!(!solid || real.is_full(), "{by:?}: not solid: {child:?}");
                    if let Some((_, brick, _)) = bricks.iter().find(|b| b.0 == child) {
                        assert_eq!(
                            brick.content_hash(),
                            real.content_hash(),
                            "{by:?}: other ground at {child:?}"
                        );
                        return brick.content_hash();
                    }
                    if !solid {
                        assert!(real.is_air(), "{by:?}: a hole at {child:?}");
                        return Brick::AIR.content_hash();
                    }
                    for face in 0..6 {
                        let mut next = child.0;
                        next[face / 2] += if face.is_multiple_of(2) { -1 } else { 1 };
                        assert!(
                            truth[&BrickCoord(next)].is_full(),
                            "{by:?}: {child:?} left out, and seen from {next:?}"
                        );
                    }
                    // A brick that is not held reads as the source gives it.
                    real.content_hash()
                });
                assert!(
                    reads.insert(parent, (contents, water)).is_none(),
                    "{parent:?} came twice"
                );
            }
        }
    }
    let counts = loader.region_counts();
    drop(loader);
    if let Some(handle) = handle {
        let shared = handle.shared.clone();
        handle.stop();
        assert_gone(&shared);
    }
    Loaded {
        reads,
        held,
        counts,
    }
}

/// `other` reads as `one` wherever it has a family.
fn same(one: &Reads, other: &Reads, what: &str) {
    for (parent, read) in other {
        assert!(one.get(parent) == Some(read), "{what}: {parent:?} differs");
    }
}

/// The processor alone, the GPU alone and both make the ground of `level` on `threads` threads.
fn one_ground(level: usize, threads: usize) {
    let borders = borders(level);
    machine::with_cores(threads, || {
        let processor = load(&borders, By::Processor);
        assert_eq!(processor.counts.made_outside, 0);
        for by in [By::Gpu, By::Both] {
            let loaded = load(&borders, by);
            assert!(loaded.counts.made_outside > 0, "{by:?}: the GPU made none");
            if by == By::Gpu {
                assert_eq!(loaded.counts.made_here, 0, "{:?}", loaded.counts);
            } else {
                assert!(loaded.counts.made_here > 0, "{:?}", loaded.counts);
                assert_eq!(loaded.reads.len(), processor.reads.len());
            }
            same(&processor.reads, &loaded.reads, &format!("{by:?}"));
            println!(
                "level {level}, {threads} threads, {by:?}: {} families, {} bricks held \
                 (processor {}), {:?}",
                loaded.reads.len(),
                loaded.held,
                processor.held,
                loaded.counts
            );
        }
    });
}

/// Workers take back what a late maker holds: both make regions of one load.
fn taken_back(level: usize) {
    let borders = borders(level);
    machine::with_cores(4, || {
        let processor = load(&borders, By::Processor);
        let loaded = load(&borders, By::TakenBack);
        let counts = loaded.counts;
        assert!(counts.taken_back > 0, "none was taken back: {counts:?}");
        assert!(counts.made_outside > 0, "the GPU made none: {counts:?}");
        assert_eq!(loaded.reads.len(), processor.reads.len());
        same(&processor.reads, &loaded.reads, "taken back");
        println!("level {level}, taken back: {counts:?}");
    });
}

/// The GPU stops with regions in hand, as when the player changes the setting: the processor makes
/// them, and there is no hole.
fn stopped(level: usize) {
    let borders = borders(level);
    machine::with_cores(4, || {
        let processor = load(&borders, By::Processor);
        let loaded = load(&borders, By::Stopped);
        let counts = loaded.counts;
        assert_eq!(counts.lost, 1, "{counts:?}");
        assert!(counts.made_here > 0, "{counts:?}");
        assert_eq!(loaded.reads.len(), processor.reads.len());
        same(&processor.reads, &loaded.reads, "stopped");
        println!("level {level}, stopped: {counts:?}");
    });
}

#[test]
fn level_0_is_one_ground_on_1_thread() {
    one_ground(0, 1);
}

#[test]
fn level_0_is_one_ground_on_4_threads() {
    one_ground(0, 4);
}

#[test]
fn level_0_is_one_ground_on_all_threads() {
    one_ground(0, machine::threads());
}

#[test]
fn level_0_is_one_ground_when_workers_take_regions_back() {
    taken_back(0);
}

#[test]
fn level_0_is_one_ground_when_the_gpu_stops() {
    stopped(0);
}

#[test]
fn a_coarse_level_is_one_ground_on_1_thread() {
    one_ground(COARSE, 1);
}

#[test]
fn a_coarse_level_is_one_ground_on_4_threads() {
    one_ground(COARSE, 4);
}

#[test]
fn a_coarse_level_is_one_ground_on_all_threads() {
    one_ground(COARSE, machine::threads());
}

#[test]
fn a_coarse_level_is_one_ground_when_workers_take_regions_back() {
    taken_back(COARSE);
}

#[test]
fn a_coarse_level_is_one_ground_when_the_gpu_stops() {
    stopped(COARSE);
}

/// Where the fill says that a brick beside its region is solid, the processor's brick there, made
/// by the rule of the region that holds it, is full: at many more borders than a load can hold.
#[test]
fn the_layer_the_fill_calls_solid_is_solid_as_the_neighbouring_region_is_made() {
    let planet = Planet::new(WorldMap::for_tests(crate::SEED));
    let (places, kinds) = places(&planet, 0, 40);
    let source = PlanetSource::new(planet.clone());
    let mut bricks: BTreeMap<BrickCoord, (bool, u64)> = BTreeMap::new();
    let mut regions = 0;
    for region in places.iter().flat_map(|p| &p.regions).filter(|r| r.plain) {
        let ask = region_ask(0, region.coord);
        let wider = box_of(&ask, true);
        if !taken(&planet, 0, region.coord).is_ok_and(|(_, edged)| edged) {
            continue;
        }
        regions += 1;
        let fill = cpu_fill_edged(&planet, wider, machine::threads());
        let n = wider.bricks as i32;
        for i in 0..n * n * n {
            let local = [i % n, i / n % n, i / n / n];
            // The layer: the faces of the wider box, without its edges and corners.
            if local.iter().filter(|&&c| c == 0 || c == n - 1).count() != 1 {
                continue;
            }
            let coord = BrickCoord(std::array::from_fn(|a| wider.first[a] + local[a]));
            let solid = full(fill.class(i as usize));
            bricks.insert(coord, (solid, 0));
        }
    }
    let bricks: Vec<_> = bricks.into_iter().collect();
    let wrong = machine::par_map(&bricks, 1, machine::threads(), |&(coord, (solid, _))| {
        solid && !source.brick(0, coord).is_full()
    });
    let said_solid = bricks.iter().filter(|(_, (solid, _))| *solid).count();
    let wrong: Vec<BrickCoord> = bricks
        .iter()
        .zip(wrong)
        .filter_map(|(&(coord, _), wrong)| wrong.then_some(coord))
        .collect();
    println!(
        "borders: {kinds:?}; {regions} edged regions, {} layer bricks, {said_solid} said solid, {} \
         not solid",
        bricks.len(),
        wrong.len()
    );
    assert!(said_solid > 0);
    assert!(wrong.is_empty(), "{:?}", &wrong[..wrong.len().min(8)]);
}
