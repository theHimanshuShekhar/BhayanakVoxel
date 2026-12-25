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
use planet_gen::formation::{self, Formations, standing_kinds};
use planet_gen::planet::{Planet, PlanetSource};
use planet_gen::world_map::{NO_LAKE, NO_RECEIVER, Texel, WorldMap};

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

/// Pinned from a958c805; levels 9 and up moved with the Biomes' own warp (#362, generator 30).
const PINNED: [(&str, [u64; 7]); 3] = [
    (
        "spawn",
        [
            13566161173841292876,
            758447256744835411,
            7932720117546298477,
            1863090909642022915,
            4457323210512275590,
            7912392269733532614,
            1380681541281604989,
        ],
    ),
    (
        "sea",
        [
            17374397404125601913,
            15886343696124025362,
            16834433959347643179,
            5639447100040786656,
            7873621141259695776,
            4025263043239430343,
            3623221614452984167,
        ],
    ),
    (
        "river",
        [
            11115940511421758750,
            1426072621707538905,
            1188778209226749102,
            12815119854724783883,
            12042579592112270504,
            4579354377875704903,
            8376321896510212689,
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

/// Pinned with the trees of the crown round (#403, generator 27) on generator 26's ground: its
/// denser, open crowns moved the Plants, their numbers and levels 6 and 8. The Biomes' own warp
/// (#362, generator 30) moved levels 6 and 8, and put the plain site in another Biome's ground.
const PINNED_PLANTS: [(&str, usize, [u64; 4]); 3] = [
    (
        "ridged",
        79,
        [
            9632525662934085313,
            1872894548600579535,
            2006526582965969418,
            2336425507109230347,
        ],
    ),
    (
        "river",
        124,
        [
            7069060271222333274,
            304716367104811694,
            8776861007685302042,
            14312573707260501703,
        ],
    ),
    (
        "plain",
        146,
        [
            13719613175034023114,
            1156587871500662612,
            3603228184885678934,
            5079315185031331816,
        ],
    ),
];

#[test]
fn the_coarsest_bricks_are_the_pinned_ones() {
    // Levels 10 to 17, to the Guard's coarsest: their ranges and rivers come from the map's
    // blocks (#417), which may only save work.
    let planet = Planet::new(WorldMap::for_tests(SEED)).without_plants();
    let ridged = first_texel(&planet, |t| t.elevation >= 1_600);
    let river = first_texel(&planet, is_river);
    let lake = first_texel(&planet, |t| t.lake != NO_LAKE);
    let sea = first_texel(&planet, |t| (-60..-6).contains(&t.elevation));
    // A cube's corner, where three faces meet.
    let corner = [1.0f64, 1.0, 1.0].map(|c| c / 3.0f64.sqrt());
    let source = PlanetSource::new(planet.clone());
    let got: Vec<(&str, [u64; 8])> = [
        ("ridged", ridged),
        ("river", river),
        ("lake", lake),
        ("sea", sea),
        ("corner", corner),
    ]
    .iter()
    .map(|&(name, up)| {
        let at = on_the_ground(&planet, up);
        let levels = std::array::from_fn(|k| cube_hash(&source, at, 10 + k, 1));
        (name, levels)
    })
    .collect();
    assert_eq!(got, PINNED_COARSEST, "per site, levels 10 to 17");
}

/// Pinned from e4599baf, before the blocks, but for the river's level 10: bricks of level 10 and up
/// have no leaning cliffs since (8 of its bricks changed, 18 Voxels). Levels moved with the
/// Biomes' own warp (#362, generator 30).
const PINNED_COARSEST: [(&str, [u64; 8]); 5] = [
    (
        "ridged",
        [
            14519912502410327060,
            16910471902407064876,
            3523831107505746636,
            489362906866592706,
            13875009685843838261,
            15290746792184855330,
            13794276318666396036,
            17524080263732561481,
        ],
    ),
    (
        "river",
        [
            4062373276090653807,
            13810797168550138886,
            9795070083124434232,
            8155547345956303672,
            13875009685843838261,
            15290746792184855330,
            13794276318666396036,
            17524080263732561481,
        ],
    ),
    (
        "lake",
        [
            13499372295811751500,
            5626849818067923647,
            5052356115117668792,
            8004495369505427876,
            1969902199916798133,
            3064622689586564038,
            18285348458294188476,
            9719525803960425737,
        ],
    ),
    (
        "sea",
        [
            2784067082132128226,
            5793440169880273344,
            6536833079284525091,
            489362906866592706,
            13875009685843838261,
            15290746792184855330,
            13794276318666396036,
            17524080263732561481,
        ],
    ),
    (
        "corner",
        [
            17940779052197381673,
            9231155273077558439,
            8897295808334794500,
            12052890909676666782,
            272536349218594791,
            10000559492749704958,
            1834279624319954388,
            17116797358482762825,
        ],
    ),
];

/// A point that an added shape of the kind called `kind` covers: from the ground of the texels
/// that allow it, in the map's order, up the field of each shape near.
fn covered_by(planet: &Planet, kind: &str) -> [f64; 3] {
    let map = planet.map();
    let mut kinds = standing_kinds();
    kinds.retain(|k| k.name() == kind);
    let only = Formations::new(map, kinds);
    let allowed = only.allowed(kind).expect("a standing kind");
    for up in texels(planet, |_| true) {
        if !allowed.near(map, &[up], 0.0) {
            continue;
        }
        let at = on_the_ground(planet, up);
        let shapes = only.adds_near(map, at.map(|c| c - 4000.0), at.map(|c| c + 4000.0), 1.0);
        for shape in &shapes {
            let mut point = at;
            for _ in 0..64 {
                if shape.covers_sized(map.seed(), point, 1.0, &mut None) {
                    return point;
                }
                let value = shape.value(point);
                let rise: [f64; 3] = std::array::from_fn(|k| {
                    let mut beside = point;
                    beside[k] += 1.0;
                    shape.value(beside) - value
                });
                let length = (rise[0] * rise[0] + rise[1] * rise[1] + rise[2] * rise[2]).sqrt();
                if length == 0.0 {
                    break;
                }
                let step = (1.0 - value).max(4.0);
                point = std::array::from_fn(|k| point[k] + rise[k] / length * step);
            }
        }
    }
    panic!("the test map has no {kind}");
}

/// The middle of a cave's tube under the first of the texels that has one near.
fn in_a_cave(planet: &Planet) -> [f64; 3] {
    for up in texels(planet, |t| t.elevation >= 0).step_by(11) {
        let at = on_the_ground(planet, up);
        let (low, high) = (at.map(|c| c - 2000.0), at.map(|c| c + 2000.0));
        let near = planet
            .formations()
            .carvers_near(planet.map(), low, high, 1.0, 1.0);
        if let Some(tube) = near.iter().find_map(|c| c.shape.tube()) {
            return std::array::from_fn(|k| (tube.a[k] + tube.b[k]) / 2.0);
        }
    }
    panic!("the test map has no cave");
}

/// The places of [`every_level_is_the_pinned_one_at_any_thread_count_and_order`].
fn everywhere(planet: &Planet) -> Vec<[f64; 3]> {
    // Land all round, as `examples/land_sweep` has it: every eighth direction of a Fibonacci
    // lattice of 128 that is land.
    let mut sites: Vec<[f64; 3]> = (0..128)
        .filter_map(|k| {
            let z = 1.0 - (2.0 * f64::from(k) + 1.0) / 128.0;
            let r = (1.0 - z * z).sqrt();
            // The golden angle's turns, as points of the unit circle without `sin` and `cos`.
            let (mut x, mut y) = (1.0f64, 0.0f64);
            for _ in 0..k {
                let (c, s) = (-0.737_368_878_078_320_5, 0.675_490_294_261_523_8);
                (x, y) = (x * c - y * s, x * s + y * c);
            }
            let up = [r * x, r * y, z];
            (planet.map().elevation_at(up) >= 40.0).then_some(up)
        })
        .step_by(8)
        .map(|up| on_the_ground(planet, up))
        .collect();
    // The edges of the cube's faces and its corners.
    for d in [
        [1.0f64, 1.0, 0.0],
        [0.0, -1.0, 1.0],
        [-1.0, 0.3, -1.0],
        [1.0, 1.0, 1.0],
        [-1.0, 1.0, -1.0],
    ] {
        let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        sites.push(on_the_ground(planet, d.map(|c| c / length)));
    }
    let coast = first_texel(planet, |t| (-6..6).contains(&t.elevation));
    sites.push(on_the_ground(planet, coast));
    sites.push(on_the_ground(planet, first_texel(planet, is_river)));
    for kind in [
        formation::ARCHES,
        formation::LEANING_CLIFFS,
        formation::SEA_STACKS,
    ] {
        sites.push(covered_by(planet, kind));
    }
    sites.push(in_a_cave(planet));
    sites
}

#[test]
fn every_level_is_the_pinned_one_at_any_thread_count_and_order() {
    let planet = Planet::new(WorldMap::for_tests(SEED));
    let sites = everywhere(&planet);
    let mut bricks = Vec::new();
    for level in 0..=13usize {
        let edge = f64::from(8u32 << level);
        for at in &sites {
            let centre = at.map(|c| (c / edge).floor() as i32);
            for k in 0..27 {
                let offset = [k % 3 - 1, k / 3 % 3 - 1, k / 9 - 1];
                let coord = BrickCoord(std::array::from_fn(|a| centre[a] + offset[a]));
                bricks.push((level, coord));
            }
        }
    }
    let source = PlanetSource::new(planet);
    let hashes = |order: &[usize], threads: usize| {
        let got = machine::par_map(order, 4, threads, |&at| {
            let (level, coord) = bricks[at];
            brick_hash(&source, level, coord)
        });
        let mut in_place = vec![0; bricks.len()];
        for (&at, hash) in order.iter().zip(got) {
            in_place[at] = hash;
        }
        in_place
    };
    let ordered: Vec<usize> = (0..bricks.len()).collect();
    // The same bricks in an order that jumps between sites and levels: a cache that answers for
    // another brick would show.
    let mut shuffled = ordered.clone();
    shuffled.sort_by_key(|&at| (at as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let one = hashes(&ordered, 1);
    for (order, threads) in [
        (&ordered, 4),
        (&ordered, machine::threads()),
        (&shuffled, 1),
        (&shuffled, machine::threads()),
    ] {
        assert!(hashes(order, threads) == one, "on {threads} threads");
    }
    let per_level = bricks.len() / 14;
    let got: Vec<u64> = one
        .chunks(per_level)
        .map(|level| level.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| mix(h, b)))
        .collect();
    assert_eq!(got, PINNED_EVERYWHERE, "levels 0 to 13");
}

/// Pinned from 84b816cd, but for level 10: bricks of level 10 and up have no leaning cliffs since
/// (14 of its bricks changed, 46 Voxels). Levels 2 to 8 moved with the trees of the crown round
/// (#403), and level 13 by two Voxels that its denser stand tints as canopy; with Plants off all
/// fourteen levels are `main`'s. Levels 5 to 13 moved with the Biomes' own warp (#362,
/// generator 30).
const PINNED_EVERYWHERE: [u64; 14] = [
    3427890844444452394,
    15353926735526209850,
    17800102015870496614,
    12221040939953776155,
    1438589221136374807,
    2556621334208567820,
    461363207875841432,
    3232481951569528100,
    1759864407548192767,
    3677262980429917077,
    13522660643941673874,
    10085165990702871220,
    4081452506109374197,
    1046946951566936843,
];
