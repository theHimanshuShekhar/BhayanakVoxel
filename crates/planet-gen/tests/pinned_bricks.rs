//! Bricks and Plants pinned as numbers, at places that the other goldens do not see. A change of
//! one of these hashes is a change of what is drawn, and is made on purpose.
//!
//! The pinned goldens and determinism hashes are of level 0 and the region, and did not see a
//! change of the bound on the shared warp that moved the coarse levels (#480): a tighter box
//! round a brick finds other rivers, so other bricks are proven solid or air, and a Voxel at a
//! cube edge changed its Material. The bounds that spare the Plants' candidates and cubes of
//! sites (#480) may only skip work, so the Plants on ridged ground, at a river and on a plain
//! are pinned as well.

use brick_store::{BrickCoord, BrickSource, LocalCoord};
use planet_gen::planet::{Planet, PlanetSource};
use planet_gen::world_map::{NO_RECEIVER, Texel, WorldMap};

const SEED: u64 = 0xB4A7_A9AC;
/// Bricks to each side of the site's brick, so a level's cube is 13 bricks a side.
const REACH: i32 = 6;
const LEVELS: std::ops::RangeInclusive<usize> = 7..=13;

/// The directions of the texels of the test map that `wanted` takes, in the map's order.
fn texels<'a>(
    planet: &'a Planet,
    wanted: impl Fn(&Texel) -> bool + 'a,
) -> impl Iterator<Item = [f64; 3]> + 'a {
    let map = planet.map();
    let size = map.size();
    (0..6)
        .flat_map(move |f| (0..size).flat_map(move |j| (0..size).map(move |i| (f, i, j))))
        .filter(move |&(f, i, j)| wanted(&map.texel(f, i, j)))
        .map(move |(f, i, j)| map.texel_direction(f, i, j))
}

/// The direction of the first texel of the test map that `wanted` takes.
fn first_texel(planet: &Planet, wanted: impl Fn(&Texel) -> bool) -> [f64; 3] {
    texels(planet, wanted)
        .next()
        .expect("the test map has such a texel")
}

/// The first texel that `wanted` takes where Plants stand.
fn planted_texel(planet: &Planet, wanted: impl Fn(&Texel) -> bool) -> [f64; 3] {
    texels(planet, wanted)
        .step_by(7)
        .find(|&up| plants_hash(planet, on_the_ground(planet, up), 512.0).0 >= 50)
        .expect("the test map has Plants at such a texel")
}

fn mix(hash: u64, word: u64) -> u64 {
    // FNV-1a over the word's bytes.
    word.to_le_bytes().iter().fold(hash, |h, &byte| {
        (h ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The Voxels of the brick at `coord` of `level`, and what a source says of it, as a number.
fn brick_hash(source: &PlanetSource, level: usize, coord: BrickCoord) -> u64 {
    let brick = source.brick(level, coord);
    let mut hash = 0xcbf2_9ce4_8422_2325;
    for z in 0..8 {
        for y in 0..8 {
            for x in 0..8 {
                let voxel: LocalCoord = [x, y, z];
                hash = mix(hash, brick.get(voxel).map_or(u64::MAX, |m| u64::from(m.0)));
            }
        }
    }
    let said = [
        source.solid_below(level, coord),
        source.air_below(level, coord),
        source.clear_water(level, coord),
        source.water_in_reach(level, coord),
    ];
    said.iter().fold(hash, |h, &b| mix(h, u64::from(b)))
}

/// The hash of the cube of bricks of `level`, `reach` to each side of the one that holds `at`,
/// folded in coordinate order.
fn cube_hash(source: &PlanetSource, at: [f64; 3], level: usize, reach: i32) -> u64 {
    let edge = f64::from(8u32 << level);
    let centre = at.map(|c| (c / edge).floor() as i32);
    let mut coords = Vec::new();
    for x in -reach..=reach {
        for y in -reach..=reach {
            for z in -reach..=reach {
                coords.push(BrickCoord([centre[0] + x, centre[1] + y, centre[2] + z]));
            }
        }
    }
    machine::par_map(&coords, 16, machine::threads(), |&coord| {
        brick_hash(source, level, coord)
    })
    .into_iter()
    .fold(0xcbf2_9ce4_8422_2325, mix)
}

/// The point on the ground over the direction `up`.
fn on_the_ground(planet: &Planet, up: [f64; 3]) -> [f64; 3] {
    let radius = planet.sea_radius() + planet.ground_height(up);
    up.map(|c| c * radius)
}

fn is_river(t: &Texel) -> bool {
    t.drainage >= 112 && t.receiver != NO_RECEIVER && t.elevation >= 0
}

/// The number of the Plants anchored within `half` Voxels of `at` along each axis, trees and
/// ground cover, and how many there are.
fn plants_hash(planet: &Planet, at: [f64; 3], half: f64) -> (usize, u64) {
    let (low, high) = (at.map(|c| c - half), at.map(|c| c + half));
    let mut plants = planet.plant_sites(low, high);
    plants.extend(planet.cover_sites(low, high));
    let hash = plants.iter().fold(0xcbf2_9ce4_8422_2325, |hash, p| {
        let [x, y, z] = p.anchor;
        let numbers = [x, y, z, p.bound, p.height, p.width];
        let hash = numbers.iter().fold(hash, |h, n| mix(h, n.to_bits()));
        mix(mix(hash, p.kind as u64), u64::from(p.snowy))
    });
    (plants.len(), hash)
}

#[test]
fn coarse_bricks_near_the_ground_the_sea_and_a_river_are_the_pinned_ones() {
    // As the client's streaming tests have it, whose drawn sets are of these bricks.
    let planet = Planet::without_standing_kinds(WorldMap::for_tests(SEED)).without_plants();
    let sea = first_texel(&planet, |t| (-60..-6).contains(&t.elevation));
    let river = first_texel(&planet, is_river);
    let sites = [
        ("spawn", planet.spawn()),
        ("sea", sea.map(|c| c * planet.sea_radius())),
        ("river", on_the_ground(&planet, river)),
    ];
    let source = PlanetSource::new(planet.clone());
    let got: Vec<(&str, Vec<u64>)> = sites
        .iter()
        .map(|&(name, at)| {
            let hashes = LEVELS.map(|level| cube_hash(&source, at, level, REACH));
            (name, hashes.collect())
        })
        .collect();
    let pinned: Vec<(&str, Vec<u64>)> = PINNED
        .iter()
        .map(|&(name, ref levels)| (name, levels.to_vec()))
        .collect();
    assert_eq!(got, pinned, "per site, levels 7 to 13");
}

/// Pinned from a958c805.
const PINNED: [(&str, [u64; 7]); 3] = [
    (
        "spawn",
        [
            13566161173841292876,
            758447256744835411,
            12084203002688599854,
            501644188464556431,
            12738890308322765886,
            14446014793970902447,
            868535716550020906,
        ],
    ),
    (
        "sea",
        [
            17249930558161244742,
            8966358930498462096,
            8128484533741036893,
            15353126395028874132,
            13618117140420643738,
            10354351995049732708,
            10817155521520876631,
        ],
    ),
    (
        "river",
        [
            11115940511421758750,
            1426072621707538905,
            12376596554097640024,
            8528484583867610370,
            9879253092135951614,
            8963408165102428204,
            13418133729131046942,
        ],
    ),
];

#[test]
fn plants_and_their_bricks_on_ridged_ground_a_river_and_a_plain_are_the_pinned_ones() {
    let planet = Planet::without_standing_kinds(WorldMap::for_tests(SEED));
    // Above 400 m (25 cm units) the ridged layer is whole.
    let ridged = planted_texel(&planet, |t| t.elevation >= 1_600);
    let river = planted_texel(&planet, is_river);
    let plain = first_texel(&planet, |t| {
        (40..200).contains(&t.elevation) && t.drainage < 16 && t.moisture >= 128
    });
    let source = PlanetSource::new(planet.clone());
    let got: Vec<(&str, usize, [u64; 4])> =
        [("ridged", ridged), ("river", river), ("plain", plain)]
            .iter()
            .map(|&(name, up)| {
                let at = on_the_ground(&planet, up);
                let (count, plants) = plants_hash(&planet, at, 512.0);
                let bricks = [(0, 4), (6, 3), (8, 2)]
                    .map(|(level, reach)| cube_hash(&source, at, level, reach));
                (name, count, [plants, bricks[0], bricks[1], bricks[2]])
            })
            .collect();
    assert_eq!(
        got, PINNED_PLANTS,
        "per site: the Plants, their number, and levels 0, 6 and 8"
    );
}

/// Pinned from a958c805.
const PINNED_PLANTS: [(&str, usize, [u64; 4]); 3] = [
    (
        "ridged",
        78,
        [
            10299586551244656379,
            1872894548600579535,
            13931294225965804212,
            13714019660559309293,
        ],
    ),
    (
        "river",
        120,
        [
            9782702507816150996,
            304716367104811694,
            1385662149521084545,
            12292925205951313713,
        ],
    ),
    (
        "plain",
        366,
        [
            14229742963195984086,
            6822844394825742786,
            4449358866834941153,
            13528520361573202448,
        ],
    ),
];
