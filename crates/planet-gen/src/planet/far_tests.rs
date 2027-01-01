//! The far looks' tests (#791, #793), for the throwaway trial.

use std::collections::BTreeMap;
use std::time::Instant;

use brick_store::{FarBricks, Material, Trunks, mix};
use materials::MaterialTable;

use super::tests::planet;
use super::trees::canopy::CANOPY_FROM;
use super::trees::tests::texels_of;
use super::*;
use crate::world_map::{NO_LAKE, NO_RECEIVER};

const PLAIN: FarBricks = FarBricks {
    mix: false,
    canopy: false,
    cover: false,
    trunks: Trunks::Bark,
    grass: false,
};
const MIX: FarBricks = FarBricks {
    mix: true,
    canopy: false,
    cover: false,
    trunks: Trunks::Bark,
    grass: false,
};
const CANOPY: FarBricks = FarBricks {
    mix: false,
    canopy: true,
    cover: false,
    trunks: Trunks::Bark,
    grass: false,
};
const BOTH: FarBricks = FarBricks {
    mix: true,
    canopy: true,
    cover: false,
    trunks: Trunks::Bark,
    grass: false,
};

/// Voxels of level 0 in a metre.
const METRE: f64 = 20.0;

fn variant(far: FarBricks) -> Planet {
    Planet::from_shared_map(planet().shared_map()).with_far_bricks(far)
}

/// A forest, a redwood grove and open land.
fn places() -> [(&'static str, [f64; 3]); 3] {
    let middle = |name| {
        let found = texels_of(name, 64);
        found[found.len() / 2]
    };
    [
        ("forest", middle("Temperate forest")),
        ("grove", planet().groves()[0].up),
        ("open land", middle("Meadow")),
    ]
}

/// The point of the ground under the direction `up`, in Voxels of level 0.
fn on_ground(planet: &Planet, up: [f64; 3]) -> [f64; 3] {
    let radius = planet.sea_radius() + planet.ground_height(up);
    up.map(|c| c * radius)
}

/// The bricks of `level` within `reach` bricks of the ground under `up`, along each axis.
fn around(planet: &Planet, up: [f64; 3], level: usize, reach: i32) -> Vec<BrickCoord> {
    let width = f64::from(8u32 << level);
    let centre = on_ground(planet, up).map(|c| (c / width).floor() as i32);
    let mut found = Vec::new();
    for z in -reach..=reach {
        for y in -reach..=reach {
            for x in -reach..=reach {
                found.push(BrickCoord([centre[0] + x, centre[1] + y, centre[2] + z]));
            }
        }
    }
    found
}

fn brick_of(planet: &Planet, level: usize, coord: BrickCoord) -> Brick {
    if level == 0 {
        planet.brick(coord)
    } else {
        planet.coarse_brick(level, coord)
    }
}

fn voxels(brick: &Brick) -> impl Iterator<Item = Material> + '_ {
    (0..512).filter_map(|at: usize| brick.get([at % 8, at / 8 % 8, at / 64].map(|c| c as u8)))
}

#[test]
fn the_far_looks_give_the_same_bricks_at_1_4_and_all_threads() {
    for far in [MIX, CANOPY, BOTH] {
        let planet = variant(far);
        for (name, up) in places() {
            for level in [1, 4, 7, 8, 10] {
                let coords = around(&planet, up, level, 1);
                let (min, max) = (coords[0], coords[coords.len() - 1]);
                let hashes = |threads: usize| {
                    crate::par_bricks_on(threads, min, max, |coord| {
                        Some(planet.coarse_brick(level, coord).content_hash())
                    })
                };
                let alone = hashes(1);
                for threads in machine::thread_counts([4, machine::threads()]) {
                    assert_eq!(hashes(threads), alone, "{far:?} {name} {level} {threads}");
                }
            }
        }
    }
}

#[test]
fn the_far_looks_leave_the_near_levels_as_they_were() {
    let plain = variant(PLAIN);
    for (far, levels) in [(MIX, 1), (CANOPY, CANOPY_FROM), (BOTH, 1)] {
        let planet = variant(far);
        for (name, up) in places() {
            for level in 0..levels {
                for coord in around(&plain, up, level, 1) {
                    assert_eq!(
                        brick_of(&planet, level, coord).content_hash(),
                        brick_of(&plain, level, coord).content_hash(),
                        "{far:?} {name} level {level} {coord:?}"
                    );
                }
            }
        }
    }
}

/// The middles of some river texels of the map, the same ones every run.
fn rivers(count: usize) -> Vec<[f64; 3]> {
    let map = planet().map();
    let mut found = Vec::new();
    for f in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let t = map.texel(f, i, j);
                if t.lake == NO_LAKE && t.drainage >= 112 && t.receiver != NO_RECEIVER {
                    found.push(map.texel_direction(f, i, j));
                }
            }
        }
    }
    let step = (found.len() / count).max(1);
    found.into_iter().step_by(step).take(count).collect()
}

/// The mixed Voxels of the bricks of `level` round `up`, as (all, of ground with ground, with a
/// leaf, with water), each checked for what it is made of.
fn mixes_round(planet: &Planet, up: [f64; 3], level: usize) -> [u64; 4] {
    let mut found = [0; 4];
    for coord in around(planet, up, level, 1) {
        for material in voxels(&brick_of(planet, level, coord)) {
            let Some((a, b, _)) = mix::parts(material) else {
                continue;
            };
            assert!(level >= mix::FROM_LEVEL, "a mix at level 0");
            assert!(mix::is_ground(a), "{level}: {a:?} with {b:?}");
            assert!(
                mix::is_ground(b) || mix::TINTS.contains(&b.0),
                "{level}: {a:?} with {b:?}"
            );
            let kind = if mix::is_ground(b) {
                1
            } else if b == WATER {
                3
            } else {
                2
            };
            found[0] += 1;
            found[kind] += 1;
        }
    }
    found
}

#[test]
fn a_mix_is_of_two_ground_materials_or_of_ground_and_a_tint() {
    let planet = variant(MIX);
    let mut all = [0u64; 4];
    // The trees' tint starts above the levels with Plants' shapes, so the levels go past them.
    for (name, up) in places() {
        for level in 0..=12 {
            let found = mixes_round(&planet, up, level);
            eprintln!("{name} level {level}: mixes [all, ground, leaf, water] {found:?}");
            all = std::array::from_fn(|i| all[i] + found[i]);
        }
    }
    for level in [5, 7, 9, 11] {
        let mut found = [0; 4];
        for up in rivers(12) {
            let here = mixes_round(&planet, up, level);
            found = std::array::from_fn(|i| found[i] + here[i]);
        }
        eprintln!("rivers level {level}: mixes [all, ground, leaf, water] {found:?}");
        all = std::array::from_fn(|i| all[i] + found[i]);
    }
    // Sparse woods and biome borders, from places spread over the whole Planet.
    let map = planet.map();
    let spread: Vec<[f64; 3]> = (0..6)
        .flat_map(|f| (0..16).map(move |k| (f, k)))
        .map(|(f, k)| {
            let at = |n: u32| n * map.size() / 4 + map.size() / 8;
            map.texel_direction(f, at(k % 4), at(k / 4))
        })
        .collect();
    for level in [6, 9, 10] {
        let mut found = [0; 4];
        for &up in &spread {
            let here = mixes_round(&planet, up, level);
            found = std::array::from_fn(|i| found[i] + here[i]);
        }
        eprintln!("spread level {level}: mixes [all, ground, leaf, water] {found:?}");
        all = std::array::from_fn(|i| all[i] + found[i]);
    }
    assert!(all[1] > 0, "no mix of two grounds");
    assert!(all[2] > 0, "no mix with leaves");
    assert!(all[3] > 0, "no mix with water");
}

/// The linear colour of a Material, a mix's by its quarters.
fn colour(material: Material) -> [f64; 3] {
    let plain = |m: Material| {
        let def = MaterialTable::built_in()
            .defs()
            .iter()
            .find(|d| d.id == m.0)
            .unwrap_or_else(|| panic!("no Material {}", m.0));
        def.colour.map(f64::from)
    };
    match mix::parts(material) {
        Some((a, b, quarters)) => {
            let (a, b, share) = (plain(a), plain(b), f64::from(quarters) / 4.0);
            std::array::from_fn(|c| a[c] * (1.0 - share) + b[c] * share)
        }
        None => plain(material),
    }
}

/// What a column of Voxels of one level shows from above: the highest solid Voxel over a point.
struct Columns<'a> {
    planet: &'a Planet,
    level: usize,
    bricks: BTreeMap<BrickCoord, Brick>,
}

impl Columns<'_> {
    /// The Material of the highest solid Voxel over the ground at `point`, up the radius from
    /// `above` metres over the ground to `below` metres under it, and the height of its middle
    /// above the ground, in metres.
    fn top(&mut self, point: [f64; 3], above: f64, below: f64) -> Option<(Material, f64)> {
        let size = f64::from(1u32 << self.level);
        let radius = point.iter().map(|c| c * c).sum::<f64>().sqrt();
        let up = point.map(|c| c / radius);
        let (planet, level) = (self.planet, self.level);
        let ground = planet.sea_radius() + planet.ground_height(up);
        let mut height = above * METRE;
        while height > -below * METRE {
            let voxel = up.map(|c| (c * (ground + height) / size).floor() as i64);
            let coord = BrickCoord(voxel.map(|v| v.div_euclid(8) as i32));
            let local = voxel.map(|v| v.rem_euclid(8) as u8);
            let brick = self
                .bricks
                .entry(coord)
                .or_insert_with(|| brick_of(planet, level, coord));
            if let Some(material) = brick.get(local) {
                let middle = voxel.map(|v| (v as f64 + 0.5) * size);
                let at = middle.iter().map(|c| c * c).sum::<f64>().sqrt();
                return Some((material, (at - ground) / METRE));
            }
            // Finely, so that a Voxel that the radius only clips at a corner is not stepped over:
            // a Voxel behind it may be buried, and hold what no view sees.
            height -= size / 32.0;
        }
        None
    }
}

/// `count` by `count` points of the ground, over a square of `wide` metres round `up`.
fn patch(planet: &Planet, up: [f64; 3], wide: f64, count: u32) -> Vec<[f64; 3]> {
    let centre = on_ground(planet, up);
    let flat = |a: [f64; 3]| {
        let along = a[0] * up[0] + a[1] * up[1] + a[2] * up[2];
        let v: [f64; 3] = std::array::from_fn(|i| a[i] - up[i] * along);
        let length = v.iter().map(|c| c * c).sum::<f64>().sqrt();
        v.map(|c| c / length)
    };
    let ahead = flat(if up[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    });
    let aside = [
        up[1] * ahead[2] - up[2] * ahead[1],
        up[2] * ahead[0] - up[0] * ahead[2],
        up[0] * ahead[1] - up[1] * ahead[0],
    ];
    let step = wide * METRE / f64::from(count);
    let mut points = Vec::new();
    for j in 0..count {
        for i in 0..count {
            let [s, t] = [i, j].map(|k| (f64::from(k) + 0.5) * step - wide * METRE / 2.0);
            points.push(std::array::from_fn(|a| {
                centre[a] + ahead[a] * s + aside[a] * t
            }));
        }
    }
    points
}

#[test]
#[ignore = "prints a table: run with --release --ignored --nocapture"]
fn print_the_mean_colour_of_a_patch_of_ground_by_level() {
    for (name, up) in places() {
        let points = patch(planet(), up, 102.4, 32);
        let mut base = None;
        for (look, far) in [("plain", PLAIN), ("mix", MIX)] {
            let planet = variant(far).without_plants();
            for level in 0..=8 {
                let mut columns = Columns {
                    planet: &planet,
                    level,
                    bricks: BTreeMap::new(),
                };
                let (mut sum, mut count) = ([0.0; 3], 0.0);
                // Two Voxels of the level more, above and below.
                let more = 2.0 * f64::from(1u32 << level) / METRE;
                for &point in &points {
                    if let Some((material, _)) = columns.top(point, 2.0 + more, 3.0 + more) {
                        let c = colour(material);
                        sum = std::array::from_fn(|i| sum[i] + c[i]);
                        count += 1.0;
                    }
                }
                let mean = sum.map(|c| c / f64::max(count, 1.0));
                let first = *base.get_or_insert(mean);
                let drift = (0..3)
                    .map(|i| (mean[i] - first[i]).abs())
                    .fold(0.0, f64::max);
                println!(
                    "{name} {look} level {level}: {:.3} {:.3} {:.3}, drift {drift:.3}",
                    mean[0], mean[1], mean[2]
                );
            }
        }
    }
}

/// The share of the points of a patch with a tree over them, and the trees' mean height there, in
/// metres: a column whose top is more than 4 m above the ground is a tree's.
fn trees_over(planet: &Planet, level: usize, points: &[[f64; 3]]) -> (f64, f64) {
    let mut columns = Columns {
        planet,
        level,
        bricks: BTreeMap::new(),
    };
    let (mut covered, mut heights) = (0.0, 0.0);
    for &point in points {
        if let Some((_, above)) = columns.top(point, 110.0, 5.0)
            && above > 4.0
        {
            covered += 1.0;
            heights += above;
        }
    }
    (
        covered / points.len() as f64,
        heights / f64::max(covered, 1.0),
    )
}

/// The bounds are guesses of what reads as the same forest; the printed numbers are the result.
#[test]
fn the_canopy_stands_as_high_and_covers_as_much_as_the_single_trees_below_it() {
    let trees = variant(PLAIN);
    let canopy = variant(CANOPY);
    for (name, up) in places() {
        let points = patch(&trees, up, 204.8, 64);
        let (cover, height) = trees_over(&trees, CANOPY_FROM - 1, &points);
        let (far_cover, far_height) = trees_over(&canopy, CANOPY_FROM, &points);
        println!(
            "{name}: single trees cover {cover:.2}, {height:.1} m; canopy {far_cover:.2}, {far_height:.1} m"
        );
        assert!((cover - far_cover).abs() < 0.3, "{name}: cover");
        if cover > 0.2 {
            assert!((height - far_height).abs() < 8.0, "{name}: height");
        }
    }
}

#[test]
#[ignore = "times bricks: set BHAYANAK_FAR_BRICKS and run with --release --ignored --nocapture"]
fn time_the_far_bricks_by_level() {
    let planet = planet();
    let places = places();
    println!("far bricks: {:?}", FarBricks::get());
    for (name, up) in places {
        for level in (1..=8).rev() {
            let coords = around(planet, up, level, 2);
            let start = Instant::now();
            let solid = coords
                .iter()
                .filter(|&&coord| !planet.coarse_brick(level, coord).is_air())
                .count();
            let each = start.elapsed().as_secs_f64() * 1e6 / coords.len() as f64;
            println!(
                "{name} level {level}: {each:.0} us a brick, {solid} of {} not air",
                coords.len()
            );
        }
    }
}
