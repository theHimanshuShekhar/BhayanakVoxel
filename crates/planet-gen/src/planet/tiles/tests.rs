use super::*;
use crate::distance;
use crate::planet::Planet;
use crate::planet::tests::planet;
use brick_store::{BRICK_SIZE, BrickCoord};

/// Keys round the Spawn at levels 0 and 3.
fn keys(planet: &Planet) -> Vec<Key> {
    let sea = planet.shape.sea;
    let mut keys = Vec::new();
    for level in [0u8, 3] {
        let size = f64::from(1u32 << level);
        let place = planet
            .tiles
            .place(sea, planet.spawn(), size)
            .expect("tiles at the Spawn");
        let at = place.at.map(|a| a.div_euclid(CELL * TILE as i64) as i32);
        for [x, y] in [[0, 0], [1, 0], [0, 1], [-1, -1]] {
            keys.push((level, place.face, at[0] + x, at[1] + y));
        }
    }
    keys
}

#[test]
fn a_point_alone_is_the_point_of_its_whole_tile_whatever_the_threads_and_the_order() {
    let planet = planet();
    let (map, sea) = (&planet.map, planet.shape.sea);
    let keys = keys(planet);
    let whole: Vec<Tile> = keys
        .iter()
        .map(|&key| Tiles::new(map, 0).tile(map, sea, key))
        .collect();
    for threads in [1, 4, machine::threads()] {
        // The keys backwards, and one set of tiles for all of them.
        let tiles = Tiles::new(map, 1 << 30);
        let backwards: Vec<Key> = keys.iter().rev().copied().collect();
        let mut made = machine::par_map(&backwards, 1, threads, |&key| tiles.tile(map, sea, key));
        made.reverse();
        assert!(made == whole, "tiles differ on {threads} threads");
    }
    let tiles = Tiles::new(map, 0);
    for (&key, tile) in keys.iter().zip(&whole) {
        for step in [[0, 0], [63, 0], [17, 41], [63, 63]] {
            let lone = tiles.make(map, sea, key, std::iter::once(step));
            assert_eq!(lone, [tile[step[0] + TILE * step[1]]], "{key:?} {step:?}");
        }
    }
}

#[test]
fn a_full_cache_drops_tiles_and_changes_no_answer() {
    let planet = planet();
    let (map, sea) = (&planet.map, planet.shape.sea);
    let small = Tiles::new(map, 0);
    let first: Vec<Tile> = keys(planet)
        .iter()
        .map(|&key| small.tile(map, sea, key))
        .collect();
    for n in 0..200 {
        small.tile(map, sea, (0, 0, n, 0));
    }
    let held = small.tiles.len();
    assert!(held <= small.tiles.most * SHARDS, "{held} tiles held");
    for (&key, tile) in keys(planet).iter().zip(&first) {
        assert!(small.tile(map, sea, key) == *tile);
    }
}

#[test]
fn a_lone_question_has_the_answer_of_the_whole_tiles_and_keeps_only_its_points() {
    let planet = planet();
    let (map, sea) = (&planet.map, planet.shape.sea);
    let whole = Tiles::new(map, 1 << 30);
    let lone = Tiles::new(map, 0);
    let spawn = planet.spawn();
    for level in [0, 3] {
        let size = f64::from(1u32 << level);
        for n in 0..300 {
            // Across several tiles, and many a point of it twice.
            let step = f64::from(n % 150) * size * 0.7;
            let point = [
                spawn[0] + step,
                spawn[1] - step * 0.6,
                spawn[2] + step * 0.3,
            ];
            let place = whole.place(sea, point, size).expect("tiles at the Spawn");
            let a = whole.sample(map, sea, place, Some(&mut None));
            let b = lone.sample(map, sea, place, None);
            assert_eq!(
                (a.height.to_bits(), a.water.to_bits(), a.bank),
                (b.height.to_bits(), b.water.to_bits(), b.bank),
                "level {level} point {n}"
            );
            assert_eq!(
                (a.kept.to_bits(), a.steepening.to_bits()),
                (b.kept.to_bits(), b.steepening.to_bits()),
                "level {level} point {n}"
            );
        }
    }
    assert_eq!(lone.tiles.len(), 0);
    let held = lone.points.len();
    assert!(held <= lone.points.most * SHARDS, "{held} points held");
}

#[test]
fn the_ground_height_at_a_point_is_the_same_alone_and_with_a_bricks_cache() {
    let planet = planet();
    let spawn = planet.spawn();
    for n in 0..40 {
        let point = [
            spawn[0] + f64::from(n) * 7.3,
            spawn[1] - f64::from(n) * 3.1,
            spawn[2] + f64::from(n),
        ];
        let lone = planet.ground_height(point);
        let held = planet.ground_height_with(point, &mut detail::Cache::for_brick(1.0));
        assert_eq!(lone.to_bits(), held.to_bits(), "point {n}");
    }
}

#[test]
fn the_tile_points_beside_a_cube_edge_make_no_step() {
    let planet = planet();
    let sea = planet.shape.sea;
    // Just each side of the edge between the +x and +y faces, one Voxel apart.
    for n in 0..200 {
        let z = f64::from(n) * 911.0 - 90_000.0;
        let half = sea * std::f64::consts::FRAC_1_SQRT_2;
        let one = planet.ground_height([half + 0.5, half - 0.5, z]);
        let other = planet.ground_height([half - 0.5, half + 0.5, z]);
        let next = planet.ground_height([half + 1.5, half - 1.5, z]);
        let step = (one - other).abs();
        let slope = (next - one).abs();
        assert!(
            step <= slope + 2.0,
            "{step} across the edge at {n}, {slope} beside"
        );
    }
}

/// Whether the shortcuts that say a brick is all air or all solid are right round the Spawn and
/// up and down through the ground, at several levels.
#[test]
fn air_and_solid_are_only_said_of_bricks_that_the_tiles_ground_makes_so() {
    let planet = planet();
    let spawn = planet.spawn();
    let length = distance(spawn);
    let up = spawn.map(|c| c / length);
    let mut checked = 0;
    for level in [0usize, 2, 4, 7] {
        let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        for n in 0..40 {
            for k in -6..=6 {
                let side = [f64::from(n % 8) * width, f64::from(n / 8) * width, 0.0];
                let at: [f64; 3] = std::array::from_fn(|a| spawn[a] + side[a]);
                let height = planet.ground_height(at);
                let radius = planet.shape.sea + height + f64::from(k) * width;
                let coord = BrickCoord(std::array::from_fn(|a| {
                    let dir = at[a] / distance(at);
                    (dir * radius / width).floor() as i32
                }));
                let brick = if level == 0 {
                    planet.brick(coord)
                } else {
                    planet.coarse_brick(level, coord)
                };
                if planet.air_below(level, coord) {
                    assert!(brick.is_air(), "level {level} {coord:?} {up:?}");
                    checked += 1;
                }
                if planet.solid_below(level, coord) {
                    assert!(!brick.is_air(), "level {level} {coord:?}");
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 500, "only {checked} bricks were proved anything");
}

#[test]
fn a_planet_with_other_strata_has_heights_from_its_own_tiles() {
    let planet = planet();
    let plain = planet.clone().with_strata_scale(0.0);
    assert!(!Arc::ptr_eq(&planet.tiles, &plain.tiles));
    // Somewhere the beds step the ground, and only the Planet with beds has that step.
    let stepped = (0..6000).any(|n| {
        // Directions from whole numbers: spread over the Planet, never zero.
        let up = [(97, 48.5), (89, 44.5), (83, 41.5)].map(|(m, half)| f64::from(n % m) - half);
        let length = up.iter().map(|c| c * c).sum::<f64>().sqrt();
        let point = up.map(|c| c / length * planet.shape.sea);
        planet.ground_height(point) != plain.ground_height(point)
    });
    assert!(stepped, "no step in 6000 places");
}
