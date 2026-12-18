//! The bed within reach (ADR 0014, ticket 3a): what "clear water" and "water within reach" say of
//! a brick, over the sea, the lakes and the rivers of the test Planet, at every level.

use super::river_tests::{Water as Kind, bricks_near_water, bricks_near_water_of};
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

#[test]
fn air_below_is_the_same_at_1_4_and_all_threads_near_water() {
    let answers = |threads: usize| -> Vec<bool> {
        let mut all = Vec::new();
        for level in [0usize, 1, 2, 4] {
            let coords = bricks_near_water(level, 400, 900 + level as i32);
            all.extend(machine::par_map(&coords, 4, threads, |&coord| {
                planet().air_below(level, coord)
            }));
        }
        all
    };
    let alone = answers(1);
    assert!(alone.iter().any(|&air| air));
    assert!(alone.iter().any(|&air| !air));
    for threads in [4, machine::threads()] {
        assert_eq!(answers(threads), alone, "{threads} threads");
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
fn streamed_water(kind: Kind, metres: f64) -> (BrickStore, Vec<BrickCoord>) {
    let source = PlanetSource::new(planet().clone().with_water_reach(metres));
    let mut store = BrickStore::new();
    store.set_source(source.clone());
    store.build_lod(2);
    store.stream_from(1);
    let mut water = Vec::new();
    // Rivers are shallow beside lakes: fewer of the bricks near them are all water.
    let sampled = match kind {
        Kind::Lake => 600,
        Kind::River => 6000,
    };
    for coord in bricks_near_water_of(Some(kind), 0, sampled, 40) {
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
    assert!(water.len() > 4, "{} bricks of {kind:?} water", water.len());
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

/// Water of `kind` under the surface reads as water to a streaming store, at no reach and at both
/// tiers.
fn reads_as_water(kind: Kind) {
    for metres in [0.0, 2.0, 8.0] {
        let (store, water) = streamed_water(kind, metres);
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
                if is_clear_water(&truth)
                    && store.children_resident(1, next.parent())
                    && !planet().air_below(0, next)
                {
                    assert_eq!(*store.brick_at(0, next), truth, "{metres} m {next:?}");
                }
            }
        }
    }
}

#[test]
fn a_lakes_water_under_the_surface_reads_as_water_to_a_streaming_store_at_both_tiers() {
    reads_as_water(Kind::Lake);
}

#[test]
fn a_rivers_water_under_the_surface_reads_as_water_to_a_streaming_store_at_both_tiers() {
    reads_as_water(Kind::River);
}

// ---------------------------------------------------------------------------------------------
// Falls and junctions: the reach is of the lowest water over the brick, not the highest.

/// A coarse brick is within reach of the water if any brick under it is: a brick over a fall has
/// the upper pool's surface and the lower pool's, and its bed under the lower one is within reach
/// of that one, however far under the upper one it is.
#[test]
fn a_brick_over_a_fall_is_within_reach_of_the_lower_pool_when_a_brick_under_it_is() {
    let (mut checked, mut falls) = (0, 0);
    for metres in [2.0, 8.0] {
        let planet = at_reach(metres);
        for level in 2..7usize {
            for coord in bricks_near_water(level, 400, 900 + level as i32) {
                let parent_in = planet.water_surface_in_reach(level, coord);
                let child_in = coord
                    .children()
                    .into_iter()
                    .any(|c| planet.water_surface_in_reach(level - 1, c));
                checked += usize::from(child_in);
                falls += usize::from(child_in && !parent_in);
                assert!(
                    parent_in || !child_in,
                    "{metres} m level {level} {coord:?}: a brick under it is within reach, it is not"
                );
            }
        }
    }
    assert!(
        checked > 100,
        "{checked} coarse bricks with water in reach under them"
    );
    assert_eq!(falls, 0);
}

// ---------------------------------------------------------------------------------------------
// Edits beside water that is within reach.

/// The Voxel of the brick `next`, beside the brick `from` across the face `face`, on the plane
/// that the two share (`next` side), and the Voxel of `from` on the same plane.
fn across(from: BrickCoord, next: BrickCoord, face: usize) -> (VoxelCoord, VoxelCoord) {
    let axis = face / 2;
    let layer = |brick: BrickCoord, local: i32| {
        VoxelCoord(std::array::from_fn(|a| {
            brick.0[a] * 8 + if a == axis { local } else { 3 }
        }))
    };
    // `next` is on the low side for the even faces: its nearest layer is its last.
    let (theirs, ours) = if face.is_multiple_of(2) {
        (7, 0)
    } else {
        (0, 7)
    };
    (layer(next, theirs), layer(from, ours))
}

/// An Edit beside water within reach: the bed beside a lake's or a river's water is dug, and rock
/// is put in the water's brick. The neighbour reads across the face as it was made: the water
/// Voxel stays water and the dug Voxel is air, a brick with rock in it is no longer clear water
/// (for the reader of the reach query) and its neighbour is then buried by nothing.
fn edits_beside_the_bed(kind: Kind) {
    let (mut dug, mut filled) = (0, 0);
    for metres in [2.0, 8.0] {
        let (mut store, water) = streamed_water(kind, metres);
        for &coord in &water {
            for face in 0..6 {
                let mut next = coord.0;
                next[face / 2] += if face % 2 == 0 { -1 } else { 1 };
                let next = BrickCoord(next);
                // A held bed brick: made (the reach un-buries it), not water, not air.
                let Some(bed) = store.level(0).and_then(|l| l.brick(next)).cloned() else {
                    continue;
                };
                if bed.is_air() || is_clear_water(&bed) {
                    continue;
                }
                let (bed_voxel, water_voxel) = across(coord, next, face);
                if bed.get(bed_voxel.local()).is_none() {
                    continue;
                }
                // Dig the bed Voxel beside the water.
                store.set(bed_voxel, None);
                assert_eq!(store.voxel_at(0, bed_voxel), None, "{metres} m {next:?}");
                assert_eq!(
                    store.voxel_at(0, water_voxel),
                    Some(WATER),
                    "{metres} m {coord:?} across face {face}: the water beside the dug Voxel"
                );
                assert!(
                    !store.is_full_known(0, next),
                    "{metres} m {next:?} with a hole"
                );
                // The water brick reads as clear water within reach, until rock is put in it.
                assert!(store.is_clear_water(0, coord), "{metres} m {coord:?}");
                let in_reach = at_reach(metres).water_surface_in_reach(0, coord);
                assert_eq!(
                    store.is_clear_water_in_reach(0, coord),
                    in_reach,
                    "{metres} m {coord:?}"
                );
                store.set(water_voxel, Some(Material(7)));
                assert!(
                    !store.is_clear_water(0, coord),
                    "{metres} m {coord:?} with rock"
                );
                assert!(!store.is_clear_water_in_reach(0, coord));
                assert_eq!(store.voxel_at(0, water_voxel), Some(Material(7)));
                dug += 1;
                filled += 1;
                break;
            }
            if dug >= 4 * (metres as usize / 2) {
                break;
            }
        }
    }
    assert!(
        dug > 0 && filled > 0,
        "{dug} edits beside a held bed brick of {kind:?}"
    );
}

#[test]
fn an_edit_beside_a_lakes_bed_within_reach_reads_through_the_neighbour_at_both_tiers() {
    edits_beside_the_bed(Kind::Lake);
}

#[test]
fn an_edit_beside_a_rivers_bed_within_reach_reads_through_the_neighbour_at_both_tiers() {
    edits_beside_the_bed(Kind::River);
}

// ---------------------------------------------------------------------------------------------
// The sea ice: a case that ticket 3b has to settle (`docs/water.md`, open questions).

/// Under a polar sea's ice the top 60 cm of the sea is ice, and a brick across its lower edge is
/// ice over water: not clear water (`clear_water` is false), though the sea proof still says that
/// it is solid all the way down (`solid_below`) and it is within reach of the surface. Ticket 3a
/// treats it as it treats any mixed brick of water: it does not un-bury the bed beside it, so a
/// bed brick that touches only such a brick is not made. Water is opaque until 3b, which has to
/// count this brick as water within reach once the water is seen through.
#[test]
fn a_brick_across_the_edge_of_a_polar_seas_ice_is_solid_and_in_reach_and_not_clear_water() {
    let sea = planet().sea_radius();
    // A column that only Biomes with sea ice can be picked in, over the bricks of the ice's band: the
    // border's warp (#362) puts other Biomes in the set of a brick near a border of the sea, and
    // then the proof does not know a brick of water to be clear, as the generator does by its Voxels.
    let map = planet().map();
    let frozen = biomes::table().find("Frozen sea").unwrap();
    let d = (0..6)
        .flat_map(|f| (0..map.size()).flat_map(move |j| (0..map.size()).map(move |i| (f, i, j))))
        .filter(|&(f, i, j)| {
            let t = map.texel(f, i, j);
            t.biome == frozen && t.elevation < -120 && biome_holds_round(f, i, j, 1)
        })
        .map(|(f, i, j)| map.texel_direction(f, i, j))
        .find(|&d| {
            (0..400).all(|step| {
                let coord = brick_at(d, sea - 40.0 + f64::from(step) * 0.25, 0);
                let samples = Samples::new(0, coord);
                let corners: [[f64; 3]; 8] =
                    std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
                map.ground_over_sized(&corners, 1.0).is_some_and(|set| {
                    set.biomes()
                        .iter()
                        .all(|&id| biomes::table().get(id).sea_ice)
                })
            })
        })
        .expect("the test map has a polar sea that is all of one Biome");
    let planet_with_reach = at_reach(2.0);
    let (mut edge, mut clear) = (0, 0);
    for step in 0..400 {
        let radius = sea - 40.0 + f64::from(step) * 0.25;
        let coord = brick_at(d, radius, 0);
        let brick = planet().generate(0, coord);
        let only_water_and_ice = |brick: &Brick| match brick.view() {
            BrickView::Air => false,
            BrickView::Solid(m) => m == WATER || m == ICE,
            BrickView::Mixed { palette, .. } => palette.iter().all(|&m| m == WATER || m == ICE),
        };
        if !only_water_and_ice(&brick) {
            continue;
        }
        let has_ice = !is_clear_water(&brick) && brick != Brick::AIR;
        if has_ice && planet().solid_below(0, coord) {
            edge += 1;
            assert!(!planet().clear_water(0, coord), "{coord:?}");
            assert!(
                planet_with_reach.water_surface_in_reach(0, coord),
                "{coord:?}"
            );
        } else if is_clear_water(&brick) {
            clear += 1;
            assert!(planet().clear_water(0, coord), "{coord:?}");
        }
    }
    assert!(edge > 0, "no brick of ice and water on the sea");
    assert!(clear > 0, "no brick of clear water under the ice");
}
