//! The generator bench (#247, #287): what generating the spawn ring costs per brick, on one
//! thread, in µs. It is the measure that the terrain build is held to: the tickets of the terrain
//! build (#238) may add about 30 µs a brick to today's terrain at the tall relief, and each one
//! posts its figure from this bench, against the baseline in `docs/terrain.md`.
//!
//! `cargo run --release -p planet-gen --example gen_cost -- [OPTIONS]`
//!
//! * `--peak-m M`, `--trench-m M`: the relief, in metres (default the tall relief, 8000 and 4000).
//!   A relief that is not the map's own is today's map stretched to it (`WorldMap::with_relief`,
//!   the same hook as the real-time bench's), so a cost at another relief can be read too.
//! * `--runs N`: how many times each set is generated (default 5); the figure is the median.
//! * `--reach VOXELS`: the ring's radius (default 400, the client's 20 m ring: `SPAWN_REACH`).
//! * `--size TEXELS`: the world map's texels a face (default 2048, the real Planet).
//! * `--seed N`: the world map's seed (default the client's).
//! * `--stride K`: generate every K-th brick of each set, for a quick look (default 1: the whole
//!   set, which is the figure that is gated; the count printed is of the bricks made).
//! * `--sets A,B`: measure only the named sets (e.g. `--sets spawn ring,river,spawn 11,...`),
//!   in the order given; default all of them.
//! * `--json PATH`: also write the figures to a file, for a PR to paste.
//! * `--cover-density D`: the share of the ground cover's candidates that the Planet keeps (default 1,
//!   all of them; 0 is the Planet as it was before #273, which is the baseline of a ticket's figure).
//! * `--no-cache`: build the world map instead of reading it from the cache folder
//!   (`BHAYANAK_CACHE_DIR`; `BHAYANAK_NO_MAP_CACHE=1` turns it off).
//! * `--no-gullies`: the Planet without the 8 m gully pass (#419), the other side of its figure.
//!   The `badlands` set is a ring on a badlands slope. The 1 km gully tiles are built in the first
//!   run that needs them, so that run's time (on stderr) is the cold figure.
//!
//! **The sets** are the bricks that `Planet::crust_around` asks the generator for, air included
//! (`Planet::crust_coords`), in its order, made with `Planet::brick` on the calling thread:
//!
//! 1. **the spawn ring**, at the Spawn (`Planet::spawn`): the gated figure;
//! 2. **a range**, at the world map's highest texel: the dearest ground a flight crosses;
//! 3. **a coast**, at the land texel in the middle of the land that has sea beside it (in the map's
//!    order): a ring half land and half sea;
//! 4. **a river** (#292), at the land texel in the middle of the big rivers (drainage 160) in the
//!    map's order, where bricks sample a river: the cost of the channels, which the others do not see.
//! 5. **a border** (#294), at the middle between two land texels of different Biomes (the middle
//!    one in the map's order that has no river or lake in either): where the Biomes mix, so
//!    bricks are worked out Voxel by Voxel more than anywhere else, the dearest ground of the
//!    blend. The ring of a texel's centre (all of the sets above) is in the one Biome.
//!
//! 6. **steep ground** (#295): balls of [`BALL`] bricks' radius, air and all, round the ground of
//!    the [`BALL_SITES`] steepest of [`SITES`] texel sites spread over the land above
//!    [`SITE_FROM_M`] (every n-th such texel in map order; the steepest is the most elevation
//!    change to the next texel's): ground that a layer of detail has to be told from the sky by
//!    the bounds, which the spawn ring's gentle ground does not ask of it.
//!
//! 7. **a forest** (#205), at the middle of the Temperate forest's land texels (in the map's
//!    order) that have no river or lake: the ring of trees, which only a generator with Plants has
//!    in it, and where the Plants cost what they cost.
//!
//! 8. **a meadow** (#273), at the middle of the Meadow's land texels (in the map's order) that have
//!    no river or lake: the ring of ground cover, which only a generator with it has in it. A
//!    meadow has the densest cover (grass, flowers and bushes) and few trees.
//!
//! 9. **a glacier** (#418), on the middle one of the thick ice on dry land, where the map has any:
//!    the ring of a Glacier's surface.
//!
//! 10. **the Spawn's coarse levels 11 to 17** (#334 item 3): the 27 bricks in the 3 by 3 by 3 block
//!     round the brick holding the Spawn, at each level (`Planet::coarse_brick`), which is the
//!     coarse work the client does at start-up around the Spawn.
//!
//! 10. **the shallows** (#531), 2.5 m under the sea on the sand of the middle of the warm sandy
//!     coasts (in the map's order): the sea floor that seagrass grows on.
//!
//! 11. **the kelp beds** (#532), the water of a 12.8 m square from the bed to the surface, 5 m
//!     deep on the rock or gravel of the middle of the cool rocky coasts: what kelp grows in.
//!
//! The others are fixed by the map and not gated (spec, "Decided with the owner"
//! 8). A build ticket that makes a cost depend on where the ring is reads them all.
//!
//! The time is wall time on one thread of whatever else the machine is doing: run it on a quiet
//! machine, and read the spread with the median. `--profile low-end` does not apply (the bench is
//! on one thread either way).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use brick_store::{BRICK_SIZE, BrickCoord, VOXELS_PER_METRE, VoxelCoord};
use planet_gen::planet::Planet;
use planet_gen::world_map::cache;
use planet_gen::world_map::{NO_LAKE, Relief, SEA_LEVEL, WorldMap, scaling};

/// The steep set's sites, balls and what counts as land (#295).
const SITES: usize = 240;
const SITE_FROM_M: f64 = 300.0;
const BALL: i32 = 10;
const BALL_SITES: usize = 6;

/// A badlands slope of the client's Planet (on the 4096 map: `--size 4096`), bare cold steppe.
const BADLANDS: [f64; 3] = [1_085_218.2, 1_324_414.9, 1_033_550.6];

/// The client's seed (`bins/client`).
const SEED: u64 = 0xB4A7_A9AC;

struct Options {
    peak_m: f64,
    trench_m: f64,
    runs: usize,
    reach: i32,
    size: u32,
    seed: u64,
    radius_km: u32,
    stride: usize,
    json: Option<PathBuf>,
    sets: Option<Vec<String>>,
    cache: bool,
    cover_density: f64,
    gullies: bool,
    ab: bool,
}

fn parse() -> Options {
    let mut options = Options {
        peak_m: 8_000.0,
        trench_m: 4_000.0,
        runs: 5,
        reach: (20.0 * VOXELS_PER_METRE) as i32,
        size: 2048,
        seed: SEED,
        radius_km: 100,
        stride: 1,
        json: None,
        cache: true,
        sets: None,
        cover_density: 1.0,
        gullies: true,
        ab: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| {
            args.next()
                .unwrap_or_else(|| panic!("{name} needs a value"))
        };
        match arg.as_str() {
            "--peak-m" => options.peak_m = value("--peak-m").parse().expect("--peak-m metres"),
            "--trench-m" => {
                options.trench_m = value("--trench-m").parse().expect("--trench-m metres");
            }
            "--runs" => options.runs = value("--runs").parse().expect("--runs N"),
            "--reach" => options.reach = value("--reach").parse().expect("--reach VOXELS"),
            "--size" => options.size = value("--size").parse().expect("--size TEXELS"),
            "--seed" => options.seed = value("--seed").parse().expect("--seed N"),
            "--radius-km" => {
                options.radius_km = value("--radius-km").parse().expect("--radius-km KM")
            }
            "--stride" => options.stride = value("--stride").parse().expect("--stride K"),
            "--json" => options.json = Some(value("--json").into()),
            "--sets" => {
                options.sets = Some(
                    value("--sets")
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect(),
                )
            }
            "--no-cache" => options.cache = false,
            "--no-gullies" => options.gullies = false,
            "--ab" => options.ab = true,
            "--cover-density" => {
                options.cover_density = value("--cover-density")
                    .parse()
                    .expect("--cover-density SHARE");
            }
            other => panic!("`{other}` is not an option (see the top of examples/gen_cost.rs)"),
        }
    }
    assert!(
        options.runs > 0 && options.stride > 0,
        "--runs and --stride are at least 1"
    );
    options
}

/// The CPU time this thread has used, in seconds (Linux: `/proc/thread-self/stat`, in clock ticks of
/// 10 ms), or `None` elsewhere. On a loaded machine the wall time of a one-thread run rises with
/// the other work on it, and this much less: the table has both columns, and the load is to be
/// noted beside them.
fn cpu_seconds() -> Option<f64> {
    let stat = std::fs::read_to_string("/proc/thread-self/stat").ok()?;
    // The fields after the command's closing parenthesis: utime and stime are the 12th and 13th.
    let after = &stat[stat.rfind(')')? + 2..];
    let mut fields = after.split(' ');
    let (utime, stime): (f64, f64) = (fields.nth(11)?.parse().ok()?, fields.next()?.parse().ok()?);
    Some((utime + stime) / 100.0)
}

/// A set of bricks and what generating it cost, per run, in µs a brick.
struct Measured {
    name: &'static str,
    /// The ground at the ring's middle: its height above sea level, in metres.
    height_m: f64,
    bricks: usize,
    /// The bricks of the full set, and what the sample (`--stride`) took of them.
    full: usize,
    /// How many of the bricks made have a river or a lake that can reach them (#292).
    near_water: usize,
    /// What finding the rivers and lakes that can reach a brick cost alone, in µs a brick, as the
    /// median of the runs: the part of the cost that every brick pays for them.
    scan_micros: f64,
    /// The median µs a brick of those with a river or a lake near, and of those without: the cost
    /// of the channels, from the same set (NaN if the set has none of one).
    water_micros: (f64, f64),
    micros: Vec<f64>,
    /// The water side table's cost on top of the brick (#366): the median µs a brick of
    /// `Planet::water_entry` over the bricks of the sample, once they are made, and how many of
    /// them have an entry.
    entry_micros: f64,
    entries: usize,
    /// The CPU time of each run, in µs a brick, where the system says it (see [`cpu_seconds`]).
    cpu: Vec<f64>,
    /// How many of the bricks made were worked out Voxel by Voxel, and not decided by the
    /// shortcuts (#294): the rest are the share that the bounds decide.
    worked_out: usize,
}

impl Measured {
    fn sorted(&self) -> Vec<f64> {
        let mut sorted = self.micros.clone();
        sorted.sort_by(f64::total_cmp);
        sorted
    }

    fn median(&self) -> f64 {
        let sorted = self.sorted();
        let mid = sorted.len() / 2;
        if sorted.len() % 2 == 1 {
            sorted[mid]
        } else {
            (sorted[mid - 1] + sorted[mid]) / 2.0
        }
    }

    /// The median CPU µs a brick (NaN where the system does not say).
    fn cpu_median(&self) -> f64 {
        let mut sorted = self.cpu.clone();
        sorted.sort_by(f64::total_cmp);
        sorted.get(sorted.len() / 2).copied().unwrap_or(f64::NAN)
    }

    fn mean(&self) -> f64 {
        self.micros.iter().sum::<f64>() / self.micros.len() as f64
    }

    fn least(&self) -> f64 {
        self.micros.iter().copied().fold(f64::INFINITY, f64::min)
    }

    fn most(&self) -> f64 {
        self.micros.iter().copied().fold(0.0, f64::max)
    }
}

/// Generates `coords` (every `stride`-th) on this thread `runs` times.
fn measure(
    planet: &Planet,
    name: &'static str,
    at: [f64; 3],
    all: Vec<BrickCoord>,
    runs: usize,
    stride: usize,
    level: usize,
) -> Measured {
    let length = at.iter().map(|c| c * c).sum::<f64>().sqrt();
    let height_m = (length - planet.sea_radius()) / VOXELS_PER_METRE;
    // The coarse sets are only 27 bricks: measure all of them, not a stride's sample.
    let step = if level == 0 { stride } else { 1 };
    let coords: Vec<_> = all.iter().copied().step_by(step).collect();
    let make = |coord: BrickCoord| {
        if level == 0 {
            planet.brick(coord)
        } else {
            planet.coarse_brick(level, coord)
        }
    };
    let mut micros = Vec::with_capacity(runs);
    let mut cpu = Vec::new();
    for run in 0..runs {
        let (started, cpu_started) = (Instant::now(), cpu_seconds());
        for &coord in &coords {
            std::hint::black_box(make(coord));
        }
        let took = started.elapsed().as_secs_f64() * 1e6;
        micros.push(took / coords.len() as f64);
        if let (Some(a), Some(b)) = (cpu_started, cpu_seconds()) {
            cpu.push((b - a) * 1e6 / coords.len() as f64);
        }
        eprintln!(
            "  {name}, run {}: {:.2} us a brick{}",
            run + 1,
            micros[run],
            cpu.get(run)
                .map_or(String::new(), |c| format!(", {c:.2} us of CPU"))
        );
    }
    let mut scans: Vec<f64> = (0..runs)
        .map(|_| {
            let started = Instant::now();
            for &coord in &coords {
                std::hint::black_box(planet.water_near(level, coord));
            }
            started.elapsed().as_secs_f64() * 1e6 / coords.len() as f64
        })
        .collect();
    scans.sort_by(f64::total_cmp);
    let (wet, dry): (Vec<_>, Vec<_>) = coords
        .iter()
        .copied()
        .partition(|&coord| planet.water_near(level, coord));
    let each = |set: &[brick_store::BrickCoord]| {
        if set.is_empty() {
            return f64::NAN;
        }
        let mut times: Vec<f64> = (0..runs)
            .map(|_| {
                let started = Instant::now();
                for &coord in set {
                    std::hint::black_box(make(coord));
                }
                started.elapsed().as_secs_f64() * 1e6 / set.len() as f64
            })
            .collect();
        times.sort_by(f64::total_cmp);
        times[times.len() / 2]
    };
    let water_micros = (each(&wet), each(&dry));
    // The side table's entry of each brick, over the bricks made once (not timed).
    let made: Vec<_> = coords.iter().map(|&c| (c, make(c))).collect();
    let entries = made
        .iter()
        .filter(|(c, b)| planet.water_entry(level, *c, b).is_some())
        .count();
    let mut entry_times: Vec<f64> = (0..runs)
        .map(|_| {
            let started = Instant::now();
            for (coord, brick) in &made {
                std::hint::black_box(planet.water_entry(level, *coord, brick));
            }
            started.elapsed().as_secs_f64() * 1e6 / made.len() as f64
        })
        .collect();
    entry_times.sort_by(f64::total_cmp);
    drop(made);
    let before = planet_gen::planet::bricks_worked_out();
    for &coord in &coords {
        std::hint::black_box(make(coord));
    }
    let worked_out = planet_gen::planet::bricks_worked_out() - before;
    Measured {
        worked_out,
        name,
        height_m,
        bricks: coords.len(),
        full: all.len(),
        scan_micros: scans[scans.len() / 2],
        water_micros,
        near_water: coords
            .iter()
            .filter(|&&coord| planet.water_near(level, coord))
            .count(),
        micros,
        entry_micros: entry_times[entry_times.len() / 2],
        entries,
        cpu,
    }
}

/// The middle of the first redwood grove, a Jungle ring with a giant in it and a Temperate
/// forest's edge (#528), those that the map has.
fn giant_places(planet: &Planet, reach: i32) -> Vec<(&'static str, [f64; 3])> {
    let map = planet.map();
    let size = map.size();
    let table = planet_gen::biomes::table();
    let (forest, jungle) = (table.find("Temperate forest"), table.find("Jungle"));
    let land = |face, i, j| {
        let t = map.texel(face, i, j);
        (t.elevation >= SEA_LEVEL && t.drainage < 100 && t.lake == NO_LAKE).then_some(t.biome)
    };
    let (mut jungles, mut edges) = (Vec::new(), Vec::new());
    for face in 0..6 {
        for j in 1..size - 1 {
            for i in 1..size - 2 {
                let here = land(face, i, j);
                if here.is_some() && here == jungle {
                    jungles.push((face, i, j));
                }
                let beside = land(face, i + 1, j);
                if here == forest && beside.is_some_and(|b| Some(b) != forest && Some(b) != jungle)
                {
                    edges.push((face, i, j));
                }
            }
        }
    }
    let mut out = Vec::new();
    if let Some(grove) = planet.groves().first() {
        let radius =
            planet.sea_radius() + planet.ground_height(grove.up.map(|c| c * planet.sea_radius()));
        out.push(("grove", grove.up.map(|c| c * radius)));
    }
    let has_giant = |at: [f64; 3]| {
        let half = f64::from(reach) / 2.0;
        !planet
            .giant_sites(at.map(|c| c - half), at.map(|c| c + half))
            .is_empty()
    };
    let found = jungles[jungles.len() / 2..]
        .iter()
        .map(|&(f, i, j)| ground_of(planet, f, i, j))
        .find(|&at| has_giant(at));
    if let Some(at) = found {
        out.push(("jungle", at));
    }
    if let Some(&(f, i, j)) = edges.get(edges.len() / 2) {
        out.push(("forest edge", between(planet, f, i, j)));
    }
    out
}

/// A set made with the giants and without (`--ab`): the runs interleaved, each on a new Planet, so
/// that each starts with empty caches of sites.
fn compare(
    map: &Arc<WorldMap>,
    options: &Options,
    name: &str,
    coords: &[BrickCoord],
    level: usize,
) {
    let step = if level == 0 { options.stride } else { 1 };
    let coords: Vec<_> = coords.iter().copied().step_by(step).collect();
    // [with, without] of [cold, warm] µs a brick, a figure a run.
    let mut times = [[Vec::new(), Vec::new()], [Vec::new(), Vec::new()]];
    // Bricks not all air, mixed ones, worked out Voxel by Voxel, and a hash of them all.
    let mut counts = [(0, 0, 0, 0u64); 2];
    for run in 0..options.runs {
        for (side, giants) in [true, false].into_iter().enumerate() {
            let mut planet =
                Planet::from_shared_map(map.clone()).with_cover_density(options.cover_density);
            if !options.gullies {
                planet = planet.without_gullies();
            }
            if giants {
                planet.groves();
            } else {
                planet = planet.without_giants();
            }
            let make = |coord: BrickCoord| {
                if level == 0 {
                    planet.brick(coord)
                } else {
                    planet.coarse_brick(level, coord)
                }
            };
            let before = planet_gen::planet::bricks_worked_out();
            for cold_warm in &mut times[side] {
                let started = Instant::now();
                for &coord in &coords {
                    std::hint::black_box(make(coord));
                }
                cold_warm.push(started.elapsed().as_secs_f64() * 1e6 / coords.len() as f64);
            }
            if run == 0 {
                let worked = (planet_gen::planet::bricks_worked_out() - before) / 2;
                let mut c = (0, 0, worked, 0u64);
                for &coord in &coords {
                    let brick = make(coord);
                    c.0 += usize::from(!brick.is_air());
                    c.1 += usize::from(!brick.is_uniform());
                    c.3 = c.3.rotate_left(5) ^ brick.content_hash();
                }
                counts[side] = c;
            }
        }
    }
    let median = |v: &[f64]| {
        let mut v = v.to_vec();
        v.sort_by(f64::total_cmp);
        (v[(v.len() - 1) / 2] + v[v.len() / 2]) / 2.0
    };
    let [with, without] = &times;
    let (cold, warm) = (
        [median(&with[0]), median(&without[0])],
        [median(&with[1]), median(&without[1])],
    );
    println!(
        "{name:<12} {:>7}  cold {:>9.2} / {:>9.2} ({:.2}x)  warm {:>8.2} / {:>8.2} ({:.2}x)  not air {:>6} / {:<6}  mixed {:>6} / {:<6}  by voxel {:>6} / {:<6}  hash {:016x} / {:016x}",
        coords.len(),
        cold[0],
        cold[1],
        cold[0] / cold[1],
        warm[0],
        warm[1],
        warm[0] / warm[1],
        counts[0].0,
        counts[1].0,
        counts[0].1,
        counts[1].1,
        counts[0].2,
        counts[1].2,
        counts[0].3,
        counts[1].3,
    );
}

/// The ground above the texel `(face, i, j)`: on the ray from the centre, at the height that the
/// Planet says.
fn ground_of(planet: &Planet, face: usize, i: u32, j: u32) -> [f64; 3] {
    let direction = planet.map().texel_direction(face, i, j);
    let length = direction.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = direction.map(|d| d / length);
    let radius = planet.sea_radius() + planet.ground_height(up);
    up.map(|u| u * radius)
}

/// The ground above the middle between texel `(face, i, j)` and the next along `i`.
fn between(planet: &Planet, face: usize, i: u32, j: u32) -> [f64; 3] {
    let map = planet.map();
    let (a, b) = (
        map.texel_direction(face, i, j),
        map.texel_direction(face, i + 1, j),
    );
    let middle = [0, 1, 2].map(|k| a[k] + b[k]);
    let length = middle.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = middle.map(|d| d / length);
    let radius = planet.sea_radius() + planet.ground_height(up);
    up.map(|u| u * radius)
}

/// The texel of the highest elevation (the first in the map's order), and the land texel in the
/// middle of the coastal ones in the map's order, both of whole-map scans on one thread (a few
/// tens of ms at 2048).
fn fixed_places(map: &WorldMap) -> [(usize, u32, u32); 6] {
    let size = map.size();
    let mut highest = (0, 0, 0);
    let mut high = i16::MIN;
    let mut coast = Vec::new();
    let mut rivers = Vec::new();
    let mut borders = Vec::new();
    let mut forests = Vec::new();
    let mut meadows = Vec::new();
    let forest = planet_gen::biomes::table().find("Temperate forest");
    let meadow = planet_gen::biomes::table().find("Meadow");
    for face in 0..6 {
        for j in 0..size {
            for i in 0..size {
                // Not on a face's border texels, whose 20 m ring can cross the seam and make the
                // map's bounds over it the whole relief (#397).
                if i == 0 || j == 0 || i + 1 >= size || j + 1 >= size {
                    continue;
                }
                let texel = map.texel(face, i, j);
                if texel.elevation > high {
                    high = texel.elevation;
                    highest = (face, i, j);
                }
                // A big river (drainage 160, 1 000 texels) on land with no lake (#292).
                if texel.elevation >= SEA_LEVEL && texel.drainage >= 160 && texel.lake == NO_LAKE {
                    rivers.push((face, i, j));
                }
                if Some(texel.biome) == forest
                    && texel.elevation >= SEA_LEVEL
                    && texel.drainage < 100
                    && texel.lake == NO_LAKE
                {
                    forests.push((face, i, j));
                }
                if Some(texel.biome) == meadow
                    && texel.elevation >= SEA_LEVEL
                    && texel.drainage < 100
                    && texel.lake == NO_LAKE
                {
                    meadows.push((face, i, j));
                }
                if i + 1 < size && texel.elevation >= SEA_LEVEL && texel.drainage < 100 {
                    let next = map.texel(face, i + 1, j);
                    if next.biome != texel.biome
                        && next.elevation >= SEA_LEVEL
                        && next.drainage < 100
                        && next.lake == NO_LAKE
                        && texel.lake == NO_LAKE
                    {
                        borders.push((face, i, j));
                    }
                }
                if texel.elevation < SEA_LEVEL || i == 0 || j == 0 || i + 1 == size || j + 1 == size
                {
                    continue;
                }
                let sea_beside = [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)]
                    .into_iter()
                    .any(|(a, b)| map.texel(face, a, b).elevation < SEA_LEVEL);
                if sea_beside {
                    coast.push((face, i, j));
                }
            }
        }
    }
    let coast = coast.get(coast.len() / 2).copied().unwrap_or(highest);
    let river = rivers.get(rivers.len() / 2).copied().unwrap_or(highest);
    let border = borders.get(borders.len() / 2).copied().unwrap_or(highest);
    let forest = forests.get(forests.len() / 2).copied().unwrap_or(highest);
    let meadow = meadows.get(meadows.len() / 2).copied().unwrap_or(highest);
    [highest, coast, river, border, forest, meadow]
}

/// The shallows set (#531): sand 2.5 m under the sea beside a warm coast.
fn shallows(planet: &Planet) -> [f64; 3] {
    let map = planet.map();
    let sea = planet.sea_radius();
    let unit = |d: [f64; 3]| {
        let length = d.iter().map(|c| c * c).sum::<f64>().sqrt();
        d.map(|c| c / length)
    };
    let height = |d: [f64; 3]| planet.ground_height(d.map(|c| c * sea));
    let mut found = Vec::new();
    for face in 0..6 {
        for j in 1..map.size() - 1 {
            for i in 1..map.size() - 1 {
                let here = map.texel(face, i, j).elevation < SEA_LEVEL;
                if here == (map.texel(face, i + 1, j).elevation < SEA_LEVEL) {
                    continue;
                }
                let mut a = unit(map.texel_direction(face, i, j));
                let mut b = unit(map.texel_direction(face, i + 1, j));
                if here {
                    std::mem::swap(&mut a, &mut b);
                }
                if map.fields_and_blend_at(a).1.temperature >= 18.0 {
                    found.push((a, b));
                }
            }
        }
    }
    let sand = planet_gen::planet::SAND;
    // From the middle of them on: the first that has sand under that depth.
    let middle = found.len() / 2;
    found.rotate_left(middle);
    let on_sand = found.into_iter().find_map(|(mut a, mut b)| {
        for _ in 0..30 {
            let middle = unit([a[0] + b[0], a[1] + b[1], a[2] + b[2]]);
            if height(middle) > -2.5 * VOXELS_PER_METRE {
                a = middle;
            } else {
                b = middle;
            }
        }
        let at = b.map(|c| c * (sea + height(b) - 1.0));
        let voxel = VoxelCoord(at.map(|c| c.floor() as i32));
        // A texel of the sea may have its ground over it, and then there is no such depth.
        (height(b) < -2.0 * VOXELS_PER_METRE
            && planet.brick(voxel.brick()).get(voxel.local()) == Some(sand))
        .then(|| b.map(|c| c * (sea + height(b))))
    });
    on_sand.expect("a warm sandy coast")
}

/// The kelp set (#532): rock or gravel 5 m under the sea beside a cool coast.
fn kelp_bed(planet: &Planet) -> [f64; 3] {
    let map = planet.map();
    let sea = planet.sea_radius();
    let unit = |d: [f64; 3]| {
        let length = d.iter().map(|c| c * c).sum::<f64>().sqrt();
        d.map(|c| c / length)
    };
    let height = |d: [f64; 3]| planet.ground_height(d.map(|c| c * sea));
    let mut found = Vec::new();
    for face in 0..6 {
        for j in 1..map.size() - 1 {
            for i in 1..map.size() - 1 {
                let here = map.texel(face, i, j).elevation < SEA_LEVEL;
                if here == (map.texel(face, i + 1, j).elevation < SEA_LEVEL) {
                    continue;
                }
                let mut a = unit(map.texel_direction(face, i, j));
                let mut b = unit(map.texel_direction(face, i + 1, j));
                if here {
                    std::mem::swap(&mut a, &mut b);
                }
                if (4.0..14.0).contains(&map.fields_and_blend_at(a).1.temperature) {
                    found.push((a, b));
                }
            }
        }
    }
    // Rock (1), and gravel to basalt (5 to 11) but for the sand (6).
    let hard = [1, 5, 7, 8, 9, 10, 11];
    // From the middle of them on: the first that has hard ground under that depth.
    let middle = found.len() / 2;
    found.rotate_left(middle);
    let on_rock = found.into_iter().find_map(|(mut a, mut b)| {
        for _ in 0..30 {
            let middle = unit([a[0] + b[0], a[1] + b[1], a[2] + b[2]]);
            if height(middle) > -5.0 * VOXELS_PER_METRE {
                a = middle;
            } else {
                b = middle;
            }
        }
        let at = b.map(|c| c * (sea + height(b) - 1.0));
        let voxel = VoxelCoord(at.map(|c| c.floor() as i32));
        // A texel of the sea may have its ground over it, and then there is no such depth.
        (height(b) < -4.0 * VOXELS_PER_METRE
            && planet
                .brick(voxel.brick())
                .get(voxel.local())
                .is_some_and(|material| hard.contains(&material.0)))
        .then(|| b.map(|c| c * (sea + height(b))))
    });
    on_rock.expect("a cool rocky coast")
}

/// The bricks of the box `half` Voxels either way of the middle of the water over `at`, from the
/// ground there to the sea.
fn water_over(planet: &Planet, at: [f64; 3], half: f64) -> Vec<BrickCoord> {
    let sea = planet.sea_radius();
    let ground = at.iter().map(|c| c * c).sum::<f64>().sqrt();
    let middle = at.map(|c| c * (ground + sea) / 2.0 / ground);
    let low = middle.map(|c| ((c - half) / f64::from(BRICK_SIZE)).floor() as i32);
    let high = middle.map(|c| ((c + half) / f64::from(BRICK_SIZE)).floor() as i32);
    let mut out = Vec::new();
    for z in low[2]..=high[2] {
        for y in low[1]..=high[1] {
            for x in low[0]..=high[0] {
                let coord = BrickCoord([x, y, z]);
                let centre = coord
                    .0
                    .map(|c| (f64::from(c) + 0.5) * f64::from(BRICK_SIZE));
                let radius = centre.iter().map(|c| c * c).sum::<f64>().sqrt();
                if radius >= ground - f64::from(BRICK_SIZE) && radius <= sea + f64::from(BRICK_SIZE)
                {
                    out.push(coord);
                }
            }
        }
    }
    out
}

/// The steep set (#295): the balls of bricks round the ground of the steepest sites, and the first
/// of the sites' ground (for its height).
fn steep_ground(planet: &Planet) -> ([f64; 3], Vec<BrickCoord>) {
    let map = planet.map();
    let size = map.size();
    let mut land = Vec::new();
    for face in 0..6 {
        for j in 0..size {
            for i in 0..size {
                let texel = map.texel(face, i, j);
                let metres = f64::from(texel.elevation)
                    / f64::from(planet_gen::world_map::ELEVATION_UNITS_PER_METRE);
                if metres >= SITE_FROM_M {
                    land.push((face, i, j));
                }
            }
        }
    }
    let step = (land.len() / SITES).max(1);
    let sites: Vec<[f64; 3]> = land
        .iter()
        .step_by(step)
        .map(|&(f, i, j)| {
            let d = map.texel_direction(f, i, j);
            let length = d.iter().map(|c| c * c).sum::<f64>().sqrt();
            d.map(|c| c / length)
        })
        .collect();
    let sea = planet.sea_radius();
    let height = |d: [f64; 3]| planet.ground_height(d.map(|c| c * sea));
    let mut steep: Vec<(f64, [f64; 3])> = sites
        .iter()
        .map(|&d| {
            let beside = [d[0] + 4e-5, d[1], d[2] - 4e-5];
            let n = beside.iter().map(|c| c * c).sum::<f64>().sqrt();
            ((height(beside.map(|c| c / n)) - height(d)).abs(), d)
        })
        .collect();
    steep.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut ring = Vec::new();
    let mut first = [0.0; 3];
    for (n, &(_, d)) in steep.iter().take(BALL_SITES).enumerate() {
        let radius = sea + height(d);
        let at = d.map(|c| c * radius);
        if n == 0 {
            first = at;
        }
        let centre = VoxelCoord(at.map(|c| c.round() as i32)).brick().0;
        for x in -BALL..=BALL {
            for y in -BALL..=BALL {
                for z in -BALL..=BALL {
                    if x * x + y * y + z * z <= BALL * BALL {
                        ring.push(BrickCoord([centre[0] + x, centre[1] + y, centre[2] + z]));
                    }
                }
            }
        }
    }
    (first, ring)
}

/// The 27 bricks in the 3 by 3 by 3 block around the brick holding `spawn` at `level`.
fn spawn_coarse(spawn: [f64; 3], level: usize) -> Vec<BrickCoord> {
    let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    let base = BrickCoord(spawn.map(|c| (c / width).floor() as i32));
    let mut out = Vec::new();
    for x in -1..=1 {
        for y in -1..=1 {
            for z in -1..=1 {
                out.push(BrickCoord([base.0[0] + x, base.0[1] + y, base.0[2] + z]));
            }
        }
    }
    out
}

fn main() {
    let options = parse();
    let started = Instant::now();
    let dir = if options.cache {
        cache::default_dir()
    } else {
        None
    };
    let loaded = cache::load_or_build(
        dir.as_deref(),
        options.seed,
        options.size,
        scaling::radius_voxels(options.radius_km),
        machine::threads(),
    );
    println!(
        "world map of {} texels a face, {:?}, in {:.1?} ({:.1?} wall)",
        options.size,
        loaded.outcome,
        loaded.took,
        started.elapsed()
    );
    let wanted = Relief::of_metres(options.peak_m, options.trench_m);
    let map = if wanted == loaded.map.relief() {
        loaded.map
    } else {
        loaded.map.with_relief(wanted)
    };
    let relief = map.relief();
    println!(
        "relief: peak {} m, trench {} m ({})",
        options.peak_m,
        options.trench_m,
        if relief == Relief::DEFAULT {
            "the map's own"
        } else {
            "stretched"
        }
    );
    let [highest, coast, river, border, forest, meadow] = fixed_places(&map);
    let map = Arc::new(map);
    let planet = Planet::from_shared_map(map.clone())
        .with_cover_density(options.cover_density)
        .with_curtain_density(options.cover_density);
    let planet = if options.gullies {
        planet
    } else {
        planet.without_gullies()
    };
    let spawn = planet.spawn();
    {
        // Where the Spawn is, so that a change of its rule shows in the figures (#293, #397).
        let (face, i, j) = planet.map().locate(spawn);
        let texel = planet.map().texel(face, i, j);
        let length = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
        let info = planet.spawn_info();
        println!(
            "spawn: face {face} texel [{i}, {j}], direction ({:.4}, {:.4}, {:.4}), {:.1} m up, {}, rough {}, {}, score {}, view {:?}",
            spawn[0] / length,
            spawn[1] / length,
            spawn[2] / length,
            f64::from(texel.elevation)
                / f64::from(planet_gen::world_map::ELEVATION_UNITS_PER_METRE),
            planet_gen::biomes::table().get(texel.biome).name,
            texel.rough,
            info.step,
            info.score,
            info.view
        );
    }
    let (steep_at, steep_bricks) = steep_ground(&planet);
    let ring = |at| planet.crust_coords(at, options.reach);
    let mut places = vec![
        ("spawn ring", spawn, ring(spawn), 0),
        {
            let at = ground_of(&planet, highest.0, highest.1, highest.2);
            ("range", at, ring(at), 0)
        },
        {
            let at = ground_of(&planet, coast.0, coast.1, coast.2);
            ("coast", at, ring(at), 0)
        },
        {
            let at = ground_of(&planet, river.0, river.1, river.2);
            ("river", at, ring(at), 0)
        },
        {
            let at = between(&planet, border.0, border.1, border.2);
            ("border", at, ring(at), 0)
        },
        {
            let at = ground_of(&planet, forest.0, forest.1, forest.2);
            ("forest", at, ring(at), 0)
        },
        {
            let at = ground_of(&planet, meadow.0, meadow.1, meadow.2);
            ("meadow", at, ring(at), 0)
        },
        ("steep", steep_at, steep_bricks, 0),
        {
            let length = BADLANDS.iter().map(|c| c * c).sum::<f64>().sqrt();
            let up = BADLANDS.map(|c| c / length);
            let radius = planet.sea_radius() + planet.ground_height(up);
            let at = up.map(|c| c * radius);
            ("badlands", at, ring(at), 0)
        },
        {
            let at = shallows(&planet);
            ("shallows", at, ring(at), 0)
        },
        {
            let at = kelp_bed(&planet);
            ("kelp", at, water_over(&planet, at, 128.0), 0)
        },
    ];
    // On a Glacier (#418), at the middle one of the thick ice on dry land, where there is any.
    let iced: Vec<[f64; 3]> = {
        let map = planet.map();
        map.glaciers()
            .texels()
            .filter(|&(f, i, j, top)| {
                let texel = map.texel(f, i, j);
                let thick = i32::from(top) - i32::from(texel.elevation);
                texel.lake == NO_LAKE && texel.elevation > 0 && thick > 30 * 4
            })
            .map(|(f, i, j, _)| map.texel_direction(f, i, j))
            .collect()
    };
    // Where the warped ground (#417) still has ice there.
    let middle = iced[iced.len() / 2..]
        .iter()
        .find(|&&d| planet.map().fields_at(d).ice.is_finite());
    if let Some(&d) = middle {
        let length = d.iter().map(|c| c * c).sum::<f64>().sqrt();
        let radius = planet.sea_radius() + planet.map().fields_at(d).ice;
        let at = d.map(|c| c / length * radius);
        places.push(("glacier", at, ring(at), 0));
    }
    let giant = giant_places(&planet, options.reach);
    for &(name, at) in &giant {
        println!("{name}: at {:?}", at.map(|c| c.round()));
        places.push((name, at, ring(at), 0));
    }
    if let Some(&(_, at)) = giant.iter().find(|p| p.0 == "grove") {
        let names = [
            "grove 5", "grove 6", "grove 7", "grove 8", "grove 9", "grove 10", "grove 11",
            "grove 12",
        ];
        for (level, name) in (5..=12).zip(names) {
            places.push((name, at, spawn_coarse(at, level), level));
        }
    }
    let spawn_names = [
        "spawn 11", "spawn 12", "spawn 13", "spawn 14", "spawn 15", "spawn 16", "spawn 17",
    ];
    for (level, name) in (11..=17).zip(spawn_names) {
        places.push((name, spawn, spawn_coarse(spawn, level), level));
    }
    if let Some(only) = &options.sets {
        for name in only {
            assert!(
                places.iter().any(|(n, ..)| n == name),
                "`--sets` names an unknown set `{name}`"
            );
        }
        places.retain(|(name, ..)| only.iter().any(|s| s == name));
    }
    println!(
        "generating on one thread, {} runs of each set, ring of {} m{}",
        options.runs,
        f64::from(options.reach) / VOXELS_PER_METRE,
        if options.stride > 1 {
            format!(", every {}th brick", options.stride)
        } else {
            String::new()
        }
    );
    if options.ab {
        println!(
            "us a brick with the giants / without, medians of {} runs",
            options.runs
        );
        for (name, _, coords, level) in places {
            compare(&map, &options, name, &coords, level);
        }
        return;
    }
    let measured: Vec<Measured> = places
        .into_iter()
        .map(|(name, at, coords, level)| {
            let built = planet.gully_tiles().0;
            let measured = measure(
                &planet,
                name,
                at,
                coords,
                options.runs,
                options.stride,
                level,
            );
            let (now, held, room) = planet.gully_tiles();
            eprintln!(
                "  {name}: {} gully tiles built, {held} held of at most {room}",
                now - built
            );
            measured
        })
        .collect();
    println!();
    println!(
        "set          bricks     median us  mean us  least   most    height  with water near  of it: the scan us  decided by bounds  cpu us"
    );
    for m in &measured {
        println!(
            "{:<12} {:>9}  {:>9.2}  {:>7.2}  {:>5.2}  {:>5.2}  {:>6.0} m  {:>5.1}%  {:>17.2}  {:>9.1}%  {:>6.2}{}",
            m.name,
            m.full,
            m.median(),
            m.mean(),
            m.least(),
            m.most(),
            m.height_m,
            100.0 * m.near_water as f64 / m.bricks as f64,
            m.scan_micros,
            100.0 * (1.0 - m.worked_out as f64 / m.bricks as f64),
            m.cpu_median(),
            if m.name == "spawn ring" {
                "  <- gated"
            } else {
                ""
            }
        );
    }
    println!(
        "the water side table (#366): entries, and the median us a brick that `water_entry` adds:"
    );
    for m in &measured {
        println!(
            "  {:<12} {:>7} entries of {} bricks made, {:.3} us a brick",
            m.name, m.entries, m.bricks, m.entry_micros
        );
    }
    println!("median us a brick with water near / without, in the same set:");
    for m in &measured {
        println!(
            "  {:<12} {:>7.2} / {:.2}",
            m.name, m.water_micros.0, m.water_micros.1
        );
    }
    if let Some(path) = &options.json {
        std::fs::write(path, json(&options, &measured)).expect("write --json");
        println!("figures written to {}", path.display());
    }
}

/// The figures as JSON, by hand: this crate has no serializer.
fn json(options: &Options, measured: &[Measured]) -> String {
    let list = |values: &[f64]| {
        values
            .iter()
            .map(|v| format!("{v:.3}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let sets: Vec<String> = measured
        .iter()
        .map(|m| {
            format!(
                "    {{\"name\": \"{}\", \"bricks\": {}, \"bricks_made\": {}, \"ground_height_m\": {:.1}, \"near_water\": {}, \"scan_us_per_brick\": {:.3}, \"worked_out\": {}, \"entries\": {}, \"entry_us_per_brick\": {:.3}, \"cpu_us_per_brick_median\": {:.3}, \"us_per_brick\": {{\"median\": {:.3}, \"mean\": {:.3}, \"least\": {:.3}, \"most\": {:.3}, \"runs\": [{}]}}}}",
                m.name,
                m.full,
                m.bricks,
                m.height_m,
                m.near_water,
                m.scan_micros,
                m.worked_out,
                m.entries,
                m.entry_micros,
                m.cpu_median(),
                m.median(),
                m.mean(),
                m.least(),
                m.most(),
                list(&m.micros),
            )
        })
        .collect();
    format!(
        "{{\n  \"seed\": {},\n  \"radius_km\": {},\n  \"map_size\": {},\n  \"peak_m\": {},\n  \"trench_m\": {},\n  \"reach_voxels\": {},\n  \"threads\": 1,\n  \"runs\": {},\n  \"stride\": {},\n  \"generator_version\": {},\n  \"sets\": [\n{}\n  ]\n}}\n",
        options.seed,
        options.radius_km,
        options.size,
        options.peak_m,
        options.trench_m,
        options.reach,
        options.runs,
        options.stride,
        planet_gen::GENERATOR_VERSION,
        sets.join(",\n"),
    )
}
