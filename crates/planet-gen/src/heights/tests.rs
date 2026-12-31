// The reference and the tile keys use the platform's maths: tests only, compared within a
// tolerance, and no byte of the heights comes from them.
#![allow(clippy::disallowed_methods)]

use std::sync::OnceLock;
use std::time::Instant;

use super::*;
use crate::detail::{self, Detail};
use crate::strata::{self, Strata};
use crate::world_map::scaling::{MAX_RADIUS_KM, MIN_RADIUS_KM, radius_voxels};
use crate::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WORLD_MAP_SIZE, WORLD_RADIUS, WorldMap};

fn world() -> &'static WorldMap {
    static WORLD: OnceLock<WorldMap> = OnceLock::new();
    WORLD.get_or_init(|| WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS))
}

/// The tile of `level` that holds the unit direction `d`.
fn key_at(map: &WorldMap, d: [f64; 3], level: u8) -> TileKey {
    let size: [f64; 3] = d.map(f64::abs);
    let major = if size[0] >= size[1] && size[0] >= size[2] {
        0
    } else if size[1] >= size[2] {
        1
    } else {
        2
    };
    let tile = f64::from(1_u32 << level) * TILE as f64;
    let at = [1, 2].map(|a| {
        let angle = (d[(major + a) % 3] / size[major]).atan();
        (angle * f64::from(map.radius()) / tile).floor() as i32
    });
    TileKey {
        face: (2 * major + usize::from(d[major] < 0.0)) as u8,
        level,
        at,
    }
}

/// The unit directions of the points of `key`, in `f64`.
fn directions(map: &WorldMap, key: TileKey) -> Vec<[f64; 3]> {
    let size = f64::from(1_u32 << key.level);
    let major = usize::from(key.face / 2);
    (0..POINTS)
        .map(|n| {
            let place = [n % TILE, n / TILE];
            let mut through = [0.0; 3];
            through[major] = if key.face.is_multiple_of(2) {
                1.0
            } else {
                -1.0
            };
            for a in 0..2 {
                let at = i64::from(key.at[a]) * TILE as i64 + place[a] as i64;
                through[(major + a + 1) % 3] = (at as f64 * size / f64::from(map.radius())).tan();
            }
            let length = through.iter().map(|c| c * c).sum::<f64>().sqrt();
            through.map(|c| c / length)
        })
        .collect()
}

/// Spawn, the highest ground, a coast, a Glacier and its edge, a face's edge and a cube corner.
fn places(map: &WorldMap) -> Vec<[f64; 3]> {
    let spawn = map.spawn().direction;
    let (mut high, mut coast) = ((i16::MIN, spawn), None);
    for face in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() - 1 {
                let elevation = map.texel(face, i, j).elevation;
                if elevation > high.0 {
                    high = (elevation, map.texel_direction(face, i, j));
                }
                if coast.is_none() && elevation > 0 && map.texel(face, i + 1, j).elevation < 0 {
                    coast = Some(map.texel_direction(face, i, j));
                }
            }
        }
    }
    let ice: Vec<_> = map.glaciers().texels().collect();
    let glacier = |n: usize| {
        let (face, i, j, _) = ice[n];
        map.texel_direction(face, i, j)
    };
    let edge = |v: [f64; 3]| {
        let length = v.iter().map(|c| c * c).sum::<f64>().sqrt();
        v.map(|c| c / length)
    };
    vec![
        spawn,
        high.1,
        coast.expect("a coast"),
        glacier(0),
        glacier(ice.len() / 2),
        edge([1.0, 0.9999, 0.3]),
        edge([-1.0, -0.9999, -0.9999]),
    ]
}

/// Tiles of every level that fits the test Planet, at each of the places.
fn keys(map: &WorldMap) -> Vec<TileKey> {
    let mut keys = Vec::new();
    for level in 0..13 {
        for d in places(map) {
            let key = key_at(map, d, level);
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

/// Today's ground (in Voxels, with and without the strata step) and ice at the points of `key`,
/// in `f64`: the reference the whole numbers are checked against.
fn today(map: &WorldMap, key: TileKey) -> Vec<(f64, f64, f64)> {
    let radius = f64::from(map.radius());
    let size = f64::from(1_u32 << key.level);
    let detail = Detail::new(map.seed(), map.radius());
    let strata = Strata::new(map);
    let (mut noise, mut cells) = (detail::Cache::default(), strata::Cache::default());
    directions(map, key)
        .into_iter()
        .map(|up| {
            let point = up.map(|c| c * radius);
            let fields = map.fields_at_sized(up, size, &mut Default::default());
            let ground =
                fields.elevation + detail.height(map, point, radius, fields, size, &mut noise);
            let (shift, _) = strata.step(map, up, fields.rough, ground, size, &mut cells);
            (ground + shift, ground, fields.ice)
        })
        .collect()
}

fn voxels(height: i32) -> f64 {
    f64::from(height) / f64::from(STEPS_PER_VOXEL)
}

#[test]
fn the_heights_stay_beside_the_heights_in_f64() {
    let map = world();
    let maker = HeightMaker::new(map);
    let keys = keys(map);
    let made = maker.tiles(&keys, machine::threads());
    // Per level: points, summed and worst difference in Voxels.
    let mut levels = [(0_usize, 0.0_f64, 0.0_f64); 13];
    let (mut iced, mut worst_ice, mut odd_ice) = (0_usize, 0.0_f64, 0_usize);
    for (&key, tile) in keys.iter().zip(&made) {
        for (n, (ground, _, ice)) in today(map, key).into_iter().enumerate() {
            let apart = (voxels(tile.ground[n]) - ground).abs();
            let level = &mut levels[usize::from(key.level)];
            *level = (level.0 + 1, level.1 + apart, level.2.max(apart));
            match (tile.ice[n] != NO_ICE, ice.is_finite()) {
                (true, true) => {
                    iced += 1;
                    worst_ice = worst_ice.max((voxels(tile.ice[n]) - ice).abs());
                }
                (false, false) => {}
                _ => odd_ice += 1,
            }
        }
    }
    for (level, (points, sum, worst)) in levels.into_iter().enumerate() {
        let mean = sum / points as f64;
        println!("level {level}: {points} points, mean {mean:.4}, worst {worst:.3} Voxels apart");
        assert!(mean < 0.25 && worst < 4.0, "level {level}: {mean} {worst}");
    }
    println!("ice at {iced} points, worst {worst_ice:.4} Voxels apart; {odd_ice} on one side only");
    assert!(iced > 1000, "too few points with ice to tell");
    assert!(worst_ice < 1.0, "ice {worst_ice} Voxels apart");
    assert!(odd_ice < iced / 100, "ice on one side only at {odd_ice}");
}

/// The trial had a unit error that left the step out from level 5 up, on the CPU and the GPU
/// alike, so only a comparison with the `f64` path sees it.
#[test]
fn coarse_tiles_keep_the_strata_step() {
    let map = world();
    let maker = HeightMaker::new(map);
    let coarsest = (0..14)
        .filter(|&level| maker.strata().stepped_at(level))
        .max()
        .expect("strata");
    assert!(coarsest >= 5, "no step from level {coarsest} up");
    for level in 5..=coarsest {
        let keys: Vec<TileKey> = places(map)
            .into_iter()
            .map(|d| key_at(map, d, level as u8))
            .collect();
        let (mut stepped, mut kept) = (0, 0);
        for (&key, tile) in keys
            .iter()
            .zip(maker.tiles(&keys, machine::threads()).iter())
        {
            for (n, (with, without, _)) in today(map, key).into_iter().enumerate() {
                // Where the step moves the ground by more than the two sides can differ.
                if (with - without).abs() < 2.0 {
                    continue;
                }
                stepped += 1;
                let made = voxels(tile.ground[n]);
                kept += usize::from((made - with).abs() < (made - without).abs());
            }
        }
        println!("level {level}: the step kept at {kept} of {stepped} points");
        assert!(
            level > 6 || stepped > 100,
            "level {level}: too few points to tell"
        );
        assert!(kept * 100 >= stepped * 99, "level {level}");
    }
}

#[test]
fn the_heights_are_the_same_at_1_4_and_all_threads() {
    let map = world();
    let maker = HeightMaker::new(map);
    let keys = keys(map);
    let one = maker.tiles(&keys, 1);
    for threads in [4, machine::threads()] {
        assert_eq!(maker.tiles(&keys, threads), one, "{threads} threads");
    }
    // One tile alone is the tile of a batch.
    for n in (0..keys.len()).step_by(11) {
        assert_eq!(maker.tile(keys[n]), one[n], "{:?}", keys[n]);
    }
}

/// The definition: a change here is a change of the world, and a GPU pass must match it.
#[test]
fn the_heights_keep_their_bytes() {
    let map = world();
    let tiles = HeightMaker::new(map).tiles(&keys(map), machine::threads());
    let hash = tiles
        .iter()
        .flat_map(|t| t.ground.iter().chain(&t.ice))
        .fold(0_u64, |h, &v| crate::fixed::mix(h ^ u64::from(v as u32)));
    assert_eq!(hash, 0x4414_1d61_cd97_1561, "got {hash:#018x}");
}

#[test]
fn the_smallest_planet_has_heights() {
    let radius = crate::world_map::scaling::radius_voxels(crate::world_map::scaling::MIN_RADIUS_KM);
    let map = WorldMap::with_radius(1, TEST_MAP_SIZE, radius);
    let maker = HeightMaker::new(&map);
    let keys = [0, 5, 10].map(|level| key_at(&map, map.spawn().direction, level));
    for (&key, tile) in keys
        .iter()
        .zip(maker.tiles(&keys, machine::threads()).iter())
    {
        for (n, (ground, ..)) in today(&map, key).into_iter().enumerate() {
            let apart = (voxels(tile.ground[n]) - ground).abs();
            assert!(apart < 4.0, "level {}: {apart} Voxels apart", key.level);
        }
    }
}

/// Timing on a full-size map, by hand:
/// `cargo test -p planet-gen --release --lib time_tiles -- --ignored --nocapture`.
#[test]
#[ignore = "a timing"]
fn time_tiles_of_a_full_map() {
    let started = Instant::now();
    let map = WorldMap::with_radius(1, WORLD_MAP_SIZE, WORLD_RADIUS);
    println!("map {:.1} s", started.elapsed().as_secs_f64());
    let started = Instant::now();
    let maker = HeightMaker::new(&map);
    println!("maker {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
    let places = places(&map);
    let mut keys = Vec::new();
    'rings: for ring in 0..20_i32 {
        for dj in -ring..=ring {
            for di in -ring..=ring {
                if di.abs().max(dj.abs()) != ring {
                    continue;
                }
                for &d in &places {
                    let mut key = key_at(&map, d, 0);
                    key.at = [key.at[0] + di, key.at[1] + dj];
                    keys.push(key);
                    if keys.len() == 591 {
                        break 'rings;
                    }
                }
            }
        }
    }
    for threads in [machine::threads(), 1] {
        let mut times: Vec<f64> = (0..7)
            .map(|_| {
                let started = Instant::now();
                std::hint::black_box(maker.tiles(&keys, threads));
                started.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!(
            "591 tiles on {threads} threads: median {:.1} ms, least {:.1} ms",
            times[3], times[0]
        );
    }
    let hash = maker
        .tiles(&keys, machine::threads())
        .iter()
        .flat_map(|t| t.ground.iter().chain(&t.ice))
        .fold(0_u64, |h, &v| crate::fixed::mix(h ^ u64::from(v as u32)));
    println!("hash {hash:#018x}");
}

/// A small Planet may have no ice at all: its tiles have none, on any face and level.
#[test]
fn a_planet_without_ice_has_heights() {
    let map = WorldMap::with_radius(6, 64, radius_voxels(MIN_RADIUS_KM));
    assert!(map.glaciers().is_empty(), "this Planet must have no ice");
    let maker = HeightMaker::new(&map);
    let keys: Vec<TileKey> = (0..6)
        .flat_map(|face| {
            [0, 5, 10].map(|level| TileKey {
                face,
                level,
                at: [0, 0],
            })
        })
        .collect();
    for tile in maker.tiles(&keys, machine::threads()) {
        assert!(tile.ice.iter().all(|&ice| ice == NO_ICE));
    }
}

#[test]
#[should_panic(expected = "too big")]
fn a_planet_over_the_radius_limit_is_refused() {
    // Not a world map's: only its radius is read before the refusal.
    let map = WorldMap::with_radius(1, 64, radius_voxels(MAX_RADIUS_KM + 10));
    HeightMaker::new(&map);
}

/// The same of the whole numbers that make the tiles (`glacier`'s test reads the `f64`).
#[test]
fn the_ice_of_a_tile_has_one_height_from_both_faces_of_an_edge() {
    for (seed, size) in [(3, 256), (4, 256)] {
        let (map, _) = WorldMap::with_threads(seed, size, TEST_RADIUS, machine::threads());
        let glaciers = map.glaciers();
        let top = |(face, x, y): (usize, f64, f64)| {
            let [x, y] = [x, y].map(|v| (v * 65536.0) as i32);
            ice::sample(glaciers, face, x, y, &mut Default::default())
        };
        let mut iced = 0;
        for (pair, _) in crate::world_map::glacier::edge_pairs(size, 16 * size) {
            let [a, b] = pair.map(top);
            // No ice on one side only either.
            assert_eq!(a == NO_ICE, b == NO_ICE, "seed {seed} at {pair:?}: {a} {b}");
            if a != NO_ICE {
                iced += 1;
                // The curve read backwards may round one unit the other way.
                assert!((a - b).abs() <= 1, "seed {seed} at {pair:?}: {a} {b}");
            }
        }
        assert!(iced > 500, "seed {seed}: only {iced} points with ice");
    }
}
