//! What the Plants (#205) cost a brick, level by level: the bricks of one level, in a block
//! round the ground of a forest, made on one thread with and without Plants, in µs a brick.
//!
//! `cargo run --release -p planet-gen --example plant_level_cost -- [OPTIONS]`
//!
//! * `--runs N`: how many times each block is made (default 3); the figure is the median of the
//!   runs' medians.
//! * `--half B`: the block is `2 * B + 1` bricks along each axis (default 3: 343 bricks), centred
//!   on the brick of the level that holds the ground.
//! * `--levels A..B`: the levels (default 0..9).
//! * `--biomes A,B`: the Biomes whose land the blocks are on (default "Temperate forest,Jungle").
//! * `--size TEXELS`, `--seed N`, `--no-cache`: as in `gen_cost`.
//!
//! A block is made of bricks of one level that are air (most of them, above a forest), ground and
//! rock, as a ring of the level is. Bricks that are all rock, and all sky above the reach of a
//! Plant, are the cheap ones; the Plants add to the ones that have air within a Plant's reach.
//! The time is wall time on one thread: read it on a quiet machine.

use std::time::Instant;

use brick_store::BrickCoord;
use planet_gen::planet::Planet;
use planet_gen::world_map::cache;
use planet_gen::world_map::{NO_LAKE, SEA_LEVEL, WORLD_RADIUS, WorldMap};

const SEED: u64 = 0xB4A7_A9AC;

fn arg(name: &str) -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == name {
            return args.next();
        }
    }
    None
}

/// The ground above the texel: on the ray from the centre, at the height that the Planet says.
fn ground_of(planet: &Planet, face: usize, i: u32, j: u32) -> [f64; 3] {
    let direction = planet.map().texel_direction(face, i, j);
    let length = direction.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = direction.map(|d| d / length);
    let radius = planet.sea_radius() + planet.ground_height(up);
    up.map(|u| u * radius)
}

/// The land texel in the middle of the land of the Biome `name` (in the map's order) that has no
/// river or lake.
fn middle_of(map: &WorldMap, name: &str) -> Option<(usize, u32, u32)> {
    let id = planet_gen::biomes::table().find(name)?;
    let size = map.size();
    let mut found = Vec::new();
    for face in 0..6 {
        for j in 0..size {
            for i in 0..size {
                let t = map.texel(face, i, j);
                if t.biome == id
                    && t.elevation >= SEA_LEVEL
                    && t.drainage < 100
                    && t.lake == NO_LAKE
                {
                    found.push((face, i, j));
                }
            }
        }
    }
    found.get(found.len() / 2).copied()
}

fn make(planet: &Planet, level: usize, coord: BrickCoord) {
    if level == 0 {
        std::hint::black_box(planet.brick(coord));
    } else {
        std::hint::black_box(planet.coarse_brick(level, coord));
    }
}

/// Microseconds a brick: (median, mean, 99th percentile, worst).
fn time(planet: &Planet, level: usize, coords: &[BrickCoord]) -> (f64, f64, f64, f64) {
    let mut each: Vec<f64> = coords
        .iter()
        .map(|&c| {
            let start = Instant::now();
            make(planet, level, c);
            start.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    each.sort_by(f64::total_cmp);
    let n = each.len();
    (
        each[n / 2],
        each.iter().sum::<f64>() / n as f64,
        each[(n * 99 / 100).min(n - 1)],
        each[n - 1],
    )
}

fn main() {
    let runs: usize = arg("--runs").map_or(3, |v| v.parse().expect("--runs N"));
    let half: i32 = arg("--half").map_or(3, |v| v.parse().expect("--half B"));
    let size: u32 = arg("--size").map_or(2048, |v| v.parse().expect("--size TEXELS"));
    let seed: u64 = arg("--seed").map_or(SEED, |v| v.parse().expect("--seed N"));
    let levels = arg("--levels").map_or((0, 9), |v| {
        let (a, b) = v.split_once("..").expect("--levels A..B");
        (a.parse().expect("A"), b.parse().expect("B"))
    });
    let biomes = arg("--biomes").unwrap_or_else(|| "Temperate forest,Jungle".to_string());
    let dir = if std::env::args().any(|a| a == "--no-cache") {
        None
    } else {
        cache::default_dir()
    };
    let load =
        || cache::load_or_build(dir.as_deref(), seed, size, WORLD_RADIUS, machine::threads()).map;
    let planet = Planet::new(load());
    let bare = Planet::new(load()).without_plants();
    println!(
        "block of {0}x{0}x{0} bricks round the ground, {runs} runs, one thread; us a brick",
        2 * half + 1
    );
    println!(
        "biome            level  bricks  without: median  mean   p99   worst   with: median  mean   p99   worst   with/without (mean)"
    );
    for name in biomes.split(',') {
        let Some((face, i, j)) = middle_of(planet.map(), name) else {
            println!("{name}: no land texel");
            continue;
        };
        let at = ground_of(&planet, face, i, j);
        for level in levels.0..=levels.1 {
            let width = 8.0 * f64::from(1u32 << level);
            let centre = at.map(|c| (c / width).floor() as i32);
            let mut coords = Vec::new();
            for z in -half..=half {
                for y in -half..=half {
                    for x in -half..=half {
                        coords.push(BrickCoord([centre[0] + x, centre[1] + y, centre[2] + z]));
                    }
                }
            }
            let median = |p: &Planet| {
                let mut all: Vec<(f64, f64, f64, f64)> =
                    (0..runs).map(|_| time(p, level, &coords)).collect();
                all.sort_by(|a, b| a.1.total_cmp(&b.1));
                all[all.len() / 2]
            };
            let (off, on) = (median(&bare), median(&planet));
            println!(
                "{:<16} {:>5}  {:>6}  {:>16.2} {:>6.2} {:>5.1} {:>7.1}  {:>16.2} {:>6.2} {:>5.1} {:>7.1}   {:>6.2}",
                name,
                level,
                coords.len(),
                off.0,
                off.1,
                off.2,
                off.3,
                on.0,
                on.1,
                on.2,
                on.3,
                on.1 / off.1
            );
        }
    }
}
