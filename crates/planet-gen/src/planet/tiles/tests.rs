use super::*;
use crate::distance;
use crate::fill;
use crate::heights::TileKey;
use crate::planet::Planet;
use crate::planet::plain::Region;
use crate::planet::tests::planet;
use crate::world_map::{NO_LAKE, NO_RECEIVER};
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
fn a_point_asked_again_takes_its_ridge_corners_from_the_calls_before() {
    let planet = planet();
    let (map, sea) = (&planet.map, planet.shape.sea);
    let keys = keys(planet);
    let tiles = Tiles::new(map, 0);
    let made = || {
        let pool = tiles.scratch.lock().expect("no panic in the pool");
        pool.iter().map(Scratch::corners_made).sum::<usize>()
    };
    let ask = |key| tiles.make(map, sea, key, std::iter::once([17, 41]));
    let first = ask(keys[0]);
    let once = made();
    assert!(once > 0, "no ridged ground at the Spawn");
    // A point of another level: the box kept from the first does not serve it.
    ask(keys[4]);
    let between = made();
    assert_eq!(ask(keys[0]), first);
    let again = made() - between;
    assert!(again * 4 < once, "{again} corners made again, of {once}");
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

/// By rivers, where the set of channels that a point is worked out from could depend on which
/// points were made before it: a point alone is still the point of its whole tile.
#[test]
fn a_point_alone_by_a_river_is_the_point_of_its_whole_tile() {
    let planet = planet();
    let (map, sea) = (&planet.map, planet.shape.sea);
    let mut rivers = Vec::new();
    for f in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let t = map.texel(f, i, j);
                let channel = t.drainage >= map.river_threshold() && t.receiver != NO_RECEIVER;
                if channel || t.lake != NO_LAKE {
                    rivers.push((f, i, j));
                }
            }
        }
    }
    let tiles = Tiles::new(map, 0);
    let chosen: Vec<_> = rivers.iter().step_by(rivers.len() / 48).collect();
    let differ = machine::par_map(&chosen, 1, machine::threads(), |&&(f, i, j)| {
        let mut differ = Vec::new();
        let up = map.texel_direction(f, i, j);
        let length = distance(up);
        for level in [0u8, 1, 2, 3, 4, 6, 8] {
            let size = f64::from(1u32 << level);
            let point = up.map(|c| c / length * sea);
            let place = tiles.place(sea, point, size).expect("tiles of this level");
            let at = place.at.map(|a| a.div_euclid(CELL * TILE as i64) as i32);
            let key = (level, place.face, at[0], at[1]);
            let whole = tiles.tile(map, sea, key);
            for n in (0..POINTS).step_by(7) {
                let step = [n % TILE, n / TILE];
                let lone = tiles.make(map, sea, key, std::iter::once(step));
                if lone != [whole[n]] {
                    differ.push((key, step, lone[0], whole[n]));
                }
            }
        }
        differ
    });
    let differ: Vec<_> = differ.into_iter().flatten().collect();
    assert!(
        differ.is_empty(),
        "{} differ: {:?}",
        differ.len(),
        differ.first()
    );
}

/// Directions over river and lake texels, spread over the map.
fn river_directions(planet: &Planet, wanted: usize) -> Vec<[f64; 3]> {
    let map = &planet.map;
    let mut all = Vec::new();
    for f in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let t = map.texel(f, i, j);
                let channel = t.drainage >= map.river_threshold() && t.receiver != NO_RECEIVER;
                if channel || t.lake != NO_LAKE {
                    all.push((f, i, j));
                }
            }
        }
    }
    all.iter()
        .step_by((all.len() / wanted).max(1))
        .map(|&(f, i, j)| {
            let d = map.texel_direction(f, i, j);
            d.map(|c| c / distance(d))
        })
        .collect()
}

/// The region of `level` that holds the ground at `up`.
fn ground_region(planet: &Planet, level: u8, up: [f64; 3]) -> Region {
    let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    let radius = planet.shape.sea + planet.ground_height(up);
    Region::holding(
        level,
        BrickCoord(up.map(|c| (c * radius / width).floor() as i32)),
    )
}

/// Plain bricks are made from the raw ground of the tiles, the rest from the points with rivers
/// and lakes. Where a plain region meets one that is not, every point that the plain region's
/// bricks read is the same in both: there is no seam between the two.
#[test]
fn plain_ground_meets_the_rest_without_a_step() {
    let planet = planet();
    let (map, sea) = (&planet.map, planet.shape.sea);
    let ups = river_directions(planet, 24);
    let checked = machine::par_map(&ups, 1, machine::threads(), |&up| {
        let mut checked = (0, Vec::new());
        for level in [0u8, 2] {
            let size = f64::from(1u32 << level);
            let region_width = f64::from(BRICK_SIZE) * size * f64::from(Region::BRICKS);
            // Away from the river, a region at a time, to the first plain one.
            let axis = (0..3).fold(0, |a, b| if up[b].abs() < up[a].abs() { b } else { a });
            let found = (1..200).find_map(|n| {
                let mut at = up.map(|c| c * sea);
                at[axis] += f64::from(n) * region_width;
                let length = distance(at);
                let region = ground_region(planet, level, at.map(|c| c / length));
                planet.plain(region).is_ok().then_some(region)
            });
            let Some(region) = found else { continue };
            let low = region
                .first
                .map(|c| f64::from(c) * f64::from(BRICK_SIZE) * size + (size - 1.0) / 2.0);
            let high =
                low.map(|c| c + (f64::from(region.bricks) * f64::from(BRICK_SIZE) - 1.0) * size);
            let face = fill::face(level, BrickCoord(region.first));
            let [across, along] =
                fill::cells_over(sea, level, face, low, high).map(|[a, b]| (a - 1, b + 2));
            let tile = TILE as i64;
            for y in along.0.div_euclid(tile)..=along.1.div_euclid(tile) {
                for x in across.0.div_euclid(tile)..=across.1.div_euclid(tile) {
                    let key = (level, face as u8, x as i32, y as i32);
                    let raw = planet.tiles.ground_of(
                        map,
                        TileKey {
                            face: face as u8,
                            level,
                            at: [x as i32, y as i32],
                        },
                    );
                    let whole = planet.tiles.tile(map, sea, key);
                    for n in 0..POINTS {
                        let point = [x * tile + (n % TILE) as i64, y * tile + (n / TILE) as i64];
                        let read = (across.0..=across.1).contains(&point[0])
                            && (along.0..=along.1).contains(&point[1]);
                        if !read {
                            continue;
                        }
                        checked.0 += 1;
                        if whole[n].height != raw[n] || whole[n].water != NO_WATER {
                            checked.1.push((key, n, raw[n], whole[n]));
                        }
                    }
                }
            }
        }
        checked
    });
    let points: usize = checked.iter().map(|c| c.0).sum();
    let differ: Vec<_> = checked.into_iter().flat_map(|c| c.1).collect();
    assert!(points > 10_000, "only {points} points");
    assert!(
        differ.is_empty(),
        "{} of {points} points differ: {:?}",
        differ.len(),
        differ.first()
    );
}

/// Across every edge of the cube, at coarse levels too, the two faces' tiles give the same
/// ground within two Voxels of the level: each face has a grid of its own.
#[test]
fn the_tiles_of_two_faces_meet_within_two_voxels_at_every_level() {
    let planet = planet();
    let (map, sea) = (&planet.map, planet.shape.sea);
    let half = sea * std::f64::consts::FRAC_1_SQRT_2;
    // The twelve edges: the two axes that meet there, and their signs.
    let edges: Vec<(usize, usize, f64, f64)> = [(0, 1), (1, 2), (2, 0)]
        .into_iter()
        .flat_map(|(a, b)| {
            [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)].map(|(s, t)| (a, b, s, t))
        })
        .collect();
    let mut worst = Vec::new();
    for level in [0u8, 1, 3, 6] {
        let size = f64::from(1u32 << level);
        let most = machine::par_map(&edges, 1, machine::threads(), |&(a, b, s, t)| {
            (0..100).fold(0.0f64, |most, n| {
                let along = (f64::from(n) / 50.0 - 0.99) * half * 0.9;
                // On the edge itself, a hair towards one face and then the other.
                let [one, other] = [a, b].map(|to| {
                    let mut point = [along; 3];
                    point[a] = s * half;
                    point[b] = t * half;
                    point[to] *= 1.0 + 1e-9;
                    let place = planet.tiles.place(sea, point, size).expect("a tile");
                    (
                        usize::from(place.face) / 2,
                        planet.tiles.sample(map, sea, place, None).height,
                    )
                });
                assert_eq!((one.0, other.0), (a, b), "not on the two faces");
                most.max((one.1 - other.1).abs())
            })
        });
        let most = most.into_iter().fold(0.0, f64::max);
        println!("level {level}: at most {most:.2} Voxels across a cube edge");
        worst.push((level, most / size));
    }
    assert!(
        worst.iter().all(|&(_, voxels)| voxels <= 2.0),
        "Voxels of the level across a cube edge: {worst:?}"
    );
}

/// Where a level meets the next, their ground differs by no more than a Voxel of the coarser.
#[test]
fn the_tiles_of_two_levels_meet_within_a_voxel_of_the_coarser() {
    let planet = planet();
    let (map, sea) = (&planet.map, planet.shape.sea);
    let spawn = planet.spawn();
    let mut ups = river_directions(planet, 50);
    ups.extend((0..400).map(|n| {
        let at = [
            spawn[0] + f64::from(n % 20) * 911.0,
            spawn[1] - f64::from(n / 20) * 877.0,
            spawn[2] + f64::from(n) * 13.0,
        ];
        at.map(|c| c / distance(at))
    }));
    for level in [0u8, 1, 2, 3, 5] {
        let size = f64::from(1u32 << level);
        let apart = machine::par_map(&ups, 8, machine::threads(), |&up| {
            let [fine, coarse] = [size, 2.0 * size].map(|size| {
                let point = up.map(|c| c * sea);
                let place = planet.tiles.place(sea, point, size).expect("a tile");
                planet.tiles.sample(map, sea, place, None).height
            });
            (fine - coarse).abs()
        });
        let most = apart.iter().copied().fold(0.0, f64::max);
        let over = apart.iter().filter(|&&d| d > 2.0 * size).count();
        println!(
            "level {level} to {}: at most {most:.2} Voxels apart, {over} of {} over a Voxel",
            level + 1,
            apart.len()
        );
        assert!(
            over == 0,
            "{most} Voxels between level {level} and the next"
        );
    }
}
