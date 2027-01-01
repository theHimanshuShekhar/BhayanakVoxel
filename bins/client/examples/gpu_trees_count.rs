//! Throwaway (#562, GPU trees trial), stage 1: where the processor's time for Plants goes. The
//! disc of each level is that of `gpu_coarse_count` (setting 0.8), but it is sampled as whole
//! patches of columns, so that neighbouring bricks share the kept Plants as they do in a load.
//! One thread. `timed` has the timers on, `off` has them off (the same work), `replay` runs each
//! tree's Voxel-part tests again, a part at a time.
//!
//! `cargo run --release -p client --example gpu_trees_count -- [--place spawn] [--patches 2]
//! [--levels 0-8]`

use std::f64::consts::{PI, TAU};
use std::sync::atomic::Ordering;
use std::time::Instant;

use brick_store::{BrickCoord, BrickSource, Family, Memoized, VOXELS_PER_METRE};
use planet_gen::planet::levers::Levers;
use planet_gen::planet::plant_count::{self as count, Counts, KINDS, REPLAYS, Stats};
use planet_gen::planet::{Planet, PlanetSource};
use planet_gen::world_map::{NO_LAKE, SEA_LEVEL, WORLD_MAP_SIZE, WORLD_RADIUS, WorldMap, cache};
use render::WaterTier;
use render::lod::{Bands, Horizon, Reach, brick_distance};

const SEED: u64 = 0xB4A7_A9AC;
const HEADROOM: f64 = 150.0 * VOXELS_PER_METRE;
const NAMES: [&str; KINDS] = ["trees", "ground cover", "hanging and water", "blades"];

fn length(v: [f64; 3]) -> f64 {
    v.iter().map(|c| c * c).sum::<f64>().sqrt()
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let n = length(v);
    v.map(|c| c / n)
}

/// The land texel in the middle (in the map's order) of those that `wanted` takes.
fn middle(map: &WorldMap, wanted: impl Fn(usize, u32, u32) -> bool) -> Option<(usize, u32, u32)> {
    let mut found = Vec::new();
    for face in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let t = map.texel(face, i, j);
                if t.elevation >= SEA_LEVEL
                    && t.drainage < 100
                    && t.lake == NO_LAKE
                    && wanted(face, i, j)
                {
                    found.push((face, i, j));
                }
            }
        }
    }
    found.get(found.len() / 2).copied()
}

/// The places of the measurement: a name and where the camera is.
fn cameras(planet: &Planet) -> Vec<(&'static str, [f64; 3])> {
    let map = planet.map();
    let sea = planet.sea_radius();
    let eye = |d: [f64; 3]| {
        let d = unit(d);
        let ground = planet.ground_height(d.map(|c| c * sea)).max(0.0);
        d.map(|c| c * (sea + ground + 2.0 * VOXELS_PER_METRE))
    };
    let biome = |name: &str| {
        let id = planet_gen::biomes::table().find(name).expect("a Biome");
        middle(map, |f, i, j| map.texel(f, i, j).biome == id)
            .map(|(face, i, j)| eye(map.texel_direction(face, i, j)))
    };
    [
        ("spawn", Some(eye(unit(planet.spawn())))),
        ("grove", planet.groves().first().map(|g| eye(g.up))),
        ("forest", biome("Temperate forest")),
        ("meadow", biome("Meadow")),
    ]
    .into_iter()
    .filter_map(|(name, at)| at.map(|at| (name, at)))
    .collect()
}

/// What a level costs, over its whole disc.
#[derive(Clone, Default)]
struct Level {
    seconds: f64,
    stats: Weighted,
    families: u64,
    sampled: f64,
}

/// [`Stats`] with weights: seconds, and counts as they were sampled.
#[derive(Clone, Default)]
struct Weighted {
    secs: [[f64; count::STAGES]; KINDS],
    replay: [[f64; REPLAYS]; KINDS],
    counts: [Counts; KINDS],
}

impl Weighted {
    fn add(&mut self, stats: &Stats, weight: f64) {
        for k in 0..KINDS {
            for (a, b) in self.secs[k].iter_mut().zip(stats.secs[k]) {
                *a += b * weight;
            }
            for (a, b) in self.replay[k].iter_mut().zip(stats.replay[k]) {
                *a += b * weight;
            }
        }
        let mut sum = Stats {
            counts: self.counts,
            ..Stats::default()
        };
        sum.add(&Stats {
            counts: stats.counts,
            ..Stats::default()
        });
        self.counts = sum.counts;
    }

    fn join(&mut self, other: &Weighted) {
        self.add(
            &Stats {
                secs: other.secs,
                replay: other.replay,
                counts: other.counts,
            },
            1.0,
        );
    }
}

/// Patch `index` of the parent level `parent` round `camera`: the columns of a square of them,
/// each walked down from over its ground.
fn patch(
    planet: &Planet,
    source: &PlanetSource,
    camera: [f64; 3],
    parent: usize,
    index: u64,
    patches: u64,
) -> Level {
    let level = parent;
    let side = (48u32 >> (parent - 1)).max(8);
    let mut out = Level::default();
    let sea = planet.sea_radius();
    let width = f64::from(8u32 << level);
    let widest = Bands::standard(0.8);
    let horizon = Horizon::new(sea);
    let reach = Reach {
        horizon: Some(horizon),
        ..Reach::NONE
    };
    let seen = reach.from(camera);
    let peak = f64::from(planet.map().relief().peak);
    let hidden = horizon.tangent(length(camera)) + horizon.tangent(sea + peak + HEADROOM);
    let radius = (widest.d0() * f64::from(1u32 << level)).min(hidden) * 1.2 + 2.0 * width;
    let widest_angle = (radius / sea).min(PI);

    // The R2 sequence, even over the cap's area. The first patch is the camera's own place.
    let u = (index as f64 * 0.754_877_666_246_692_8).fract();
    let v = (index as f64 * 0.569_840_290_998_053_3).fract();
    let cos = 1.0 - (u + 0.02).fract() * (1.0 - widest_angle.cos()) * 0.6;
    let sin = (1.0 - cos * cos).max(0.0).sqrt();
    let up = unit(camera);
    let other = if up[1].abs() > 0.9 { 0 } else { 1 };
    let mut east = [0.0; 3];
    east[other] = 1.0;
    let along = east[0] * up[0] + east[1] * up[1] + east[2] * up[2];
    let east = unit(std::array::from_fn(|a| east[a] - along * up[a]));
    let north = [
        up[1] * east[2] - up[2] * east[1],
        up[2] * east[0] - up[0] * east[2],
        up[0] * east[1] - up[1] * east[0],
    ];
    let (s, c) = (TAU * v).sin_cos();
    let d: [f64; 3] = std::array::from_fn(|a| cos * up[a] + sin * (c * east[a] + s * north[a]));

    let ground = planet.ground_height(d.map(|x| x * sea)).max(0.0);
    let r = sea + ground;
    let point = d.map(|x| x * r);
    let axis = (0..3)
        .max_by(|&a, &b| d[a].abs().total_cmp(&d[b].abs()))
        .expect("three axes");
    let sign = d[axis].signum();
    let head = HEADROOM / d[axis].abs() + 2.0 * width;
    let memo = Memoized::with_slots(source.clone(), 1 << 14);
    let buried = |at: [i32; 3]| {
        let at = BrickCoord(at);
        memo.solid_below(level, at)
            && !(memo.water_in_reach(level, at) && memo.see_through(level, at))
    };
    for (i, j) in (0..side).flat_map(|i| (0..side).map(move |j| (i, j))) {
        let mut over = point;
        over[(axis + 1) % 3] += (f64::from(i) - f64::from(side) / 2.0) * width;
        over[(axis + 2) % 3] += (f64::from(j) - f64::from(side) / 2.0) * width;
        let dir = unit(over);
        let height = planet.ground_height(dir.map(|x| x * sea)).max(0.0);
        let mut coord = over.map(|x| (x / width).floor() as i32);
        coord[axis] = ((dir[axis] * (sea + height) + sign * head) / width).floor() as i32;
        for _ in 0..(head / width).ceil() as u32 + 64 {
            let at = coord;
            coord[axis] -= sign as i32;
            let under = buried(at)
                && (0..6).all(|face| {
                    let mut next = at;
                    next[face / 2] += if face % 2 == 0 { -1 } else { 1 };
                    buried(next)
                });
            if under {
                break;
            }
            let brick = BrickCoord(at);
            let distance = brick_distance(camera, level, brick);
            if !widest.split(level, distance, None) || !seen.in_cap(level, brick, false) {
                continue;
            }
            // What the walk did is not part of the family's time.
            count::take();
            let began = Instant::now();
            if !source.air_below(level, brick) {
                let family = Family::make(&memo, level, brick, 0);
                for &child in &family.plants {
                    let made = memo.plant_brick(level - 1, child);
                    if !made.is_air() {
                        std::hint::black_box(memo.solid_below(level - 1, child));
                    }
                }
                std::hint::black_box(&family);
                out.families += 1;
            }
            out.seconds += began.elapsed().as_secs_f64();
            out.stats.add(&count::take(), 1.0);
        }
    }
    // The patch stands for this many patches of the cap that was sampled (the inner 0.6 of it).
    let cap = TAU * (1.0 - widest_angle.cos());
    let weight =
        cap * r * r * d[axis].abs() / (width * width) / f64::from(side * side) / patches as f64;
    let mut weighted = Level {
        families: out.families,
        sampled: out.seconds,
        seconds: out.seconds * weight,
        stats: Weighted::default(),
    };
    weighted.stats.add(
        &Stats {
            secs: out.stats.secs,
            replay: out.stats.replay,
            counts: out.stats.counts,
        },
        weight,
    );
    weighted
}

fn percent(part: f64, whole: f64) -> f64 {
    100.0 * part / whole.max(f64::MIN_POSITIVE)
}

fn report(place: &str, mode: &str, levels: &[(usize, Level)]) {
    let mut all = Level::default();
    for (_, level) in levels {
        all.seconds += level.seconds;
        all.sampled += level.sampled;
        all.families += level.families;
        all.stats.join(&level.stats);
    }
    println!("\n## {place} ({mode})\n");
    println!(
        "sampled: {:.2} s, {} families; whole discs: {:.1} s",
        all.sampled, all.families, all.seconds
    );
    if mode == "off" || mode == "bare" {
        for (l, level) in levels {
            println!(
                "level {l}: sampled {:.3} s, whole disc {:.1} s",
                level.sampled, level.seconds
            );
        }
        return;
    }
    let mut near = Level::default();
    for (_, level) in levels.iter().filter(|(l, _)| *l <= 5) {
        near.seconds += level.seconds;
        near.stats.join(&level.stats);
    }
    let rows: Vec<(String, &Level)> = levels
        .iter()
        .map(|(l, level)| (l.to_string(), level))
        .chain([("0 to 5".to_string(), &near), ("all".to_string(), &all)])
        .collect();
    println!(
        "\n| level | share of all time | terrain | 1a candidates | 1b search | 2a habit | 2b build | 3 parts | 4 tests | 5 rest | blades: find, mark, rest | brick questions | water entries | crystals | other | GPU limit: 4 | GPU limit: 3+4 |"
    );
    println!("|{}", " --- |".repeat(17));
    for (name, level) in &rows {
        let t = level.seconds;
        let secs = &level.stats.secs;
        let stage = |s: usize| (0..KINDS).map(|k| secs[k][s]).sum::<f64>();
        // The parts of the Plants that have shapes: the blades have none.
        let shaped = |s: usize| (0..count::BLADES).map(|k| secs[k][s]).sum::<f64>();
        let sum: f64 = (0..count::STAGES).map(stage).sum();
        let b = &secs[count::BLADES];
        println!(
            "| {name} | {:.1}% | {:.1}% | {:.1}% | {:.1}% | {:.1}% | {:.1}% | {:.1}% | {:.1}% | {:.1}% | {:.1} / {:.1} / {:.1}% | {:.1}% | {:.1}% | {:.1}% | {:.1}% | {:.1}% | {:.1}% |",
            percent(t, all.seconds),
            percent(stage(count::TERRAIN), t),
            percent(shaped(count::SITES), t),
            percent(shaped(count::FIND), t),
            percent(shaped(count::HABIT), t),
            percent(shaped(count::GROW), t),
            percent(shaped(count::CHOOSE), t),
            percent(shaped(count::TEST), t),
            percent(shaped(count::REST), t),
            percent(b[count::FIND] + b[count::SITES], t),
            percent(b[count::TEST], t),
            percent(b[count::REST] + b[count::CHOOSE], t),
            percent(stage(count::ANSWERS), t),
            percent(stage(count::ENTRY), t),
            percent(stage(count::CRYSTALS), t),
            percent(t - sum, t),
            percent(shaped(count::TEST), t),
            percent(shaped(count::TEST) + shaped(count::CHOOSE), t),
        );
    }
    println!("\n### {place}: by kind (share of all brick-making time at that level)\n");
    println!(
        "| level | kind | 1 sites | 2 growing | 3 parts | 4 tests | 5 rest | all Plant time |"
    );
    println!("|{}", " --- |".repeat(8));
    for (name, level) in &rows {
        for (k, kind) in NAMES.iter().enumerate() {
            let secs = &level.stats.secs[k];
            if secs[1..count::ANSWERS].iter().sum::<f64>() < 0.0005 * level.seconds {
                continue;
            }
            let cell = |s: usize| percent(secs[s], level.seconds);
            println!(
                "| {name} | {kind} | {:.1}% | {:.1}% | {:.1}% | {:.1}% | {:.1}% | {:.1}% |",
                cell(count::FIND) + cell(count::SITES),
                cell(count::HABIT) + cell(count::GROW),
                cell(count::CHOOSE),
                cell(count::TEST),
                cell(count::REST),
                percent(secs[1..count::ANSWERS].iter().sum(), level.seconds)
            );
        }
    }
    println!("\n### {place}: counts (per brick and layer that has a part near)\n");
    println!(
        "| level | kind | Plants | parts | Voxels in part spheres | tests | hits | cube hit rate | Plants grown | bricks per grown Plant |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    for (name, level) in &rows {
        for (k, kind) in NAMES.iter().enumerate() {
            let c = &level.stats.counts[k];
            if c.bricks_with_parts == 0 && c.cubes_found + c.cubes_made == 0 {
                continue;
            }
            let per = |n: u64| n as f64 / c.bricks_with_parts.max(1) as f64;
            println!(
                "| {name} | {kind} | {:.1} | {:.0} | {:.0} | {:.0} | {:.0} | {:.1}% | {} | {:.1} |",
                per(c.plants),
                per(c.parts),
                per(c.pairs),
                per(c.tests),
                per(c.hits),
                percent(c.cubes_found as f64, (c.cubes_found + c.cubes_made) as f64),
                c.grown,
                c.plants as f64 / c.grown.max(1) as f64
            );
        }
    }
    if mode == "replay" {
        println!(
            "\n### {place}: step 4, run again a part at a time (share of the replayed test time)\n"
        );
        println!(
            "| level | kind | list | shape without bark relief | bark relief | holes and shell | Material and bark pattern |"
        );
        println!("| --- | --- | --- | --- | --- | --- | --- |");
        for (name, level) in &rows {
            for (k, kind) in NAMES.iter().enumerate() {
                let r = &level.stats.replay[k];
                if r[4] <= 0.0 {
                    continue;
                }
                println!(
                    "| {name} | {kind} | {:.0}% | {:.0}% | {:.0}% | {:.0}% | {:.0}% |",
                    percent(r[0], r[4]),
                    percent(r[1] - r[0], r[4]),
                    percent(r[2] - r[1], r[4]),
                    percent(r[3] - r[2], r[4]),
                    percent(r[4] - r[3], r[4])
                );
            }
        }
    }
}

fn main() {
    let mut patches = 2u64;
    let mut only = None;
    let mut modes = vec!["off".to_string(), "timed".to_string(), "replay".to_string()];
    let mut levels: (usize, usize) = (0, 8);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args.next().unwrap_or_else(|| panic!("{arg} needs a value"));
        match arg.as_str() {
            "--patches" => patches = value.parse().expect("a number"),
            "--place" => only = Some(value),
            "--modes" => modes = value.split(',').map(str::to_string).collect(),
            "--levels" => {
                let (a, b) = value.split_once('-').expect("as 0-8");
                levels = (a.parse().expect("a level"), b.parse().expect("a level"));
            }
            _ => panic!("unknown argument {arg}"),
        }
    }
    let dir = cache::default_dir();
    let load = || {
        cache::load_or_build(
            dir.as_deref(),
            SEED,
            WORLD_MAP_SIZE,
            WORLD_RADIUS,
            machine::threads(),
        )
        .map
    };
    let planet = || {
        let planet = Planet::new(load())
            .with_water_reach(WaterTier::CEILING.depth())
            .with_levers(Levers::FULL);
        planet.groves();
        planet
    };
    let cameras = cameras(&planet());
    for &(place, camera) in cameras
        .iter()
        .filter(|c| only.as_deref().is_none_or(|name| name == c.0))
    {
        // The tables that the whole process builds once are built before the first run.
        {
            let warm = planet();
            let source = PlanetSource::new(warm.clone());
            patch(&warm, &source, camera, 4, 0, 1);
        }
        for mode in &modes {
            let code = match mode.as_str() {
                // No Plants at all: what the load is without them, as a check on the timers.
                "off" | "bare" => count::OFF,
                "timed" => count::TIMED,
                "replay" => count::REPLAY,
                _ => panic!("unknown mode {mode}"),
            };
            // Fresh caches for each run.
            let mut planet = planet();
            if mode == "bare" {
                planet = planet.without_plants();
            }
            let source = PlanetSource::new(planet.clone());
            count::MODE.store(code, Ordering::Relaxed);
            let made: Vec<(usize, Level)> = (levels.0..=levels.1)
                .map(|l| {
                    let mut sum = Level::default();
                    for index in 0..patches {
                        let one = patch(&planet, &source, camera, l + 1, index, patches);
                        sum.seconds += one.seconds;
                        sum.sampled += one.sampled;
                        sum.families += one.families;
                        sum.stats.join(&one.stats);
                    }
                    (l, sum)
                })
                .collect();
            count::MODE.store(count::OFF, Ordering::Relaxed);
            report(place, mode, &made);
        }
    }
}
