//! Maps of the reefs, the sea ice and the shore as the bricks have them, and the time to make the
//! bricks of a coast and of an open sea (#562). Run it before and after a change and compare.
//! `cargo run --release -p planet-gen --example sea_measure -- <directory for the maps>`
//!
//! It uses only what every branch has, so the same file runs on the branch to compare with.
// A measurement tool: its points only choose where to look, so their last bit does not matter.
#![allow(clippy::disallowed_methods)]

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Arc;
use std::time::Instant;

use brick_store::{Brick, BrickCoord};
use planet_gen::biomes;
use planet_gen::planet::Planet;
use planet_gen::world_map::{WORLD_MAP_SIZE, WorldMap};

/// Samples along each side of a map.
const SIDE: i32 = 256;
/// Voxels between samples of a reef map, so that it is 205 m across at every level: the reefs'
/// noise is tens of metres wide. The other maps have one Voxel of their level between samples.
const REEF_STEP: f64 = 16.0;
const ICE: u16 = 15;
const REEF: u16 = 66;
/// Water, and the sea's plants, which stand in it.
const WET: [u16; 6] = [27, 83, 210, 211, 212, 241];

/// The first direction of a golden-angle spiral that `wanted` takes.
fn place(planet: &Planet, wanted: impl Fn(f64, &biomes::Biome) -> bool) -> [f64; 3] {
    const N: u32 = 20_000;
    (0..N)
        .map(|n| {
            let z = 1.0 - (2.0 * f64::from(n) + 1.0) / f64::from(N);
            let round = f64::from(n) * 2.399_963_229_728_653;
            let flat = (1.0 - z * z).sqrt();
            [flat * round.cos(), flat * round.sin(), z]
        })
        .find(|up| {
            let at = up.map(|c| c * planet.sea_radius());
            let biome = biomes::table().get(planet.biome_at(at, 1.0));
            wanted(planet.ground_height(at), biome)
        })
        .expect("such a sea")
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let long = v.iter().map(|c| c * c).sum::<f64>().sqrt();
    v.map(|c| c / long)
}

/// The direction of sample `(i, j)` of the map round `up`, `step` Voxels between samples.
fn sample(planet: &Planet, up: [f64; 3], step: f64, i: i32, j: i32) -> [f64; 3] {
    let east = unit([-up[1], up[0], 0.0]);
    let north = [
        up[1] * east[2] - up[2] * east[1],
        up[2] * east[0] - up[0] * east[2],
        up[0] * east[1] - up[1] * east[0],
    ];
    let [x, y] = [i, j].map(|k| f64::from(k - SIDE / 2) * step / planet.sea_radius());
    unit(std::array::from_fn(|a| up[a] + east[a] * x + north[a] * y))
}

/// The brick at `coord` of mip `level`.
fn brick_at(planet: &Planet, level: usize, coord: BrickCoord) -> Brick {
    if level == 0 {
        planet.brick(coord)
    } else {
        planet.coarse_brick(level, coord)
    }
}

struct Bricks<'a> {
    planet: &'a Planet,
    level: usize,
    made: BTreeMap<[i32; 3], Brick>,
}

impl Bricks<'_> {
    /// The Material of the Voxel of the level that holds `point`, 0 for air.
    fn at(&mut self, point: [f64; 3]) -> u16 {
        let size = f64::from(1u32 << self.level);
        let voxel = point.map(|c| (c / size).floor() as i32);
        let coord = voxel.map(|v| v.div_euclid(8));
        let brick = self
            .made
            .entry(coord)
            .or_insert_with(|| brick_at(self.planet, self.level, BrickCoord(coord)));
        brick
            .get(voxel.map(|v| v.rem_euclid(8) as u8))
            .map_or(0, |m| m.0)
    }
}

/// Writes the map of the `level` round `up`, `step` Voxels between samples: `#` where `marked`
/// says so.
fn map(
    planet: &Planet,
    up: [f64; 3],
    level: usize,
    step: f64,
    path: &str,
    marked: impl Fn(&mut Bricks, [f64; 3]) -> bool,
) -> f64 {
    let mut bricks = Bricks {
        planet,
        level,
        made: BTreeMap::new(),
    };
    let mut out = std::fs::File::create(path).expect("a map file");
    let mut count = 0u32;
    for j in 0..SIDE {
        let row: String = (0..SIDE)
            .map(|i| {
                let yes = marked(&mut bricks, sample(planet, up, step, i, j));
                count += u32::from(yes);
                if yes { '#' } else { '.' }
            })
            .collect();
        writeln!(out, "{row}").expect("a row");
    }
    f64::from(count) / f64::from(SIDE * SIDE)
}

/// Seconds to make the bricks of `level` in a slab of 16 by 16 bricks from the floor at `up` to
/// the sea's surface, at most 6 bricks under each, one after another.
fn time(world: &Arc<WorldMap>, up: [f64; 3], level: usize) -> (usize, f64) {
    let planet = Planet::from_shared_map(world.clone());
    let width = f64::from(8u32 << level);
    let sea = planet.sea_radius();
    let mut coords = std::collections::BTreeSet::new();
    for j in 0..32 {
        for i in 0..32 {
            let at = sample(
                &planet,
                up,
                width / 2.0,
                i + SIDE / 2 - 16,
                j + SIDE / 2 - 16,
            );
            let floor = planet.ground_height(at.map(|c| c * sea)).min(0.0);
            let mut radius = sea + floor - width;
            while radius < sea + width && radius < sea + floor + 6.0 * width {
                coords.insert(at.map(|c| (c * radius / width).floor() as i32));
                radius += width / 2.0;
            }
            coords.insert(at.map(|c| (c * sea / width).floor() as i32));
        }
    }
    // A Planet with empty caches.
    let planet = Planet::from_shared_map(world.clone());
    let began = Instant::now();
    for &coord in &coords {
        std::hint::black_box(brick_at(&planet, level, BrickCoord(coord)));
    }
    (coords.len(), began.elapsed().as_secs_f64())
}

fn main() {
    let dir = std::env::args().nth(1).expect("a directory for the maps");
    let what = std::env::args().nth(2).unwrap_or_default();
    let world = Arc::new(WorldMap::generate(1, WORLD_MAP_SIZE));
    let planet = Planet::from_shared_map(world.clone());
    let coast = place(&planet, |h, _| h.abs() < 4.0);
    let open = place(&planet, |h, _| h < -1200.0);
    let reef = place(&planet, |h, b| {
        h < -20.0 && h > -f64::from(b.reef_depth) + 20.0
    });
    let ice = place(&planet, |h, b| b.sea_ice && h < -40.0);
    // As `client lookdev --at` takes them: the poles are on y, longitude is from x to z.
    for (name, up) in [
        ("coast", coast),
        ("open", open),
        ("reef", reef),
        ("ice", ice),
    ] {
        let (lat, lon) = (up[1].asin().to_degrees(), up[2].atan2(up[0]).to_degrees());
        println!("{name}: {lat:.5},{lon:.5}");
    }
    let sea = planet.sea_radius();
    if what != "time" {
        for level in 0..9 {
            let share = map(
                &planet,
                reef,
                level,
                REEF_STEP,
                &format!("{dir}/reef_{level}.txt"),
                {
                    |bricks, up| {
                        // Down from just over the ground to the first Voxel that is not wet.
                        let size = f64::from(1u32 << bricks.level);
                        let height = bricks.planet.ground_height(up.map(|c| c * sea));
                        let mut radius = sea + (height + 8.0 * size).min(-size / 2.0);
                        for _ in 0..40 {
                            let material = bricks.at(up.map(|c| c * radius));
                            if material != 0 && !WET.contains(&material) {
                                return material == REEF;
                            }
                            radius -= size;
                        }
                        false
                    }
                },
            );
            println!("reef level {level}: {:.2}% of the floor", 100.0 * share);
            let share = map(
                &planet,
                coast,
                level,
                f64::from(1u32 << level),
                &format!("{dir}/shore_{level}.txt"),
                {
                    |bricks, up| {
                        let size = f64::from(1u32 << bricks.level);
                        let material = bricks.at(up.map(|c| c * (sea - size / 2.0)));
                        material != 0 && !WET.contains(&material)
                    }
                },
            );
            println!("shore level {level}: {:.2}% land", 100.0 * share);
        }
        for level in 0..9 {
            let share = map(
                &planet,
                ice,
                level,
                f64::from(1u32 << level),
                &format!("{dir}/ice_{level}.txt"),
                {
                    |bricks, up| {
                        let size = f64::from(1u32 << bricks.level);
                        bricks.at(up.map(|c| c * (sea - size / 2.0))) == ICE
                    }
                },
            );
            println!("ice level {level}: {:.2}% of the sea", 100.0 * share);
        }
    }
    for (name, up) in [("coast", coast), ("open sea", open)] {
        for level in [0, 2, 4, 6] {
            let mut runs: Vec<(usize, f64)> = (0..3).map(|_| time(&world, up, level)).collect();
            runs.sort_by(|a, b| a.1.total_cmp(&b.1));
            let (bricks, seconds) = runs[1];
            println!(
                "time {name} level {level}: {bricks} bricks in {seconds:.3} s, {:.1} us each",
                1e6 * seconds / bricks as f64
            );
        }
    }
}
