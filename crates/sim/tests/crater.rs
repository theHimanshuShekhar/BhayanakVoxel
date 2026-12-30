//! Which craters show at which coarse level (#144), on the home Planet (100 km, ADR 0015) at its
//! Spawn. A coarse Voxel is solid while at least 4 of the 8 under it are, so a small dig is gone a
//! few levels up. This pins what that rule does today: a change to it changes the look of distant
//! land, so it is not made here. For the whole table, run it in release:
//!
//! `cargo test --release -p sim --test crater -- --ignored --nocapture`

use std::collections::BTreeSet;

use brick_store::{BrickCoord, BrickStore, VoxelCoord};
use net::EditOp;
use planet_gen::planet::{Planet, PlanetSource};
use planet_gen::world_map::{TEST_MAP_SIZE, WORLD_MAP_SIZE, WORLD_RADIUS, WorldMap};

const SEED: u64 = 0xB4A7_A9AC;

/// The coarse levels checked: Voxels of 10 cm at level 1 to 12.8 m at level 8.
const LEVELS: usize = 8;

/// For each coarse level from 1, how many of its Voxels a round crater of `radius` Voxels, centred
/// on the ground `[east, north]` Voxels from the Spawn, turns from solid to air.
fn opened(
    planet: &Planet,
    store_of: &BrickStore,
    radius: u16,
    [east, north]: [f64; 2],
) -> [u32; LEVELS] {
    let unit = |v: [f64; 3]| {
        let length = v.iter().map(|c| c * c).sum::<f64>().sqrt();
        v.map(|c| c / length)
    };
    let spawn = planet.spawn();
    let up = unit(spawn);
    let a = unit([-up[1], up[0], 0.0]);
    let b = [
        up[1] * a[2] - up[2] * a[1],
        up[2] * a[0] - up[0] * a[2],
        up[0] * a[1] - up[1] * a[0],
    ];
    let towards = std::array::from_fn(|i| spawn[i] + a[i] * east + b[i] * north);
    let ground = planet.sea_radius() + planet.ground_height(towards);
    let centre = VoxelCoord(unit(towards).map(|c| (c * ground).floor() as i32));

    let mut store = store_of.clone();
    let plan = sim::plan_bricks(&store, &EditOp::dig_sphere(centre, radius));
    let changed: Vec<BrickCoord> = plan.bricks().iter().map(|change| change.coord).collect();
    assert!(!changed.is_empty(), "there is ground to dig");
    // The bricks under the crater are held as they are, and the coarse levels made over them: what
    // a client has before the dig. Their neighbours are read from the generator, as in the game.
    for &coord in &changed {
        let brick = store.brick_at(0, coord).into_owned();
        store.insert(coord, brick);
    }
    store.refresh_lod(changed.iter().copied());
    let solid = |store: &BrickStore| -> Vec<Vec<brick_store::Brick>> {
        let mut at: BTreeSet<BrickCoord> = changed.iter().copied().collect();
        (1..=LEVELS)
            .map(|level| {
                at = at.iter().map(|c| c.parent()).collect();
                at.iter()
                    .map(|&c| store.brick_at(level, c).into_owned())
                    .collect()
            })
            .collect()
    };
    let before = solid(&store);
    sim::apply_plan(&mut store, &plan);
    let after = solid(&store);
    std::array::from_fn(|level| {
        before[level]
            .iter()
            .zip(&after[level])
            .map(|(before, after)| {
                before
                    .solid_mask()
                    .iter()
                    .zip(after.solid_mask())
                    .map(|(&was, is)| (was & !is).count_ones())
                    .sum::<u32>()
            })
            .sum()
    })
}

/// The home Planet, from a map of `texels` a face. The real one, [`WORLD_MAP_SIZE`], takes minutes
/// to make; how a crater shows depends on the ground within metres of it, which either map has.
fn home(texels: u32) -> (Planet, BrickStore) {
    let planet = Planet::new(WorldMap::with_radius(SEED, texels, WORLD_RADIUS));
    let mut store = BrickStore::new();
    store.set_source(PlanetSource::new(planet.clone()));
    store.build_lod(LEVELS);
    (planet, store)
}

/// Nine places, 3.35 m apart, so that a crater falls differently on the coarse Voxels.
fn places() -> impl Iterator<Item = [f64; 2]> {
    (0..9).map(|n| [n % 3 - 1, n / 3 - 1].map(|k| f64::from(k) * 67.0))
}

/// A crater of the largest Brush (2 m) shows at level 5 (1.6 m Voxels, drawn from 1.6 km at
/// 1440p) and not at level 7; one of 0.5 m at level 3 (0.4 m Voxels, from 400 m) and not at level
/// 6. So a crater is gone from coarse land when it is one to two pixels across, and no crater of
/// one Brush is seen from orbit.
#[test]
fn a_crater_shows_until_the_coarse_voxels_are_about_its_radius() {
    let (planet, store) = home(TEST_MAP_SIZE);
    for at in places() {
        let largest = opened(&planet, &store, sim::MAX_BRUSH_RADIUS, at);
        assert!(largest[4] > 0, "2 m at level 5, at {at:?}: {largest:?}");
        assert_eq!(largest[6], 0, "2 m at level 7, at {at:?}: {largest:?}");
        let small = opened(&planet, &store, 10, at);
        assert!(small[2] > 0, "0.5 m at level 3, at {at:?}: {small:?}");
        assert_eq!(small[5], 0, "0.5 m at level 6, at {at:?}: {small:?}");
    }
}

#[test]
#[ignore = "a measurement"]
fn the_craters_each_coarse_level_shows() {
    let (planet, store) = home(WORLD_MAP_SIZE);
    for radius in [10u16, 20, 40, 80] {
        let counts: Vec<_> = places()
            .map(|at| opened(&planet, &store, radius, at))
            .collect();
        println!("crater of radius {} m", f64::from(radius) / 20.0);
        for level in 0..LEVELS {
            let shown = counts.iter().filter(|c| c[level] > 0).count();
            let least = counts.iter().map(|c| c[level]).min().unwrap();
            let most = counts.iter().map(|c| c[level]).max().unwrap();
            println!(
                "  level {} ({:4.1} m Voxels): shows at {shown} of 9 places, {least} to {most} Voxels opened",
                level + 1,
                f64::from(2u32 << level) / 20.0,
            );
        }
    }
}
