//! Golden hashes of generated bricks. CI runs this on Linux and Windows, debug and release,
//! and every runner checks against the values below, so all runners must agree with each other.
//!
//! If generation changes on purpose, bump `GENERATOR_VERSION`, then replace the hashes with the
//! `actual` column printed by a failing run.

use brick_store::{Brick, BrickCoord};
use planet_gen::planet::Planet;
use planet_gen::world_map::WorldMap;
use planet_gen::{GENERATOR_VERSION, generate_brick};
use std::sync::OnceLock;

const SEED: u64 = 0x5EED_B41A_2024;

#[derive(Debug, PartialEq)]
enum Kind {
    Air,
    Solid,
    Mixed,
}

use Kind::{Air, Mixed, Solid};

fn kind(brick: &Brick) -> Kind {
    match (brick.is_air(), brick.is_uniform()) {
        (true, _) => Air,
        (false, true) => Solid,
        (false, false) => Mixed,
    }
}

/// (brick coordinate, expected kind, FNV-1a hash of the brick's canonical content)
#[rustfmt::skip]
const GOLDEN: &[([i32; 3], Kind, u64)] = &[
    // Interior: the core, across zero, and deep inside.
    ([0, 0, 0], Solid, 0x479c06dceb2be325),
    ([-1, -1, -1], Solid, 0x479c06dceb2be325),
    ([100, -100, 50], Solid, 0x479c06dceb2be325),
    // Exterior.
    ([400, 0, 0], Air, 0x6ab05ef9aa8b9b25),
    ([-300, 300, -300], Air, 0x6ab05ef9aa8b9b25),
    ([i32::MIN / 8, i32::MAX / 8, 0], Air, 0x6ab05ef9aa8b9b25),
    // Surface, on the axes and on a diagonal, on both sides of zero.
    ([186, 0, 0], Mixed, 0x7ae8dbdf6821ca28),
    ([-187, 3, -2], Mixed, 0x89b5d0f3e4dc2cee),
    ([-188, 3, -2], Mixed, 0xf1e1191c27781aa5),
    ([0, 1, -187], Mixed, 0xfec71a197f20be1f),
    ([108, 108, 108], Mixed, 0x8d9615f180f082dd),
    ([-108, 108, -108], Mixed, 0xb3c2f24c2e422de9),
    ([107, -107, 109], Mixed, 0xb7b8e540d6611761),
    // Edge cases: bricks inside the surface band that are sampled but turn out uniform.
    ([187, 0, 0], Air, 0x6ab05ef9aa8b9b25),
    ([0, 187, 0], Solid, 0x479c06dceb2be325),
];

#[test]
fn golden_generator_version() {
    // Changing this means the hashes below were regenerated on purpose.
    assert_eq!(GENERATOR_VERSION, 9);
}

#[test]
fn golden_brick_hashes() {
    let mut report = String::new();
    let mut failed = false;
    for (coord, want_kind, want_hash) in GOLDEN {
        let brick = generate_brick(SEED, BrickCoord(*coord));
        let (got_kind, got_hash) = (kind(&brick), brick.content_hash());
        failed |= got_kind != *want_kind || got_hash != *want_hash;
        report +=
            &format!("{coord:?} {got_kind:?} actual {got_hash:#018x} want {want_hash:#018x}\n");
    }
    assert!(!failed, "golden mismatch:\n{report}");
}

/// Texels along a face of the world map the golden hash covers: coarse, to keep CI fast. The
/// map's algorithm is the same at every size.
const WORLD_MAP_SIZE: u32 = 128;

const WORLD_MAP_HASH: u64 = 0xc7e231d3fb351d4d;

#[test]
fn golden_world_map_hash() {
    let actual = WorldMap::generate(SEED, WORLD_MAP_SIZE).content_hash();
    assert_eq!(actual, WORLD_MAP_HASH, "actual {actual:#018x}");
}

/// Bricks of the real Planet (320 km, `WORLD_RADIUS`) on the coarse world map above, with a sample
/// of every layer of it.
#[rustfmt::skip]
const PLANET_GOLDEN: &[([i32; 3], Kind, u64)] = &[
    // The core, its edge, deep rock, and the interior's outer edge.
    ([0, 0, 0], Solid, 0x02c5150a75e71525),
    ([160000, 0, 0], Mixed, 0x9c31dfda9ca31e8a),
    ([160002, 0, 0], Solid, 0xd97e511494bfdb25),
    ([0, 300000, 0], Solid, 0xd97e511494bfdb25),
    ([797329, 0, 0], Solid, 0xd97e511494bfdb25),
    // Temperate land, from the sky down: air, the ground, the strata and the boundaries between
    // them, and deep rock.
    ([321560, 585102, -441177], Air, 0x6ab05ef9aa8b9b25),
    ([321550, 585083, -441163], Air, 0x6ab05ef9aa8b9b25),
    ([321549, 585082, -441162], Mixed, 0x5516c994ab2079f1),
    ([321548, 585079, -441160], Solid, 0xb3c594f58463b525),
    ([321543, 585071, -441154], Solid, 0x6fa64afc62031525),
    ([321535, 585056, -441142], Solid, 0xe0e4f56507851525),
    ([321515, 585020, -441115], Solid, 0x4d3463ca4f10d325),
    ([321494, 584982, -441087], Solid, 0xd97e511494bfdb25),
    // The other biomes: sand over sandstone, snow over ice over gravel over granite, basalt
    // and obsidian.
    ([132061, -316178, 723129], Air, 0x6ab05ef9aa8b9b25),
    ([132060, -316176, 723125], Mixed, 0x971ceccbb1ab8797),
    ([132059, -316174, 723120], Solid, 0x0dc0fd820e036725),
    ([132054, -316161, 723091], Solid, 0xe0e4f56507851525),
    ([-349509, 692004, -200499], Mixed, 0x701a999cc6c3ce68),
    ([-349508, 692003, -200498], Mixed, 0x4e6996b04cb0eb4c),
    ([-349507, 692000, -200497], Solid, 0xfeb0233604966725),
    ([-349503, 691992, -200495], Solid, 0x4a6835539d1e5b25),
    ([-360903, 649853, -296489], Mixed, 0x17faf0b567969e89),
    ([-360902, 649853, -296489], Mixed, 0xfefff5da3e3a5971),
    ([-360901, 649849, -296487], Solid, 0xfc11e2d7244c1525),
    ([-360896, 649841, -296483], Solid, 0x3725155588c5a725),
    // The ocean: the sea's surface with the air over it and the water under it, and the sea
    // floor of the deep sea with the water over it and the rock under it, and a shallow coast.
    ([-735361, 282937, -138548], Air, 0x6ab05ef9aa8b9b25),
    ([-735359, 282936, -138548], Mixed, 0x235797969d87c3cd),
    ([-735358, 282936, -138547], Solid, 0xb812ab782d86a725),
    ([-735353, 282934, -138546], Solid, 0xb812ab782d86a725),
    ([-731292, 281371, -137781], Solid, 0xb812ab782d86a725),
    ([-731287, 281369, -137780], Mixed, 0xcdd9b257561aa954),
    ([-731275, 281364, -137778], Solid, 0x6fa64afc62031525),
    ([-477094, 597563, -235161], Mixed, 0xc220a0e28f16ea51),
    ([-477091, 597558, -235159], Solid, 0xb812ab782d86a725),
    ([-477004, 597449, -235116], Solid, 0xe0e4f56507851525),
    ([-477002, 597447, -235115], Solid, 0xe0e4f56507851525),
    ([-476980, 597420, -235105], Solid, 0x4d3463ca4f10d325),
    // A polar sea, from the air above to the water below: the air, the surface, which is ice
    // and water in one brick, and the water; and its floor.
    ([-52744, 796464, -53858], Air, 0x6ab05ef9aa8b9b25),
    ([-52743, 796440, -53857], Mixed, 0xf79eecd942f4906d),
    ([-52743, 796439, -53857], Mixed, 0x58687a6add9e1965),
    ([-52742, 796434, -53856], Solid, 0xb812ab782d86a725),
    ([-52448, 791999, -53556], Mixed, 0x9f567863089cd652),
    ([-52448, 791998, -53556], Mixed, 0x975a0026d6048b25),
    // Caves (#46), at the first mouth of the caves of each of two boxes of the map (the
    // temperate plain and the snowy range): the sky above a mouth, the mouth, a brick of ground
    // over the cave, and the strata below, which the caves did not change.
    ([159264, 223276, -751797], Air, 0x6ab05ef9aa8b9b25),
    ([159260, 223271, -751780], Air, 0x6ab05ef9aa8b9b25),
    ([159260, 223271, -751779], Air, 0x6ab05ef9aa8b9b25),
    ([159258, 223268, -751770], Mixed, 0xbc95e799e36fffc6),
    ([159256, 223265, -751760], Solid, 0x6fa64afc62031525),
    ([159250, 223257, -751731], Solid, 0xe0e4f56507851525),
    ([-322135, 567617, -466866], Air, 0x6ab05ef9aa8b9b25),
    ([-322129, 567606, -466857], Mixed, 0x5d5f6a80163ac8b1),
    ([-322125, 567599, -466851], Solid, 0x4a6835539d1e5b25),
    ([-322113, 567578, -466834], Solid, 0x4d3463ca4f10d325),
    // Chambers, which are wide enough to be seen from further away: bricks wholly cave.
    ([160630, 221440, -751603], Air, 0x6ab05ef9aa8b9b25),
    ([156922, 223170, -751815], Air, 0x6ab05ef9aa8b9b25),
    ([-322855, 564459, -471679], Air, 0x6ab05ef9aa8b9b25),
    ([-320682, 564339, -471741], Air, 0x6ab05ef9aa8b9b25),
];

/// Boxes of Voxels from the centre, a few caves' cubes each, that [`CAVES_GOLDEN`] hashes the
/// tubes of: around the mouths and chambers of the bricks above.
const CAVES_BOXES: [([f64; 3], [f64; 3]); 2] = [
    (
        [1_270_011.0, 1_797_920.0, -6_013_817.0],
        [1_280_011.0, 1_807_920.0, -6_003_817.0],
    ),
    (
        [-2_589_768.0, 4_526_200.0, -3_755_672.0],
        [-2_579_768.0, 4_536_200.0, -3_745_672.0],
    ),
];

/// The hash of the tubes of the caves that the walk makes in each of the boxes above: the tubes
/// themselves, so that a change to the walk, or to the floats under it, shows here before it
/// shows in the bricks.
const CAVES_GOLDEN: [u64; 2] = [0x6ec152471ee27d9d, 0xa32b8cb160c3d052];

#[test]
fn golden_caves_hash() {
    let actual: Vec<u64> = CAVES_BOXES
        .iter()
        .map(|(low, high)| planet().caves_hash(*low, *high))
        .collect();
    let hex: Vec<String> = actual.iter().map(|h| format!("{h:#018x}")).collect();
    assert_eq!(actual, CAVES_GOLDEN, "actual {hex:?}");
}

/// Voxels around the ground that the region golden covers, and the ground: the temperate land
/// above, at the corner of its brick (which is within a brick of the ground).
const REGION_REACH: i32 = 80;
const REGION_GROUND: [f64; 3] = [2572392.0, 4680656.0, -3529296.0];

/// The hash of the store that `region_around` makes there.
const REGION_HASH: u64 = 0xd3b87a1aa0e28e0b;

fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::generate(SEED, WORLD_MAP_SIZE)))
}

/// The Spawn of this seed, to the bit (`f64::to_bits`): the same on every machine.
const SPAWN_BITS: [u64; 3] = [
    4706791648686331253,
    13921671401862814435,
    13929564964778091417,
];

#[test]
fn golden_spawn() {
    let spawn = planet().spawn(100);
    let actual = spawn.map(f64::to_bits);
    assert_eq!(actual, SPAWN_BITS, "actual {actual:?}, {spawn:?}");
}

#[test]
fn golden_planet_brick_hashes() {
    let mut report = String::new();
    let mut failed = false;
    for (coord, want_kind, want_hash) in PLANET_GOLDEN {
        let brick = planet().brick(BrickCoord(*coord));
        let (got_kind, got_hash) = (kind(&brick), brick.content_hash());
        failed |= got_kind != *want_kind || got_hash != *want_hash;
        report +=
            &format!("{coord:?} {got_kind:?} actual {got_hash:#018x} want {want_hash:#018x}\n");
    }
    assert!(!failed, "golden mismatch:\n{report}");
}

#[test]
fn golden_region_hash() {
    let region = planet().region_around(REGION_GROUND, REGION_REACH);
    let actual = region.content_hash();
    assert_eq!(
        actual,
        REGION_HASH,
        "actual {actual:#018x}, {} bricks",
        region.len()
    );
}

/// Coarse bricks of the real Planet on the same world map, generated directly at their level
/// (`Planet::coarse_brick`): (mip level, a brick of level 0 under it, expected kind, hash). The
/// level 0 bricks are those of the ground above, and the coarse brick is the one over each.
/// The Voxels with air beside them take the Material at the ground's surface (#79), so the
/// bricks over the ground changed with it, from level 4; those of levels 1 to 3 with ground
/// in them, the sea, the sky and the interior did not.
#[rustfmt::skip]
const COARSE_GOLDEN: &[(usize, [i32; 3], Kind, u64)] = &[
    // Temperate land, from 5 cm Voxels up to orbit: a brick is 1.6 km across at level 12, 13 km at
    // level 15, 410 km at level 20, and at level 24 a Voxel is 840 km, which is wider than the
    // Planet, so it is air.
    (2, [321549, 585082, -441162], Mixed, 0x14d09bb42af2c351),
    (4, [321549, 585082, -441162], Mixed, 0xd19e7ddabfcd5204),
    (6, [321549, 585082, -441162], Mixed, 0xb7369624df8fba46),
    (9, [321549, 585082, -441162], Mixed, 0x00188ac7a6bf3384),
    (12, [321549, 585082, -441162], Mixed, 0x90fc15a459c2d341),
    (15, [321549, 585082, -441162], Mixed, 0xf9f8e5217fd1a8a7),
    (20, [321549, 585082, -441162], Mixed, 0xa4409479219d6155),
    (24, [321549, 585082, -441162], Air, 0x6ab05ef9aa8b9b25),
    // The other biomes, the sky above the land, the ocean, a coast and a polar sea.
    (3, [-349509, 692004, -200499], Mixed, 0x2615146e26ca066c),
    (7, [-349509, 692004, -200499], Mixed, 0x334896ddb8790a43),
    (3, [-360903, 649853, -296489], Mixed, 0xd73be809b4961278),
    (7, [-360903, 649853, -296489], Mixed, 0x6b5b8a4294edafde),
    (4, [132060, -316176, 723125], Mixed, 0x85c67043e1b22826),
    (3, [321550, 585083, -441163], Mixed, 0x51fe93f24c69ce15),
    (5, [-735359, 282936, -138548], Mixed, 0xac1388ffc1af6671),
    (10, [-735359, 282936, -138548], Mixed, 0xc21d8b7a7376fbc5),
    (5, [-477094, 597563, -235161], Mixed, 0x0f69788c0d5fddb5),
    (2, [-52743, 796440, -53857], Mixed, 0x0ef5e334450154cd),
    (4, [-52743, 796440, -53857], Mixed, 0xedf88fda8a99ab15),
    (8, [-52743, 796440, -53857], Mixed, 0x15493f3eada76ef9),
    // Under the caves: a Voxel is a cave at the levels where a tube holds most of it, and not
    // from level 8, so these differ from what the ground makes at levels 1 to 4 and not at 8.
    (2, [159258, 223268, -751770], Mixed, 0xff975cac888c3388),
    (3, [159258, 223268, -751770], Mixed, 0x57b294bbf67f27ab),
    (4, [159258, 223268, -751770], Mixed, 0xab76193bf01273b5),
    (3, [-322129, 567606, -466857], Mixed, 0x7007d960a01ffa94),
    (4, [-322129, 567606, -466857], Mixed, 0x27564e90ca196683),
    (8, [159258, 223268, -751770], Mixed, 0x2ef9dd1608b176c8),
    // The core's edge. The molten core is 64 km, 1 280 000 Voxels, from the centre, which is
    // brick 92 376 along each axis of a diagonal (`under` is a brick of level 0). The level 2
    // brick over brick 92 364 is wholly inside it (molten core), the one over 92 368 is across
    // it (1 279 962 to 1 280 016 Voxels from the centre: core and deep rock in one brick, and
    // the level 3 one over it too), and the one over 92 376 is wholly outside it, by 0.4
    // Voxels, so it is deep rock and not at the edge. The level 6 and 11 bricks hold it.
    (2, [92364, 92376, 92376], Solid, 0x02c5150a75e71525),
    (2, [92368, 92376, 92376], Mixed, 0x471f08b899b435a9),
    (3, [92368, 92376, 92376], Mixed, 0x32ba41878a5672e9),
    (2, [92376, 92376, 92376], Solid, 0xd97e511494bfdb25),
    (6, [92376, 92376, 92376], Mixed, 0x99eba5730a5ffae1),
    (11, [92376, 92376, 92376], Mixed, 0xd7e1d9ad7b8617ef),
    (6, [455000, 455000, 455000], Solid, 0xd97e511494bfdb25),
    (7, [300000, 300000, 300000], Solid, 0xd97e511494bfdb25),
    (5, [200000, 200000, 200000], Solid, 0xd97e511494bfdb25),
];

#[test]
fn golden_coarse_brick_hashes() {
    let mut report = String::new();
    let mut failed = false;
    for (level, under, want_kind, want_hash) in COARSE_GOLDEN {
        let coord = BrickCoord(under.map(|c| c >> level));
        let brick = planet().coarse_brick(*level, coord);
        let (got_kind, got_hash) = (kind(&brick), brick.content_hash());
        failed |= got_kind != *want_kind || got_hash != *want_hash;
        report += &format!(
            "({level}, {under:?}) {got_kind:?} actual {got_hash:#018x} want {want_hash:#018x}\n"
        );
    }
    assert!(!failed, "golden mismatch:\n{report}");
}

/// Boxes of Voxels from the centre, (low, high), whose crystal clusters (#204) [`CRYSTALS_GOLDEN`]
/// hashes bit for bit, anchors, normals, Materials and every prism: two of ground clusters on
/// sunlit slopes of the crystal country, and two bigger boxes of its caves, which hold clusters on
/// the walls of the caves (most of them) and on the ground over them.
const CRYSTAL_BOXES: [([f64; 3], [f64; 3]); 4] = [
    (
        [-2_086_096.0, -2_991_654.0, 5_262_941.0],
        [-2_083_536.0, -2_989_094.0, 5_265_501.0],
    ),
    (
        [-4_951_852.0, -2_868_540.0, 2_898_226.0],
        [-4_949_292.0, -2_865_980.0, 2_900_786.0],
    ),
    (
        [699_503.0, -78_580.0, 6_373_361.0],
        [704_623.0, -73_460.0, 6_378_481.0],
    ),
    (
        [1_458_076.0, 31_718.0, 6_270_076.0],
        [1_463_196.0, 36_838.0, 6_275_196.0],
    ),
];

/// The hash of the clusters in each of the boxes above, and how many there are: the rules that
/// place them (sunlit slope, cave wall, room), the dice that shape them and the floats under all
/// of it, before they are in any brick.
const CRYSTALS_GOLDEN: [(usize, u64); 4] = [
    (18, 0x87227ccc0d19efcd),
    (30, 0xd4e548dfc279f791),
    (266, 0x382969122e7fd949),
    (168, 0x7d66d9b012978441),
];

#[test]
fn golden_crystal_clusters_hash() {
    let actual: Vec<(usize, u64)> = CRYSTAL_BOXES
        .iter()
        .map(|(low, high)| {
            (
                planet().crystal_sites(*low, *high).len(),
                planet().crystals_hash(*low, *high),
            )
        })
        .collect();
    let hex: Vec<String> = actual
        .iter()
        .map(|(n, h)| format!("({n}, {h:#018x})"))
        .collect();
    assert_eq!(actual, CRYSTALS_GOLDEN, "actual {hex:?}");
}

/// Bricks with crystal in them, at levels 0 to 3 (the levels that have clusters) over the longest
/// cluster of each box above: (mip level, brick, how many of its Voxels are crystal Materials,
/// hash). There are fewer crystal Voxels at each level, as a coarse Voxel is wider than a prism.
#[rustfmt::skip]
const CRYSTAL_BRICKS: &[(usize, [i32; 3], usize, u64)] = &[
    // Ground clusters.
    (0, [-260676, -373892, 657958], 219, 0x3058214abe798ab1),
    (1, [-130338, -186946, 328979], 42, 0x1422ff2fd43a0500),
    (2, [-65169, -93473, 164489], 6, 0x32ff5b1b0db314ea),
    (3, [-32585, -46737, 82244], 2, 0xed3f317fb7cb81d4),
    (0, [-618751, -358409, 362573], 227, 0xdf47167467ab3ba9),
    (1, [-309376, -179205, 181286], 66, 0xb34cef261007aed1),
    (2, [-154688, -89603, 90643], 20, 0x659e2d1d878ae9cf),
    (3, [-77344, -44802, 45321], 4, 0xe843b1f5b4fe313f),
    // Cave clusters.
    (0, [87650, -9679, 796932], 240, 0x76ae17078de89d1b),
    (1, [43825, -4840, 398466], 68, 0x5d7cad83ac611b51),
    (2, [21912, -2420, 199233], 11, 0x534a49000d7664b9),
    (3, [10956, -1210, 99616], 3, 0xa25412e67195d5eb),
    (0, [182334, 4047, 784398], 166, 0xd9786405427dae99),
    (1, [91167, 2023, 392199], 66, 0x4d5bf69c8d003301),
    (2, [45583, 1011, 196099], 15, 0xe32523d58f59c620),
    (3, [22791, 505, 98049], 2, 0x7229cdf5354fa575),
];

#[test]
fn golden_crystal_brick_hashes() {
    let crystal = |brick: &Brick| {
        (0..512usize)
            .filter(|&i| {
                brick
                    .get([(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8])
                    .is_some_and(|m| (56..64).contains(&m.0))
            })
            .count()
    };
    let mut report = String::new();
    let mut failed = false;
    for (level, coord, want_crystal, want_hash) in CRYSTAL_BRICKS {
        let coord = BrickCoord(*coord);
        let brick = match level {
            0 => planet().brick(coord),
            n => planet().coarse_brick(*n, coord),
        };
        let (got_crystal, got_hash) = (crystal(&brick), brick.content_hash());
        failed |= got_crystal != *want_crystal || got_hash != *want_hash;
        report += &format!(
            "({level}, {:?}) {got_crystal} crystal Voxels, actual {got_hash:#018x} want {want_hash:#018x}\n",
            coord.0
        );
    }
    assert!(!failed, "golden mismatch:\n{report}");
}

/// The noise toolkit (`planet_gen::noise`, #289): one digest of every primitive over a fixed set
/// of points, so the `determinism` job holds them to the same bits in debug and release, on Linux
/// and Windows. Nothing in the generator calls it yet, so no brick above depends on it.
mod noise_golden {
    use planet_gen::noise::{
        Child, Fbm, GradientCache, Knot, LatticeFbm, Ridges, Spline, Warp, gradient, gradient_d,
        lattice_gradient, lattice_gradient_d,
    };

    const NOISE_HASH: u64 = 0x5ec2e5260ed9aac0;

    /// A hash of `i`, as 64 well-mixed bits.
    fn mix(i: u64) -> u64 {
        let mut z = i.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// FNV-1a over the bits of every value pushed.
    struct Digest(u64);

    impl Digest {
        fn push(&mut self, v: f64) {
            for byte in v.to_bits().to_le_bytes() {
                self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        fn push_all(&mut self, vs: impl IntoIterator<Item = f64>) {
            vs.into_iter().for_each(|v| self.push(v));
        }
    }

    /// A point in `[-extent, extent)³`: a multiple of 2⁻²⁰ times `extent`, so it is exact.
    fn point(i: u64, extent: f64) -> [f64; 3] {
        [0, 1, 2].map(|a| ((mix(i * 3 + a) >> 43) as f64 / 1_048_576.0 * 2.0 - 1.0) * extent)
    }

    fn unit_normal(i: u64) -> [f64; 3] {
        let p = point(i + 7000, 1.0);
        let n = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        p.map(|c| c / n)
    }

    fn knot(at: f64, y: f64, slope: f64) -> Knot {
        Knot {
            at,
            child: Child::Value(y),
            slope,
        }
    }

    #[test]
    fn golden_noise_hash() {
        let mut d = Digest(0xcbf2_9ce4_8422_2325);
        // Gradient noise at float points and on the lattice, with derivatives and the cache.
        for i in 0..400u64 {
            let p = point(i, 300.0);
            d.push(gradient(0xB4A7, p));
            let (v, g) = gradient_d(0xB4A7, p);
            d.push(v);
            d.push_all(g);
        }
        let mut cache = GradientCache::default();
        for i in 0..400u64 {
            let q = [0, 1, 2].map(|a| (mix(i * 3 + a + 5) >> 44) as i32 - (1 << 19));
            for cell in [16, 64, 256] {
                d.push(lattice_gradient(0xB4A7, q, cell, &mut cache));
                let (v, g) = lattice_gradient_d(0xB4A7, q, cell, &mut cache);
                d.push(v);
                d.push_all(g);
            }
        }
        // fBm with and without rotation, and the lattice one with its bounds.
        for (k, rotated) in [false, true].into_iter().enumerate() {
            let fbm = Fbm::new(0x5EED + k as u64, 0.05, 6, 0.5, rotated);
            d.push_all([fbm.max_value(), fbm.max_gradient()]);
            for i in 0..200u64 {
                let p = point(i + 1000, 400.0);
                let (v, g) = fbm.value_gradient(p);
                d.push(fbm.value(p));
                d.push(v);
                d.push_all(g);
                let (lo, hi) = fbm.bounds(p, p.map(|c| c + 3.0));
                d.push_all([lo, hi]);
            }
        }
        let lattice = LatticeFbm::new(0x5EED, &[(256, 24.0), (64, 8.0), (16, 2.0)]);
        let mut cache = lattice.cache();
        for i in 0..200u64 {
            let q = [0, 1, 2].map(|a| (mix(i * 3 + a + 9) >> 44) as i32 - (1 << 19));
            let (v, g) = lattice.value_gradient(q, &mut cache);
            d.push(v);
            d.push_all(g);
            let (lo, hi) = lattice.bounds(q, q.map(|c| c + 8));
            d.push_all([lo, hi]);
        }
        // The world map's warp and ridges, on the sphere.
        let warp = Warp::new(0xBEEF, 0.4, [4, 6], [2.0, 3.0]);
        let ridges = Ridges::new(
            Fbm::new(0xA1, 0.3, 2, 0.2, true),
            Fbm::new(0xA2, 0.6, 2, 5.0, true),
            0.3,
            0.6,
        );
        d.push(warp.max_displacement());
        for i in 0..150u64 {
            let n = unit_normal(i);
            let p = n.map(|c| c * 5.0);
            d.push_all(warp.apply(p, n));
            d.push(ridges.value(p, n));
        }
        // Splines: authored, PCHIP and nested, with their bounds.
        let authored = Spline::new(
            0,
            vec![
                knot(0.0, 0.0, 0.5),
                knot(1.0, 1.0, 1.0),
                knot(3.0, 2.0, 0.0),
            ],
        )
        .expect("slopes inside the box");
        let pchip = Spline::pchip(
            0,
            &[
                (-1.1, -1.0),
                (-0.5, -0.6),
                (-0.2, -0.1),
                (0.0, 0.0),
                (0.1, 0.05),
                (0.3, 0.4),
                (0.6, 0.5),
                (1.0, 1.0),
            ],
        )
        .expect("increasing knots");
        let nested = Spline::new(
            0,
            vec![
                Knot {
                    at: -1.0,
                    child: Child::Spline(pchip.clone()),
                    slope: 0.25,
                },
                Knot {
                    at: 1.0,
                    child: Child::Value(0.5),
                    slope: -0.5,
                },
            ],
        )
        .expect("finite knots");
        for i in 0..300u64 {
            let x = point(i + 3000, 1.5);
            d.push_all([
                authored.eval(&[x[0] * 2.0]),
                pchip.eval(&[x[0]]),
                nested.eval(&x),
            ]);
            let (lo, hi) = nested.bounds(&x, &x.map(|c| c + 0.25));
            d.push_all([lo, hi]);
            let (lo, hi) = pchip.bounds(&[x[0]], &[x[0] + 0.5]);
            d.push_all([lo, hi]);
        }
        assert_eq!(d.0, NOISE_HASH, "actual {:#018x}", d.0);
    }
}
