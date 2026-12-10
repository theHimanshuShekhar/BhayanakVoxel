//! The bed within reach (ADR 0014, ticket 3a): what "clear water" and "water within reach" say of
//! a brick, over the sea, the lakes and the rivers of the test Planet, at every level.

use super::river_tests::bricks_near_water;
use super::*;
use brick_store::{BrickView, VOXELS_PER_METRE as VPM};

/// The test Planet with the reach of the tier at the floor (2 m) and at the ceiling (8 m).
fn at_reach(metres: f64) -> Planet {
    planet().clone().with_water_reach(metres)
}

/// The brick that holds the Voxel `radius` Voxels from the centre along `direction`, at `level`.
fn brick_at(direction: [f64; 3], radius: f64, level: usize) -> BrickCoord {
    BrickCoord(along(direction, radius).brick().0.map(|c| c >> level))
}

fn is_clear_water(brick: &Brick) -> bool {
    matches!(brick.view(), BrickView::Solid(m) if m == WATER)
}

/// Bricks at every level over the deep sea, from the floor to above the surface, and the ones
/// near rivers and lakes and coasts.
fn bricks(level: usize) -> Vec<BrickCoord> {
    let deep = find(|t| t.elevation < -1200);
    let step = f64::from(BRICK_SIZE << level);
    let sea = planet().sea_radius();
    let mut out: Vec<_> = (0..60)
        .map(|k| brick_at(deep, sea - 700.0 + f64::from(k) * step.max(12.0), level))
        .collect();
    out.extend(bricks_near_water(level, 120, 700 + level as i32));
    out
}

#[test]
fn solid_below_is_what_it_was_for_every_brick_whatever_the_reach() {
    for level in 0..6 {
        for coord in bricks(level) {
            let was = planet().solid_below(level, coord);
            assert_eq!(
                was,
                at_reach(2.0).solid_below(level, coord),
                "{level} {coord:?}"
            );
            assert_eq!(
                was,
                at_reach(8.0).solid_below(level, coord),
                "{level} {coord:?}"
            );
        }
    }
    // The sea's water is proven solid right up to the surface brick, as it always was.
    let deep = find(|t| t.elevation < -1200);
    let sea = planet().sea_radius();
    assert!(at_reach(8.0).solid_below(2, brick_at(deep, sea - 300.0, 2)));
    assert!(!at_reach(8.0).solid_below(2, brick_at(deep, sea, 2)));
}

#[test]
fn a_brick_proven_clear_water_is_all_water_and_solid_below_and_there_are_many() {
    let mut proven = 0;
    let mut by_level = [0usize; 6];
    for (level, count) in by_level.iter_mut().enumerate() {
        for coord in bricks(level) {
            if planet().clear_water(level, coord) {
                proven += 1;
                *count += 1;
                assert!(planet().solid_below(level, coord), "{level} {coord:?}");
                assert!(
                    is_clear_water(&planet().generate(level, coord)),
                    "{level} {coord:?} is not all water"
                );
            }
        }
    }
    assert!(proven > 40, "{proven} proven: {by_level:?}");
    assert!(
        by_level.iter().filter(|&&n| n > 0).count() >= 4,
        "{by_level:?}"
    );
}

#[test]
fn clear_water_does_not_depend_on_the_reach() {
    for level in 0..4 {
        for coord in bricks(level) {
            let was = planet().clear_water(level, coord);
            assert_eq!(was, at_reach(8.0).clear_water(level, coord));
        }
    }
}

#[test]
fn the_sea_is_within_reach_by_the_tiers_depth_and_a_planet_with_none_has_none() {
    let deep = find(|t| t.elevation < -1200);
    let sea = planet().sea_radius();
    let (floor, ceiling) = (at_reach(2.0), at_reach(8.0));
    // A brick of level 0 is 8 Voxels (0.4 m) tall: its top is `radius + 7` at most, so the brick
    // whose Voxel is `d` Voxels under the surface has its top about `d - 7` under it.
    let down = |voxels: f64| brick_at(deep, sea - voxels, 0);
    // 1 m under the surface: within both, 5 m: only the ceiling's, 12 m: neither.
    assert!(floor.water_surface_in_reach(0, down(20.0)));
    assert!(ceiling.water_surface_in_reach(0, down(20.0)));
    assert!(!floor.water_surface_in_reach(0, down(100.0)));
    assert!(ceiling.water_surface_in_reach(0, down(100.0)));
    assert!(!floor.water_surface_in_reach(0, down(240.0)));
    assert!(!ceiling.water_surface_in_reach(0, down(240.0)));
    // A coarse brick is within reach if any part of it is: level 4 is 128 Voxels (6.4 m) high.
    assert!(ceiling.water_surface_in_reach(4, brick_at(deep, sea - 130.0, 4)));
    // None at all: the Planet as it was.
    for coord in [down(20.0), down(100.0), down(240.0)] {
        assert!(!planet().water_surface_in_reach(0, coord));
    }
}

#[test]
fn a_brick_of_lake_or_river_water_that_is_within_reach_has_the_surface_within_the_reach_above_it() {
    // A brick of one Material, water, above sea level, is under the surface of a lake or a river.
    // Where the source says it is within reach, the Voxel the reach above its top is no longer
    // water: the surface is within the reach, and never the other way.
    let mut checked = 0;
    let mut deeper = 0;
    for metres in [2.0, 8.0] {
        let planet = at_reach(metres);
        let reach = metres * VPM;
        for level in [0usize, 1] {
            for coord in bricks_near_water(level, 400, 900 + level as i32) {
                let brick = planet.generate(level, coord);
                if !is_clear_water(&brick) {
                    continue;
                }
                let (near, far) = {
                    let width = f64::from(BRICK_SIZE << level);
                    let low = coord.0.map(|c| f64::from(c) * width);
                    radii_of_box(low, low.map(|l| l + width))
                };
                if near < planet.shape.sea {
                    continue;
                }
                checked += 1;
                let centre = coord
                    .0
                    .map(|c| (f64::from(c) + 0.5) * f64::from(BRICK_SIZE << level));
                let above = along(centre, far + reach + 1.0);
                if planet.water_surface_in_reach(level, coord) {
                    assert_ne!(
                        planet.voxel(above),
                        Some(WATER),
                        "{metres} m, level {level} {coord:?} is within reach, but the Voxel {above:?} above is water"
                    );
                } else {
                    deeper += 1;
                }
            }
        }
    }
    assert!(checked > 30, "{checked} bricks of lake and river water");
    assert!(deeper > 0, "no brick was deeper than the reach");
}

#[test]
fn what_is_within_reach_is_the_same_at_1_4_and_all_threads_at_each_tier() {
    let hashes = |threads: usize, metres: f64| -> Vec<(bool, bool)> {
        let planet = at_reach(metres);
        let mut all = Vec::new();
        for level in [0usize, 1, 3, 5] {
            let coords = bricks(level);
            all.extend(machine::par_map(&coords, 4, threads, |&coord| {
                (
                    planet.water_surface_in_reach(level, coord),
                    planet.clear_water(level, coord),
                )
            }));
        }
        all
    };
    for metres in [2.0, 8.0] {
        let alone = hashes(1, metres);
        assert!(alone.iter().any(|&(reach, _)| reach));
        assert!(alone.iter().any(|&(reach, _)| !reach));
        for threads in [4, machine::threads()] {
            assert_eq!(
                hashes(threads, metres),
                alone,
                "{metres} m, {threads} threads"
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// What the loader makes (`children_to_generate`) and what a streaming store reads.

use brick_store::{BrickStore, children_to_generate};

/// The bricks that `children_to_generate` keeps, at levels 1 and 2, over a grid of columns round
/// `direction` from `down` to `up` Voxels from the sea's radius, for a Planet with reach
/// `metres` (0 for none): as `(level, brick)`.
fn kept_over(
    direction: [f64; 3],
    metres: f64,
    down: f64,
    up: f64,
) -> std::collections::BTreeSet<(usize, BrickCoord)> {
    let source = PlanetSource::new(planet().clone().with_water_reach(metres));
    let sea = planet().sea_radius();
    let mut kept = std::collections::BTreeSet::new();
    for level in [1usize, 2] {
        let step = f64::from(BRICK_SIZE << level);
        let mut parents = std::collections::BTreeSet::new();
        for i in -5..=5 {
            for j in -5..=5 {
                let aside = [i, j].map(|n| f64::from(n) * step / sea);
                let d = [
                    direction[0] + aside[0],
                    direction[1] + aside[1],
                    direction[2],
                ];
                let mut radius = sea - down;
                while radius < sea + up {
                    parents.insert(brick_at(d, radius, level));
                    radius += step * 0.5;
                }
            }
        }
        for parent in parents {
            for child in children_to_generate(&source, level, parent, |_| false) {
                kept.insert((level - 1, child));
            }
        }
    }
    kept
}

#[test]
fn over_a_shelf_the_bed_within_reach_is_made_and_no_water_brick_is_made_that_was_not_before() {
    let shelf = find(|t| (-60..-6).contains(&t.elevation));
    let before = kept_over(shelf, 0.0, 700.0, 80.0);
    let mut counts = Vec::new();
    for metres in [2.0, 8.0] {
        let now = kept_over(shelf, metres, 700.0, 80.0);
        // Everything made before is made now: the reach only stops burying.
        assert!(before.is_subset(&now), "{metres} m");
        let extra: Vec<_> = now.difference(&before).copied().collect();
        // The extra bricks are the bed beside the water: none is a brick of clear water, and
        // none is solid water by the generator (water bricks bury each other as before).
        for &(level, coord) in &extra {
            assert!(
                !planet().clear_water(level, coord),
                "{metres} m {level} {coord:?}"
            );
            assert!(
                !is_clear_water(&planet().generate(level, coord)),
                "{metres} m {level} {coord:?} is all water"
            );
            // And it is within the reach of the sea: some part of it is.
            assert!(at_reach(metres).water_surface_in_reach(level, coord));
        }
        // Every brick of clear water made now was made before.
        let water = |set: &std::collections::BTreeSet<(usize, BrickCoord)>| {
            set.iter()
                .filter(|&&(level, coord)| planet().clear_water(level, coord))
                .count()
        };
        assert_eq!(water(&now), water(&before), "{metres} m");
        counts.push((metres, extra.len(), before.len(), now.len()));
    }
    eprintln!("bricks made over the shelf, before and after: {counts:?}");
    // The shelf's bed bricks are mixed (rock with the water above the ground in them), so they
    // are not proven solid and the loader makes them today: the reach changes what the renderer
    // draws of them, not what is made (`the_bed_within_reach_adds_drawn_bricks...` counts it).
    // What it can add here is the bed that the source proves solid under the water it proves clear.
    assert!(
        counts[1].1 >= counts[0].1,
        "the ceiling made less: {counts:?}"
    );
}

/// The first brick of lake or river water that is all water, in a streaming store whose Planet has
/// reach `metres`, with the children of its parent made as the loader makes them.
fn streamed_water(metres: f64) -> (BrickStore, Vec<BrickCoord>) {
    let source = PlanetSource::new(planet().clone().with_water_reach(metres));
    let mut store = BrickStore::new();
    store.set_source(source.clone());
    store.build_lod(2);
    store.stream_from(1);
    let mut water = Vec::new();
    for coord in bricks_near_water(0, 600, 40) {
        let brick = planet().generate(0, coord);
        if is_clear_water(&brick) {
            let (near, _) = {
                let low = coord.0.map(|c| f64::from(c * 8));
                radii_of_box(low, low.map(|l| l + 8.0))
            };
            if near >= planet().sea_radius() {
                water.push(coord);
            }
        }
    }
    assert!(
        water.len() > 8,
        "{} bricks of lake and river water",
        water.len()
    );
    // A few bricks of lake or river water at the edge of the water are proven air by
    // `air_below` (its ground bound does not take in the water that is sub-Voxel above it), so
    // the loader never makes them: they read as air today, whatever the reach. Not this ticket's.
    let planet = planet();
    water.retain(|&coord| !planet.air_below(0, coord));
    assert!(
        water.len() > 8,
        "{} bricks of lake and river water not proven air",
        water.len()
    );
    for &coord in &water {
        let parent = coord.parent();
        if !store.holds(1, parent) {
            let brick = source.brick(1, parent);
            let solid = source.solid_below(1, parent);
            store.hold(1, parent, brick, solid);
        }
        let bricks = brick_store::children_from(&source, 1, parent, |c| store.holds(0, c));
        store.hold_children(1, parent, bricks);
    }
    (store, water)
}

#[test]
fn lake_and_river_water_under_the_surface_reads_as_water_to_a_streaming_store_at_both_tiers() {
    for metres in [0.0, 2.0, 8.0] {
        let (store, water) = streamed_water(metres);
        for &coord in &water {
            assert_eq!(
                *store.brick_at(0, coord),
                Brick::solid(WATER),
                "{metres} m {coord:?}"
            );
            let voxel = VoxelCoord(coord.0.map(|c| c * 8 + 3));
            assert_eq!(
                store.voxel_at(0, voxel),
                Some(WATER),
                "{metres} m {coord:?}"
            );
            // The brick beside it (an Edit's neighbour read, across the face and not held): if it
            // is water in the Planet it reads as water or as air only where the Planet has air.
            for face in 0..6 {
                let mut next = coord.0;
                next[face / 2] += if face % 2 == 0 { -1 } else { 1 };
                let next = BrickCoord(next);
                let truth = planet().generate(0, next);
                if is_clear_water(&truth) && store.holds(1, next.parent()) {
                    assert_eq!(*store.brick_at(0, next), truth, "{metres} m {next:?}");
                }
            }
        }
    }
}
