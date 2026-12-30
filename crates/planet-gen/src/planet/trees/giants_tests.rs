//! The giants' tests (#528): where the groves are, that the giants are the same however they are
//! made, that every kind of them keeps its shape budget and is there at every level, and that
//! the layer costs nothing where no giant can stand.

use super::giants::{APART, SPACE};
use super::habit::{Reacts, Shaping, Surroundings, shaping_of};
use super::place::{Stand, crowd_of, cube_of};
use super::tests::{box_at, box_is_biome, texels_of};
use super::*;
use crate::caves::Dice;
use crate::planet::tests::planet;

/// The giants whose anchor is within `half` Voxels of the ground in the direction `up`.
fn giants_near(up: [f64; 3], half: f64) -> Vec<PlantSite> {
    let (low, high) = box_at(up, half);
    planet().giant_sites(low, high)
}

/// The giants of the world's groves, and the lone ones of the Jungle's places.
fn some_giants() -> Vec<PlantSite> {
    let mut found: Vec<PlantSite> = planet()
        .groves()
        .iter()
        .flat_map(|g| giants_near(g.up, g.radius))
        .collect();
    for up in texels_of("Jungle", 12) {
        found.extend(giants_near(up, 100.0 * M));
    }
    found
}

fn brick_at(point: [f64; 3], level: usize) -> BrickCoord {
    let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    BrickCoord(point.map(|c| (c / width).floor() as i32))
}

#[test]
fn a_world_has_a_few_groves_far_apart_and_the_same_at_any_thread_count() {
    let planet = planet();
    let alone = planet.find_groves(1);
    for threads in machine::thread_counts([4, machine::threads(), 3 * machine::threads()]) {
        assert_eq!(planet.find_groves(threads), alone, "{threads} threads");
    }
    assert_eq!(planet.groves(), alone);
    assert!((3..=6).contains(&alone.len()), "{alone:?}");
    let table = crate::biomes::table();
    for (i, g) in alone.iter().enumerate() {
        assert!((80.0 * M..=200.0 * M).contains(&g.radius), "{g:?}");
        let biome = table.get(planet.map().warped_texel(g.up).biome);
        assert!(
            ["Temperate forest", "Rocky cliff coast"].contains(&biome.name.as_str()),
            "{}",
            biome.name
        );
        for o in &alone[..i] {
            assert!(distance(minus(g.up, o.up)) * planet.sea_radius() >= APART * M);
        }
    }
}

#[test]
fn a_grove_is_of_redwoods_and_a_jungle_has_its_lone_giant_with_room_between_them() {
    let groves = planet().groves();
    let found = some_giants();
    let in_a_grove = |s: &PlantSite| planet().grove_share(s.up) > 0.0;
    for site in &found {
        let want = match site.kind {
            Kind::Redwood => true,
            Kind::JungleGiant => false,
            Kind::FallenGiant => continue,
            other => panic!("{other:?} in the giants' layer"),
        };
        assert_eq!(in_a_grove(site), want, "{site:?}");
    }
    let count = |k: Kind| found.iter().filter(|s| s.kind == k).count();
    eprintln!(
        "{} groves, {} redwoods, {} jungle giants, {} fallen",
        groves.len(),
        count(Kind::Redwood),
        count(Kind::JungleGiant),
        count(Kind::FallenGiant)
    );
    assert!(count(Kind::Redwood) > 20, "{}", count(Kind::Redwood));
    assert!(count(Kind::JungleGiant) > 0);
    for (i, a) in found.iter().enumerate() {
        for b in &found[..i] {
            let apart = distance(minus(a.up, b.up)) * planet().sea_radius();
            assert!(a.anchor == b.anchor || apart >= SPACE, "{a:?} {b:?}");
        }
    }
}

#[test]
fn there_is_no_giant_where_none_can_stand() {
    let planet = planet();
    let mut boxes = 0;
    for name in ["Meadow", "Desert dunes", "Cold steppe", "Savanna"] {
        let id = crate::biomes::table().find(name).expect(name);
        for up in texels_of(name, 12) {
            // Further off than a grove's edge and any box here.
            let near = |g: &Grove| distance(minus(g.up, up)) * planet.sea_radius() < 1000.0 * M;
            if planet.groves().iter().any(near) || !box_is_biome(up, 200.0 * M, id) {
                continue;
            }
            for level in [0, 3, 6] {
                let half = f64::from(BRICK_SIZE) * f64::from(1u32 << level) / 2.0;
                let (low, high) = box_at(up, half);
                boxes += 1;
                assert_eq!(planet.plant_reach(Layer::Giants, level, low, high), 0.0);
            }
            assert!(giants_near(up, 100.0 * M).is_empty(), "{name}");
        }
    }
    assert!(boxes >= 12, "{boxes} boxes");
}

#[test]
fn a_brick_with_giants_is_the_same_at_1_4_and_all_threads_at_every_level() {
    let found = some_giants();
    let pick = |k: Kind| found.iter().find(|s| s.kind == k);
    let sites: Vec<&PlantSite> = [Kind::Redwood, Kind::JungleGiant, Kind::FallenGiant]
        .into_iter()
        .filter_map(pick)
        .collect();
    let mut coords = Vec::new();
    for site in &sites {
        for level in 0..=MAX_LEVEL {
            let top = plus(site.anchor, site.up, site.height * 0.7);
            for point in [site.anchor, top] {
                coords.push((level, brick_at(point, level)));
            }
        }
    }
    let hashes = |threads: usize| {
        machine::par_pieces(coords.len(), threads, |i| {
            let (level, coord) = coords[i];
            match level {
                0 => planet().brick(coord).content_hash(),
                _ => planet().coarse_brick(level, coord).content_hash(),
            }
        })
    };
    let alone = hashes(1);
    for threads in machine::thread_counts([4, machine::threads(), 3 * machine::threads()]) {
        assert_eq!(hashes(threads), alone, "{threads} threads");
    }
}

#[test]
fn no_ancestor_of_a_brick_with_a_giants_voxel_is_called_air() {
    let bare = planet().clone().without_plants();
    let found = some_giants();
    let mut with_plants = 0;
    for site in found.iter().step_by(3) {
        for height in [0.05, 0.4, 0.75, 0.95] {
            let coord = brick_at(plus(site.anchor, site.up, site.height * height), 0);
            let (with, without) = (planet().brick(coord), bare.brick(coord));
            let has = (0..512usize).any(|i| {
                let local = [(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8];
                without.get(local).is_none() && with.get(local).is_some()
            });
            if !has {
                continue;
            }
            with_plants += 1;
            let mut above = coord;
            for level in 0..=12 {
                assert!(
                    !planet().air_below(level, above),
                    "level {level} {above:?} over {coord:?} is called air ({site:?})"
                );
                above = above.parent();
            }
        }
    }
    assert!(with_plants >= 10, "{with_plants} bricks with a giant");
}

/// A giant of `kind`, the `i`th of the dice.
fn grown(kind: Kind, i: u64, extra: Extra) -> Tree {
    let mut dice = Dice {
        seed: 0x9137_55aa_1234_0001 ^ i.wrapping_mul(0x9e37_79b9_7f4a_7c15),
        cube: [i as i32, 7, 0],
        drawn: 5,
    };
    Tree::new(
        [0.0, 2.0e6, 0.0],
        [0.0, 1.0, 0.0],
        kind,
        false,
        None,
        &mut dice,
        extra,
    )
}

/// What a place can do to a giant: each side crowded, a gale, a steep slope, water beside it, a
/// cliff, and all of them at once.
fn places(reacts: &Reacts) -> Vec<Shaping> {
    let calm = Surroundings {
        cover: 1.0,
        crowd: [0.0; 4],
        rise: [0.0; 4],
        water: [0.0; 2],
        wind: [0.0; 2],
        height: 0.0,
        coast: false,
        temperature: 20.0,
        moisture: 1.0,
        line: 0.0,
    };
    let mut places = vec![calm];
    for way in [[1.0, 0.0], [0.6, 0.8], [0.0, -1.0]] {
        let slope = [way[0] * 8.0, way[1] * 8.0, -way[0] * 8.0, -way[1] * 8.0];
        let gale = [way[0] * 2.0, way[1] * 2.0];
        places.push(Surroundings {
            wind: gale,
            coast: true,
            ..calm
        });
        places.push(Surroundings {
            rise: slope,
            ..calm
        });
        places.push(Surroundings { water: way, ..calm });
        places.push(Surroundings {
            wind: gale,
            coast: true,
            rise: slope,
            water: way,
            ..calm
        });
    }
    places
        .iter()
        .map(|p| shaping_of(reacts, p, [0.6, 0.8]))
        .collect()
}

#[test]
fn every_giant_has_level_bands_keeps_its_shape_budget_and_its_reach() {
    for kind in [Kind::Redwood, Kind::JungleGiant] {
        let form = kind.form().expect("a giant has a row");
        let budget = form.budget;
        let mut most = 0;
        let (mut high, mut wide) = (0.0f64, 0.0f64);
        let mut shapings: Vec<Shaping> = [0.0, 0.3, 0.7, 1.0].map(Shaping::even).to_vec();
        shapings.extend(places(&form.reacts));
        for shaping in shapings {
            let extra = Extra::Placed(shaping, Stand::Plain, None);
            for i in 0..150u64 {
                let tree = grown(kind, i, extra);
                most = most.max(tree.prims.len());
                (high, wide) = (high.max(tree.height), wide.max(tree.width));
                for level in 0..=MAX_LEVEL {
                    assert!(
                        tree.prims.iter().any(|p| p.leaf && p.shows(level as u8)),
                        "{kind:?} {i} has no leaves at level {level}"
                    );
                }
            }
        }
        eprintln!(
            "{kind:?}: {most} shapes most, {:.1} m high, {:.1} m wide",
            high / M,
            wide / M
        );
        assert!(most <= budget, "{kind:?}: {most} shapes over {budget}");
        assert!(high <= GIANT_UP_REACH, "{kind:?}: {:.1} m", high / M);
        assert!(wide <= GIANT_SIDE_REACH, "{kind:?}: {:.1} m", wide / M);
    }
}

/// It has no leaves, so its band is the wood's own: a trunk is drawn while it is an eighth of a
/// Voxel wide or more, which the thinnest piece is to the level of 6.4 m Voxels.
#[test]
fn a_fallen_giant_is_a_few_shapes_and_there_while_its_wood_is_drawn() {
    for i in 0..100u64 {
        for redwood in [false, true] {
            let extra = Extra::Fallen(15.0, [0.6, 0.8], [2.0, -2.0], redwood);
            let tree = grown(Kind::FallenGiant, i, extra);
            assert!(tree.prims.len() <= 8, "{} shapes", tree.prims.len());
            assert!(tree.width <= GIANT_SIDE_REACH, "{:.1} m", tree.width / M);
            for level in 0..=6 {
                assert!(
                    tree.prims.iter().any(|p| p.shows(level as u8)),
                    "{i} is gone at level {level}"
                );
            }
        }
    }
}

#[test]
fn a_tree_left_in_a_grove_is_shaped_as_in_a_forest() {
    let planet = planet();
    let mut cache = crate::detail::Cache::default();
    let mut seen = 0;
    for grove in planet.groves() {
        let (low, high) = box_at(grove.up, 20.0 * M);
        let (first, last) = (
            low.map(|c| cube_of(c, SITE_CELL)),
            high.map(|c| cube_of(c, SITE_CELL)),
        );
        for z in first[2]..=last[2] {
            for y in first[1]..=last[1] {
                for x in first[0]..=last[0] {
                    for site in planet.plant_sites_in(Layer::Trees, [x, y, z], &mut cache) {
                        let Some(form) = site.kind.form() else {
                            continue;
                        };
                        if planet.grove_share(site.spot.up) < 1.0 {
                            continue;
                        }
                        let row = crate::biomes::table().get(site.spot.biome);
                        let forest = crowd_of(row) * form.reacts.crowd;
                        let shaping = planet.shaping(&form.reacts, &site, &mut cache);
                        assert!(
                            shaping.crowd.iter().all(|&c| c >= forest - 1e-9),
                            "{:?} {:?} under {forest}",
                            site.kind,
                            shaping.crowd
                        );
                        seen += 1;
                    }
                }
            }
        }
    }
    assert!(seen >= 10, "{seen} trees in the groves");
}
