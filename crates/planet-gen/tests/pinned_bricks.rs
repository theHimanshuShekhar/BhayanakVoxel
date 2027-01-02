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

/// Pinned from a958c805.
/// The Glaciers (#418, generator 37) moved them.
/// Generator 38's train (#435) moved the spawn's level 13.
/// The falls (#370, generator 41) moved levels 9 and 10 of the sea and the river.
/// Generator 42's new read of the ice (#562) moved levels 12 and 13 of the spawn, levels 10 to 13
/// of the sea and levels 9 to 13 of the river.
/// Generator 43's ground from height tiles (#562) moved levels 7 to 11 of the spawn and levels 7
/// to 12 of the sea and the river.
/// The fill making the sea (#562, generator 45) moved levels 7 and 8 of the sea and the river.
const PINNED: [(&str, [u64; 7]); 3] = [
    (
        "spawn",
        [
            16783801289801608074,
            9659620577341179725,
            12681526260173704136,
            5704793715242706147,
            9952984263703460809,
            16738657033385950464,
            9688441914391762161,
        ],
    ),
    (
        "sea",
        [
            10550310302295222076,
            16378585076523470510,
            9816719239831846270,
            15546973582638351384,
            17695847851005671101,
            5396007555348610776,
            7372428228487862977,
        ],
    ),
    (
        "river",
        [
            17655787663651986122,
            14951519935087218432,
            5099613680554094091,
            15546973582638351384,
            17695847851005671101,
            5396007555348610776,
            7372428228487862977,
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
/// denser, open crowns moved the Plants, their numbers and levels 6 and 8. The one leaf shade a
/// bush or shrub (#434, generator 31) then moved levels 6 of the river and the plain, and level 8
/// of the plain.
/// The species (#522, generator 32) moved the Plants of the ridged and river sites, their numbers
/// and levels 6 and 8.
/// Where each kind grows (#523, generator 35) moved all three sites' Plants again. The rest of
/// generator 35's train (#362, #524, #525 and the dry Biomes' river mix) then moved levels 6 and 8
/// of the ridged site, level 6 of the river, and the plain's Plants, number and levels 6 and 8.
/// Trees that answer their place (#526, generator 36) moved all three sites' Plants and levels 6
/// and 8, not the numbers.
/// The Glaciers (#418, generator 37) moved them and the numbers.
/// Generator 38's train (#435: trees, the Mangrove coast) moved levels 6 and 8 of the ridged and
/// river sites, and the plain's Plants, number and levels 6 and 8.
/// A bed at least a Voxel under its water (#621, generator 40) moved level 0 of the river.
/// The falls (#370, generator 41) moved the river site's Plants, not their number or its bricks.
/// Generator 43's ground from height tiles (#562) moved all three sites' Plants and levels 0, 6 and
/// 8, and the numbers at the ridged site and the plain.
/// `solid_below` asking the fill's ground (#562, generator 43 still) moved level 0 of the ridged site
/// and the plain: it tells more bricks solid below. No Voxel changed.
/// The tiles' own ground (#808), joined with that, moved those two again. No Voxel changed.
/// The fill making the sea (#562, generator 45) moved level 8 of the river.
/// Bushes, shrubs, the grass tint and leaf trunks far out (#790, generator 46) moved levels 6 and 8.
/// The far canopy (#793, generator 47) moved level 8.
const PINNED_PLANTS: [(&str, usize, [u64; 4]); 3] = [
    (
        "ridged",
        120,
        [
            18058071190949158305,
            6512950888913798096,
            2146435317230878590,
            2302545917708321863,
        ],
    ),
    (
        "river",
        72,
        [
            1879648250891472983,
            5690749572235836290,
            16916532718272406495,
            1349535133838355055,
        ],
    ),
    (
        "plain",
        148,
        [
            4189504924832536683,
            12529313873617805273,
            11725999975651897583,
            16758803378054017013,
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
/// have no leaning cliffs since (8 of its bricks changed, 18 Voxels).
/// The Glaciers (#418, generator 37) moved them.
/// The falls (#370, generator 41) moved the ridged site's level 10.
/// Generator 42's new read of the ice (#562) moved levels 10 to 14 of the ridged site and
/// levels 12 to 14 of the river and the sea.
/// Generator 43's ground from height tiles (#562) moved levels 10 and 11 of all five sites.
const PINNED_COARSEST: [(&str, [u64; 8]); 5] = [
    (
        "ridged",
        [
            11229134496456646441,
            16633299838626957679,
            8666812817421687373,
            11414905038497982405,
            5818039989431563457,
            16863181525762478386,
            16501557932282175355,
            18144545301287215800,
        ],
    ),
    (
        "river",
        [
            12702859573191915622,
            6273884838898893638,
            14008186130483774075,
            11414905038497982405,
            5818039989431563457,
            16863181525762478386,
            16501557932282175355,
            18144545301287215800,
        ],
    ),
    (
        "lake",
        [
            32659923228680515,
            8362779691081421034,
            10935625868714525941,
            12553086425829699158,
            3955848173814939404,
            9023567747279516109,
            7983937909156674308,
            14669584758827021240,
        ],
    ),
    (
        "sea",
        [
            12702859573191915622,
            6273884838898893638,
            14008186130483774075,
            11414905038497982405,
            5818039989431563457,
            16863181525762478386,
            16501557932282175355,
            18144545301287215800,
        ],
    ),
    (
        "corner",
        [
            3471102668097879745,
            6488299036926551027,
            16463577294171693369,
            12052890909676666782,
            15824601172538130020,
            11526072326267660511,
            3978020056961165475,
            3474288030367352248,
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
/// fourteen levels are `main`'s. The blades of grass (#434, generator 31) moved levels 0 to 4, 6
/// and 12: the hash of a brick also has what `air_below` says of it, which the blades change.
/// The species (#522, generator 32) then moved every level but 9.
/// Where each kind grows (#523, generator 35) moved levels 1 to 8. The rest of generator 35's
/// train (#362's ragged Biome borders, #524, #525, the dry Biomes' river mix) moved every level but 9.
/// Trees that answer their place (#526, generator 36) moved levels 1 to 8.
/// The Glaciers (#418, generator 37) moved them.
/// Generator 38's train (#435) moved all fourteen levels.
/// A bed at least a Voxel under its water (#621, generator 40) moved levels 0 to 2, at the river.
/// Generator 42's new read of the ice (#562) moved levels 5 to 13.
/// `air_below` asking the Formations' shapes (#562, generator 42 still) moved levels 0 to 6 and 8:
/// the hash of a brick also has what it says. No Voxel and no other answer changed.
/// Generator 43's ground from height tiles (#562) moved levels 0 to 11.
/// `air_below` of #800, joined with generator 43's ground, moved levels 0 to 6 and 8.
/// `solid_below` asking the fill's ground (#562, generator 43 still) moved level 0. No Voxel and no
/// other answer changed.
/// Level-0 bricks a little under plain ground, proven solid from the tiles' own ground (#808),
/// joined with that, moved level 0 again. No Voxel and no other answer changed.
/// The fill making the sea (#562, generator 45) moved level 0: a plain region may now hold sea, so
/// 12 more full bricks are proven solid. No Voxel changed.
/// Bushes, shrubs, the grass tint and leaf trunks far out (#790, generator 46) moved levels 2 to 7.
/// The far canopy (#793, generator 47) moved levels 7 and 8.
const PINNED_EVERYWHERE: [u64; 14] = [
    15666278363729821468,
    11109154142702702270,
    10339753876634435345,
    17051297414270614934,
    2267465306052258185,
    5038875055666272663,
    14607272096243596194,
    18409697586095410516,
    1766070858582219198,
    9515018291458818843,
    7035493770232768148,
    5792630362976758051,
    1189432108090537534,
    3263972705780348862,
];
