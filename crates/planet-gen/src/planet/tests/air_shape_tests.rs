//! That [`Planet::air_below`] leaves no hole where it asks the Formations' shapes (#562): no brick
//! that it calls air holds a Voxel of a sea stack, a spire, an arch, a fin, a leaning cliff or a
//! curtain, at any level. What a shape holds is asked of the shape itself, by sampling, and not of
//! the bound that `air_below` reads; and the bricks under claimed bricks next to the shapes are
//! made and looked into.

use super::standing_tests::{on_steep_land, slabs};
use super::*;
use crate::caves::Dice;
use crate::formation::arch::{Arches, Site, Windows};
use crate::formation::cliff::LeaningCliffs;
use crate::formation::spire::Spires;
use crate::formation::{Context, Ground, Shape};
use crate::world_map::Family;
use std::collections::BTreeSet;

/// The other seeds that the tests look for shapes on, beside the tests' own.
const SEEDS: [u64; 2] = [0x5EA5_7AC5, 0x0C0A_5701];

fn on_land(ground: &Ground<'_>, _: &'static str) -> f64 {
    f64::from(u8::from(
        ground.texel.elevation >= 0 && ground.texel.family != Family::Ocean,
    ))
}

fn in_shallows(ground: &Ground<'_>, _: &'static str) -> f64 {
    f64::from(u8::from(
        ground.texel.family == Family::Ocean && (-120..0).contains(&ground.texel.elevation),
    ))
}

fn on_land_or_shallows(ground: &Ground<'_>, _: &'static str) -> f64 {
    f64::from(u8::from(
        ground.texel.elevation >= -120 && ground.texel.family != Family::Ocean,
    ))
}

/// A Planet of `map` with every standing kind allowed widely, with `vines` of curtains on the
/// cliffs. No Plants: their reach would hide the Formations'.
fn standing(map: Arc<WorldMap>, vines: f64) -> Planet {
    Planet::from_shared_map(map)
        .without_plants()
        .with_formations(vec![
            Arc::new(Spires::land().with_rule(on_land)),
            Arc::new(Spires::sea_stacks().with_rule(in_shallows)),
            Arc::new(Arches::new().with_rule(on_land_or_shallows)),
            Arc::new(Windows::new().with_rule(on_land_or_shallows)),
            Arc::new(
                LeaningCliffs::new()
                    .with_rule(on_steep_land)
                    .with_vines(vines),
            ),
        ])
}

/// The Planets the tests look on: the tests' own map and one of each of [`SEEDS`].
fn planets() -> &'static [Planet] {
    static PLANETS: OnceLock<Vec<Planet>> = OnceLock::new();
    PLANETS.get_or_init(|| {
        std::iter::once(planet().shared_map())
            .chain(SEEDS.iter().map(|&s| Arc::new(WorldMap::for_tests(s))))
            .map(|map| standing(map, 1.0))
            .collect()
    })
}

/// A shape of a Planet: a point inside it or by it, and its up.
struct Found {
    kind: &'static str,
    shape: Arc<dyn Shape>,
    middle: [f64; 3],
    up: [f64; 3],
    /// How far from the middle to look for its Voxels.
    spread: f64,
}

/// Up to `each` shapes of each standing kind of `planet` (number `n` of the tests' Planets), from
/// all over its map, with the tallest of each.
fn shapes_of(planet: &Planet, n: usize, each: usize) -> Vec<Found> {
    let map = planet.map();
    let at = |kind: u8| Context {
        map,
        planet: 0xa1b5_0000 + n as u64,
        kind,
    };
    let cubes = |cell_of: &dyn Fn([f64; 3]) -> [i32; 3]| -> Vec<[i32; 3]> {
        let mut cubes = BTreeSet::new();
        for face in 0..6 {
            for j in 0..map.size() {
                for i in 0..map.size() {
                    let d = map.texel_direction(face, i, j);
                    let radius = planet.sea_radius() + map.elevation_at(d);
                    cubes.insert(cell_of(d.map(|c| c * radius)));
                }
            }
        }
        cubes.into_iter().collect()
    };
    // The tallest, and then an even spread of the rest.
    let pick = |mut all: Vec<(f64, Found)>| -> Vec<Found> {
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        let step = (all.len() / each).max(1);
        all.into_iter()
            .enumerate()
            .filter(|(i, _)| *i < 2 || i % step == 0)
            .take(each)
            .map(|(_, f)| f.1)
            .collect()
    };
    let middle = |anchor: [f64; 3], up: [f64; 3], height: f64| -> [f64; 3] {
        std::array::from_fn(|k| anchor[k] + up[k] * height / 2.0)
    };
    let mut found = Vec::new();
    let spires = [
        ("spire", Spires::land().with_rule(on_land)),
        ("sea stack", Spires::sea_stacks().with_rule(in_shallows)),
    ];
    for (number, (name, kind)) in spires.into_iter().enumerate() {
        let all = cubes(&|p| kind.cell_of(p))
            .into_iter()
            .flat_map(|cell| kind.spires_of(at(number as u8), cell).to_vec())
            .map(|s| {
                let f = Found {
                    kind: name,
                    middle: middle(s.anchor, s.up, s.height),
                    up: s.up,
                    spread: s.height,
                    shape: s.clone(),
                };
                (s.height, f)
            })
            .collect();
        found.extend(pick(all));
    }
    let cliffs = LeaningCliffs::new()
        .with_rule(on_steep_land)
        .with_vines(1.0);
    let all = cubes(&|p| cliffs.cell_of(p))
        .into_iter()
        .flat_map(|cell| cliffs.slabs_of(at(2), cell).to_vec())
        .map(|s| {
            let f = Found {
                kind: "leaning cliff",
                middle: middle(s.anchor, s.up, s.height),
                up: s.up,
                spread: s.height.max(s.half_length),
                shape: s.clone(),
            };
            (s.height, f)
        })
        .collect();
    found.extend(pick(all));
    let arches = Arches::new().with_rule(on_land_or_shallows);
    let (mut bands, mut fins) = (Vec::new(), Vec::new());
    for cell in cubes(&|p| arches.cell_of(p)) {
        match arches.site(map, cell) {
            Some(Site::Band(a)) => bands.push((
                a.height,
                Found {
                    kind: "arch",
                    middle: middle(a.frame.origin, a.frame.u, a.height),
                    up: a.frame.u,
                    spread: 1.2 * a.half_span,
                    shape: Arc::new(a),
                },
            )),
            Some(Site::Fin(f, _)) => fins.push((
                f.height,
                Found {
                    kind: "fin",
                    middle: middle(f.frame.origin, f.frame.u, f.height),
                    up: f.frame.u,
                    spread: f.height.max(f.half_length),
                    shape: Arc::new(f),
                },
            )),
            None => {}
        }
    }
    found.extend(pick(bands));
    found.extend(pick(fins));
    found
}

/// The level-`level` sample (the middle of its Voxel of that level) nearest to `p`.
fn sample(p: [f64; 3], level: usize) -> [f64; 3] {
    let size = f64::from(1u32 << level);
    p.map(|c| (c / size).floor() * size + (size - 1.0) / 2.0)
}

/// The brick of `level` that holds the point `p`.
fn brick_at(p: [f64; 3], level: usize) -> BrickCoord {
    let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    BrickCoord(p.map(|c| (c / width).floor() as i32))
}

/// Samples of `level` that the shape covers, out at its edges: from covered samples inside it,
/// the last covered one going up, and going each of a few ways at random.
fn edges(seed: u64, found: &Found, level: usize, salt: u64) -> Vec<[f64; 3]> {
    let size = f64::from(1u32 << level);
    let covered = |p: [f64; 3]| {
        found
            .shape
            .covers_sized(seed, sample(p, level), size, &mut None)
    };
    let mut dice = Dice {
        seed: salt,
        cube: found.middle.map(|c| c as i32),
        drawn: 0,
    };
    let random = |dice: &mut Dice| -> [f64; 3] {
        std::array::from_fn(|k| found.middle[k] + dice.between((-0.7, 0.7)) * found.spread)
    };
    let mut inside: Vec<[f64; 3]> = std::iter::once(found.middle)
        .chain((0..400).map(|_| random(&mut dice)))
        .filter(|&p| covered(p))
        .take(6)
        .collect();
    if inside.is_empty() {
        return Vec::new();
    }
    // The last covered point from `from` along `way`, to a quarter of a Voxel.
    let last = |from: [f64; 3], way: [f64; 3]| -> [f64; 3] {
        let at = |t: f64| -> [f64; 3] { std::array::from_fn(|k| from[k] + way[k] * t) };
        let (mut near, mut far) = (0.0, size);
        while covered(at(far)) && far < 4.0 * found.spread + 8.0 * size {
            (near, far) = (far, far * 1.3 + size);
        }
        while far - near > 0.25 * size {
            let half = (near + far) / 2.0;
            if covered(at(half)) {
                near = half;
            } else {
                far = half;
            }
        }
        sample(at(near), level)
    };
    let mut out = Vec::new();
    for from in inside.drain(..) {
        out.push(last(from, found.up));
        for _ in 0..5 {
            let way: [f64; 3] = std::array::from_fn(|_| dice.between((-1.0, 1.0)));
            let length = distance(way).max(1e-3);
            out.push(last(from, way.map(|c| c / length)));
        }
    }
    out
}

/// The levels that the Voxel of a sample of `level` is under, and that `air_below` must say
/// `false` at: its own and the coarser ones, past [`SHAPES_ASKED_TO`].
fn over(level: usize) -> std::ops::RangeInclusive<usize> {
    level..=SHAPES_ASKED_TO + 3
}

#[test]
fn no_brick_that_air_below_claims_holds_a_voxel_of_a_shape() {
    let mut checked = std::collections::BTreeMap::new();
    for (n, planet) in planets().iter().enumerate() {
        let seed = planet.map().seed();
        for (s, found) in shapes_of(planet, n, 14).iter().enumerate() {
            for level in 0..=SHAPES_ASKED_TO + 1 {
                for p in edges(seed, found, level, (s * 16 + level) as u64 + 1) {
                    for under in over(level) {
                        let coord = brick_at(p, under);
                        assert!(
                            !planet.air_below(under, coord),
                            "{} {s} of planet {n}: {under} {coord:?} holds a level {level} \
                             Voxel at {p:?}",
                            found.kind
                        );
                    }
                    *checked.entry(found.kind).or_insert(0usize) += 1;
                }
            }
        }
    }
    println!("Voxels checked by kind: {checked:?}");
    for kind in ["spire", "sea stack", "leaning cliff", "arch", "fin"] {
        assert!(checked.get(kind).is_some_and(|&n| n > 500), "{checked:?}");
    }
}

#[test]
fn no_brick_that_air_below_claims_holds_a_voxel_of_a_curtain() {
    let (mut cords, mut checked) = (0, 0);
    let planet = &planets()[0];
    let map = planet.map();
    for slab in slabs().iter().step_by(3).take(60) {
        let at = slab.anchor;
        let reach = slab.half_length;
        let near = planet.strands(at.map(|c| c - reach), at.map(|c| c + reach), 1.0);
        for cord in near.into_iter().step_by(3) {
            cords += 1;
            // Down the cord, the Voxels beside its line at each level that draws it.
            let mut along = 0.0;
            while along <= cord.length {
                let line: [f64; 3] = std::array::from_fn(|k| cord.top[k] + cord.down[k] * along);
                for level in 0..=crate::vines::STRAND_MAX_LEVEL {
                    let size = f64::from(1u32 << level);
                    for off in 0..27 {
                        let p = sample(
                            std::array::from_fn(|k| {
                                line[k] + (f64::from(off / 3_i32.pow(k as u32) % 3) - 1.0) * 3.0
                            }),
                            level,
                        );
                        if cord.material(p, size).is_none() {
                            continue;
                        }
                        checked += 1;
                        for under in over(level) {
                            let coord = brick_at(p, under);
                            assert!(
                                under > SHAPES_ASKED_TO || asks_true(planet, under, coord),
                                "{under} {coord:?} misses a curtain at {p:?} of {}",
                                map.seed()
                            );
                            assert!(
                                !planet.air_below(under, coord),
                                "{under} {coord:?} holds a curtain at {p:?} of {}",
                                map.seed()
                            );
                        }
                    }
                }
                along += 4.0;
            }
        }
    }
    assert!(cords > 30 && checked > 1000, "{cords} {checked}");
}

/// Whether `air_below`'s question to the shapes, about the brick at `coord` of `level`, is `true`.
fn asks_true(planet: &Planet, level: usize, coord: BrickCoord) -> bool {
    let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    let low = coord.0.map(|c| f64::from(c) * width);
    let high = low.map(|l| l + width);
    planet
        .formations
        .comes_to(&planet.map, low, high, f64::from(1u32 << level))
}

/// The same as the two tests above, but of the shapes' bound alone: the ground's bounds prove
/// most of these bricks "not air" whatever the shapes say, which hides a fault in a shape's
/// bound. There are no curtains here, whose wide margin would hide a fault in a cliff's.
#[test]
fn the_bound_that_air_below_asks_holds_every_voxel_of_a_shape() {
    for (n, planet) in planets().iter().enumerate() {
        let bare = standing(planet.shared_map(), 0.0);
        let seed = planet.map().seed();
        for (s, found) in shapes_of(planet, n, 14).iter().enumerate() {
            for level in 0..=SHAPES_ASKED_TO {
                for p in edges(seed, found, level, (s * 16 + level) as u64 + 1) {
                    for under in level..=SHAPES_ASKED_TO {
                        let coord = brick_at(p, under);
                        assert!(
                            asks_true(&bare, under, coord),
                            "{} {s} of planet {n}: {under} {coord:?} misses a level {level} \
                             Voxel at {p:?}",
                            found.kind
                        );
                    }
                }
            }
        }
    }
}

/// Whether the brick at `coord` of `level`, and every brick under it down to level 0, is all air:
/// made as the loader makes them, with all that is on the ground.
fn all_air_below(planet: &Planet, level: usize, coord: BrickCoord) -> bool {
    (0..=level).all(|under| {
        let n = 1i32 << (level - under);
        let first = coord.0.map(|c| c * n);
        let n = n as usize;
        let pieces = machine::par_pieces(n * n * n, machine::threads(), |i| {
            let at = [i % n, i / n % n, i / (n * n)];
            let child = BrickCoord(std::array::from_fn(|k| first[k] + at[k] as i32));
            if under == 0 {
                planet.brick(child).is_air()
            } else {
                planet.coarse_brick(under, child).is_air()
            }
        });
        pieces.into_iter().all(|air| air)
    })
}

/// The claimed bricks of `level` next to the edges of the shapes: how many were made and looked
/// into, at most `most` a Planet.
fn look_under_claims(
    level: usize,
    shapes: usize,
    most: usize,
) -> std::collections::BTreeMap<&'static str, usize> {
    let mut looked = std::collections::BTreeMap::new();
    for (n, planet) in planets().iter().enumerate() {
        let seed = planet.map().seed();
        let found = shapes_of(planet, n, shapes);
        let each = (most / found.len()).max(1);
        for (s, found) in found.iter().enumerate() {
            let mut claims = BTreeSet::new();
            let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
            let mut dice = Dice {
                seed: (s * 32 + level) as u64 + 7,
                cube: found.middle.map(|c| c as i32),
                drawn: 0,
            };
            'shape: for p in edges(seed, found, level, s as u64 + 1) {
                // Out from the edge until a brick is claimed, some ways: the claimed brick next
                // to the shape is where a bound that is too small shows.
                for way in 0..4 {
                    let way: [f64; 3] = if way == 0 {
                        found.up
                    } else {
                        let w: [f64; 3] = std::array::from_fn(|_| dice.between((-1.0, 1.0)));
                        let length = distance(w).max(1e-3);
                        w.map(|c| c / length)
                    };
                    // Up to 50 m out, past the margin that the curtains keep.
                    let steps = (f64::from(crate::world_map::voxels(50.0)) * 2.0 / width) as i32;
                    for step in 0..steps.max(24) {
                        let q: [f64; 3] =
                            std::array::from_fn(|k| p[k] + way[k] * f64::from(step) * width / 2.0);
                        let coord = brick_at(q, level);
                        if planet.air_below(level, coord) {
                            if claims.insert(coord.0) {
                                assert!(
                                    all_air_below(planet, level, coord),
                                    "{} {s} of planet {n}: {level} {coord:?} is claimed air",
                                    found.kind
                                );
                                *looked.entry(found.kind).or_insert(0usize) += 1;
                            }
                            break;
                        }
                    }
                    if claims.len() >= each {
                        break 'shape;
                    }
                }
            }
        }
    }
    looked
}

#[test]
fn the_bricks_under_claimed_bricks_beside_the_shapes_are_all_air() {
    for (level, most) in [(0, 600), (1, 300), (2, 150), (3, 60)] {
        let looked = look_under_claims(level, 6, most);
        println!("level {level}: claimed bricks looked into {looked:?}");
        for kind in ["spire", "sea stack", "leaning cliff", "arch", "fin"] {
            assert!(
                looked.get(kind).is_some_and(|&n| n > 0),
                "{level} {looked:?}"
            );
        }
    }
}

/// The same with more shapes and at the levels whose bricks hold thousands and more of level 0:
/// minutes, so it is run by hand (`cargo test --release -p planet-gen -- --ignored beside`).
#[test]
#[ignore = "minutes: run by hand"]
fn the_bricks_under_many_claimed_bricks_beside_the_shapes_are_all_air() {
    for (level, shapes, most) in [
        (0, 40, 6000),
        (2, 20, 1500),
        (3, 12, 600),
        (4, 8, 120),
        (5, 6, 30),
    ] {
        let looked = look_under_claims(level, shapes, most);
        println!("level {level}: claimed bricks looked into {looked:?}");
    }
}

#[test]
fn every_brick_that_the_whole_reach_proved_air_is_still_proven() {
    // What `air_below` said before it asked the shapes (#562): it took the whole reach of the
    // kinds that the map allows near the box, which is what the helper below still does when it
    // is given that reach.
    let (mut old, mut new, mut asked) = (0, 0, 0);
    let mut coords = Vec::new();
    for (n, planet) in planets().iter().enumerate() {
        for (s, found) in shapes_of(planet, n, 6).iter().enumerate() {
            for level in 0..=SHAPES_ASKED_TO + 1 {
                let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
                let spread = found.spread.max(1500.0) * 3.0;
                for coord in super::standing_tests::bricks_near(
                    found.middle,
                    spread.max(2.0 * width),
                    level,
                    40,
                    0x01d + s as u64,
                ) {
                    coords.push((n, level, coord));
                }
            }
        }
    }
    for &(n, level, coord) in &coords {
        let planet = &planets()[n];
        let before = air_below_with_the_reach(planet, level, coord, |p, _, low, high| {
            p.formation_reach(low, high)
        });
        let after = planet.air_below(level, coord);
        asked += 1;
        old += usize::from(before);
        new += usize::from(after);
        assert!(!before || after, "planet {n}, {level} {coord:?} lost");
    }
    println!("{asked} bricks: {old} were proven air, {new} are");
    assert!(old > 500 && new > old + 100, "{old} {new} of {asked}");

    // And the answers do not depend on the threads that ask.
    let ask = |threads: usize| -> Vec<bool> {
        machine::par_pieces(coords.len(), threads, |k| {
            let (n, level, coord) = coords[k];
            planets()[n].air_below(level, coord)
        })
    };
    let one = ask(1);
    assert_eq!(one, ask(4));
    assert_eq!(one, ask(machine::threads().max(16)));
}
