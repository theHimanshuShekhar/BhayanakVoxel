//! Rivers and lakes in the Planet (#292): the bounds that the shortcuts of `terrain` rest on hold
//! over bricks near them, at every level; a coarse brick's solidity is the untinted rule's, and
//! the tint (#266) only changes the Material; and the bricks are the same whatever the threads.

use super::*;
use crate::world_map::{NO_LAKE, NO_RECEIVER};

/// Bricks of level `level` near the river and lake texels of the test Planet's map, chosen by a
/// hash: the same ones every run. Each is over a place within a few bricks of a river or a lake,
/// at the ground, above it or under it.
fn bricks_near_water(level: usize, count: usize, salt: i32) -> Vec<BrickCoord> {
    let map = planet().map();
    let mut texels = Vec::new();
    for f in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let t = map.texel(f, i, j);
                if t.lake != NO_LAKE || (t.drainage >= 112 && t.receiver != NO_RECEIVER) {
                    texels.push((f, i, j));
                }
            }
        }
    }
    assert!(texels.len() > 50, "{} texels with water", texels.len());
    let size = f64::from(BRICK_SIZE << level);
    (0..count as i32)
        .map(|k| {
            let h = |n: i32| crate::hash(SEED ^ 0x292, [k, n, salt]);
            let (f, i, j) = texels[h(0) as usize % texels.len()];
            // Up to half a texel off the middle, so that the brick is at the bank and across.
            let spread = std::f64::consts::FRAC_PI_2 / f64::from(map.size()) * 0.5;
            let middle = map.texel_direction(f, i, j);
            let shifted: [f64; 3] = std::array::from_fn(|a| {
                middle[a] + ((h(1 + a as i32) % 2001) as f64 / 1000.0 - 1.0) * spread
            });
            let d = shifted.map(|c| c / distance(shifted));
            let height = planet().ground_height(d) + ((h(5) % 9) as f64 - 4.0) * size;
            ancestor_of(along(d, planet().sea_radius() + height).brick(), level)
        })
        .collect()
}

fn ancestor_of(coord: BrickCoord, levels: usize) -> BrickCoord {
    (0..levels).fold(coord, |c, _| c.parent())
}

/// The bounds that `terrain` is given for the brick, and the rivers it found for it.
fn bounds_and_near(samples: &Samples) -> ((f64, f64), Option<Rc<Near>>) {
    let corners: [[f64; 3]; 8] =
        std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
    let near = Near::build(
        planet().map(),
        &samples.corners_with_neighbours(),
        samples.size,
    )
    .map(Rc::new);
    (
        planet().ground_range_near(&corners, samples.size, near.as_deref()),
        near,
    )
}

/// The ground and the water at every Voxel of a brick are within the bounds it is given, over
/// bricks near rivers and lakes at levels 0 to 8: the channel's depth is in the Relief bound, the
/// water's height in its own, and the thickened gorge of a coarse level in the same one.
#[test]
fn the_bounds_over_bricks_near_rivers_and_lakes_hold_at_every_level() {
    let (mut with_river, mut wet, mut cut) = (0, 0, 0);
    for level in 0..=8usize {
        for coord in bricks_near_water(level, 60, level as i32) {
            let samples = Samples::new(level, coord);
            let ((low, high), near) = bounds_and_near(&samples);
            let mut cache = detail::Cache::for_brick(samples.size).with_near(near.clone());
            with_river += usize::from(near.is_some());
            for k in 0..512usize {
                let local = [k & 7, k >> 3 & 7, k >> 6 & 7].map(|v| v as u8);
                let point = samples.at(local);
                let fields = planet().map().fields_at(point);
                let relief =
                    planet().relief_at(point, distance(point), fields, samples.size, &mut cache);
                let h = fields.elevation + relief.offset;
                assert!(
                    low - 1e-6 <= h && h <= high + 1e-6,
                    "level {level} {coord:?} {local:?}: {h} not in {low}..{high}"
                );
                if let Some(near) = &near {
                    if relief.water > f64::NEG_INFINITY {
                        wet += 1;
                        assert!(
                            relief.water <= near.water + 1e-6,
                            "level {level} {coord:?}: water {} over {}",
                            relief.water,
                            near.water
                        );
                    }
                    cut += usize::from(relief.offset < -1.0);
                }
            }
        }
    }
    assert!(
        with_river > 100 && wet > 100 && cut > 100,
        "{with_river} {wet} {cut}"
    );
}

/// A coarse brick near a river is solid where the untinted rule says, Voxel by Voxel: the tint
/// takes the Material of a Voxel the river crosses, never its shape (ADR 0002).
#[test]
fn the_tint_of_a_river_changes_the_material_of_a_coarse_voxel_and_not_its_solidity() {
    let (mut tinted, mut solid) = (0, 0);
    for level in 1..=8usize {
        for coord in bricks_near_water(level, 40, 100 + level as i32) {
            let samples = Samples::new(level, coord);
            let (_, near) = bounds_and_near(&samples);
            let brick = planet().evaluate_without_tubes(&samples);
            let mut cache = detail::Cache::for_brick(samples.size).with_near(near);
            for k in 0..512usize {
                let local = [k & 7, k >> 3 & 7, k >> 6 & 7].map(|v| v as u8);
                let point = samples.at(local);
                let untinted = planet().ground_at(point, samples.size, &mut cache);
                assert_eq!(
                    brick.get(local).is_some(),
                    untinted.is_some(),
                    "level {level} {coord:?} {local:?}"
                );
                solid += usize::from(untinted.is_some());
                tinted += usize::from(brick.get(local) == Some(WATER) && untinted != Some(WATER));
            }
        }
    }
    assert!(solid > 1000 && tinted > 0, "{solid} solid, {tinted} tinted");
}

/// Bricks near rivers and lakes agree with their Voxels, whichever shortcut decided them.
#[test]
fn bricks_by_rivers_and_lakes_are_what_their_voxels_are() {
    let mut mixed = 0;
    for coord in bricks_near_water(0, 120, 200) {
        assert_brick_is_its_voxels(planet(), coord);
        mixed += usize::from(!planet().brick(coord).is_uniform());
    }
    assert!(mixed > 10, "{mixed}");
}

/// The bricks near rivers and lakes are the same at 1, 4 and all threads, level by level.
#[test]
fn the_bricks_by_rivers_and_lakes_are_the_same_at_1_4_and_all_threads() {
    let hashes = |threads: usize| -> Vec<u64> {
        let mut all = Vec::new();
        for level in [0usize, 2, 5] {
            let coords = bricks_near_water(level, 80, 300 + level as i32);
            all.extend(machine::par_map(&coords, 4, threads, |&coord| {
                planet().generate(level, coord).content_hash()
            }));
        }
        all
    };
    let alone = hashes(1);
    assert!(alone.iter().any(|&h| h != alone[0]));
    for threads in [4, machine::threads()] {
        assert_eq!(hashes(threads), alone, "{threads} threads");
    }
}
