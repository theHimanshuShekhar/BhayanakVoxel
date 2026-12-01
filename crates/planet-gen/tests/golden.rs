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

const WORLD_MAP_HASH: u64 = 0x83a24786213d5a01;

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
    ([346916, 571416, -440665], Air, 0x6ab05ef9aa8b9b25),
    ([346905, 571398, -440651], Air, 0x6ab05ef9aa8b9b25),
    ([346904, 571397, -440650], Mixed, 0xe561e81057a78279),
    ([346902, 571394, -440648], Solid, 0xb3c594f58463b525),
    ([346898, 571386, -440642], Solid, 0x6fa64afc62031525),
    ([346889, 571371, -440630], Solid, 0xe0e4f56507851525),
    ([346867, 571336, -440603], Solid, 0x4d3463ca4f10d325),
    ([346845, 571299, -440575], Solid, 0xd97e511494bfdb25),
    // The other biomes: sand over sandstone, snow over ice over gravel over granite, basalt
    // and obsidian.
    ([130810, -318184, 722671], Air, 0x6ab05ef9aa8b9b25),
    ([130810, -318182, 722667], Mixed, 0x816051c05c8e2277),
    ([130809, -318180, 722662], Solid, 0x0dc0fd820e036725),
    ([130803, -318167, 722633], Solid, 0xe0e4f56507851525),
    ([-349515, 692017, -200502], Mixed, 0x22459b97592f9a35),
    ([-349515, 692016, -200501], Mixed, 0x14ba596ecd2b09c0),
    ([-349513, 692013, -200500], Solid, 0xfeb0233604966725),
    ([-349509, 692005, -200498], Solid, 0x4a6835539d1e5b25),
    ([-360875, 649803, -296466], Mixed, 0xa325b90189d707a1),
    ([-360874, 649803, -296465], Mixed, 0x9cde45126083f798),
    ([-360873, 649799, -296464], Solid, 0xfc11e2d7244c1525),
    ([-360868, 649791, -296460], Solid, 0x3725155588c5a725),
    // The ocean: water, the sea's surface and the sea floor, and a coast.
    ([-746207, 259681, -125477], Air, 0x6ab05ef9aa8b9b25),
    ([-746205, 259680, -125476], Mixed, 0x0ff756b8d06e3595),
    ([-746204, 259680, -125476], Solid, 0xb812ab782d86a725),
    ([-746199, 259678, -125475], Solid, 0xb812ab782d86a725),
    ([-739144, 257223, -124289], Solid, 0xb812ab782d86a725),
    ([-739139, 257221, -124288], Mixed, 0x282bea003e297515),
    ([-739126, 257217, -124286], Solid, 0x6fa64afc62031525),
    ([-488575, 589499, -231917], Mixed, 0x15d50fcedea4ba39),
    ([-488572, 589494, -231915], Solid, 0xb812ab782d86a725),
    ([-488482, 589387, -231873], Solid, 0xd97e511494bfdb25),
    ([-488481, 589385, -231872], Solid, 0xd97e511494bfdb25),
    ([-488459, 589358, -231861], Solid, 0xd97e511494bfdb25),
    // A polar sea, from the water below to the air above: the water, the ice over it, and the
    // air over that.
    ([-56634, 796005, -56634], Air, 0x6ab05ef9aa8b9b25),
    ([-56632, 795981, -56632], Mixed, 0xc39e4c6a2a3b3021),
    ([-56632, 795980, -56632], Solid, 0xfeb0233604966725),
    ([-56632, 795975, -56632], Solid, 0xb812ab782d86a725),
    ([-56484, 793906, -56484], Mixed, 0xa7f973253d84bea4),
    ([-56484, 793905, -56484], Mixed, 0x7b70a4d25afd2257),
    // Caves (#46), at a few of the mouths on this map and under it: the sky above a mouth, bricks
    // that are mostly cave, bricks of the ground beside it, and the strata below, which the caves
    // did not change.
    ([500584, -591669, -198480], Air, 0x6ab05ef9aa8b9b25),
    ([500569, -591652, -198474], Air, 0x6ab05ef9aa8b9b25),
    ([500568, -591651, -198474], Air, 0x6ab05ef9aa8b9b25),
    ([500563, -591655, -198475], Mixed, 0xb44574c6d05901ed),
    ([500556, -591636, -198469], Solid, 0x6fa64afc62031525),
    ([500545, -591624, -198465], Solid, 0xe0e4f56507851525),
    ([499641, -602552, -174930], Air, 0x6ab05ef9aa8b9b25),
    ([499626, -602534, -174925], Air, 0x6ab05ef9aa8b9b25),
    ([499626, -602535, -174922], Mixed, 0xcd794154ffd9174c),
    ([499613, -602518, -174921], Solid, 0x4a6835539d1e5b25),
    // Chambers, which are wide enough to be seen from further away: bricks wholly cave.
    ([500073, -591933, -198647], Air, 0x6ab05ef9aa8b9b25),
    ([500881, -592080, -196520], Air, 0x6ab05ef9aa8b9b25),
    ([500781, -600059, -176864], Air, 0x6ab05ef9aa8b9b25),
    ([500684, -600116, -176881], Air, 0x6ab05ef9aa8b9b25),
];

/// Boxes of Voxels from the centre, a few caves' cubes each, that [`CAVES_GOLDEN`] hashes the
/// tubes of: around the mouths and chambers of the bricks above.
const CAVES_BOXES: [([f64; 3], [f64; 3]); 2] = [
    (
        [3_999_544.0, -4_738_208.0, -1_592_792.0],
        [4_009_544.0, -4_728_208.0, -1_582_792.0],
    ),
    (
        [3_992_008.0, -4_825_272.0, -1_404_400.0],
        [4_002_008.0, -4_815_272.0, -1_394_400.0],
    ),
];

/// The hash of the tubes of the caves that the walk makes in each of the boxes above: the tubes
/// themselves, so that a change to the walk, or to the floats under it, shows here before it
/// shows in the bricks.
const CAVES_GOLDEN: [u64; 2] = [0x8422153219ea30d8, 0x85fbb29558bdebe3];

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
const REGION_GROUND: [f64; 3] = [2775232.0, 4571176.0, -3525200.0];

/// The hash of the store that `region_around` makes there.
const REGION_HASH: u64 = 0x4a64ca1709b7fc1f;

fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::generate(SEED, WORLD_MAP_SIZE)))
}

/// The Spawn of this seed, to the bit (`f64::to_bits`): the same on every machine.
const SPAWN_BITS: [u64; 3] = [
    4705437064703442915,
    13930435334437605265,
    13922271333811240394,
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
    (2, [346904, 571397, -440650], Mixed, 0x065ed856888e7d80),
    (4, [346904, 571397, -440650], Mixed, 0xb7d924e6372ff2a9),
    (6, [346904, 571397, -440650], Mixed, 0x3107c1d847c8e81a),
    (9, [346904, 571397, -440650], Mixed, 0xf6df91a5fb2da1c9),
    (12, [346904, 571397, -440650], Mixed, 0x7d418410024464b9),
    (15, [346904, 571397, -440650], Mixed, 0xf3fc42973f7fa405),
    (20, [346904, 571397, -440650], Mixed, 0x1f8002417852fe0f),
    (24, [346904, 571397, -440650], Air, 0x6ab05ef9aa8b9b25),
    // The other biomes, the sky above the land, the ocean, a coast and a polar sea.
    (3, [-349515, 692017, -200502], Mixed, 0x127877c2767746c4),
    (7, [-349515, 692017, -200502], Mixed, 0x3f8c9da046487001),
    (3, [-360875, 649803, -296466], Mixed, 0x12b6162d8d819019),
    (7, [-360875, 649803, -296466], Mixed, 0x562e9cbdb9553cf5),
    (4, [130810, -318182, 722667], Mixed, 0xf5936d55b3f51ada),
    (3, [346905, 571398, -440651], Mixed, 0x6a7f12950468203e),
    (5, [-746205, 259680, -125476], Mixed, 0xcead9da5da0fd411),
    (10, [-746205, 259680, -125476], Mixed, 0xf627b08c71b328c5),
    (5, [-488575, 589499, -231917], Mixed, 0xfa33f6031bd3fbb1),
    (2, [-56632, 795981, -56632], Mixed, 0x421ff49a862a1cd5),
    (4, [-56632, 795981, -56632], Mixed, 0x5c22c1ea708fdedd),
    (8, [-56632, 795981, -56632], Mixed, 0xb80b73700d10194d),
    // Under the caves: a Voxel is a cave at the levels where a tube holds most of it, and not
    // from level 8, so these differ from what the ground makes at levels 1 to 4 and not at 8.
    (2, [500569, -591652, -198474], Mixed, 0x7be11113c5bf9631),
    (3, [500569, -591652, -198474], Mixed, 0x345d2f791ecc8b71),
    (4, [500569, -591652, -198474], Mixed, 0x36b8d92c316dfa97),
    (3, [499626, -602535, -174922], Mixed, 0xe7300b8bb921d416),
    (4, [499626, -602535, -174922], Mixed, 0xed2b6ea246863420),
    (8, [500569, -591652, -198474], Mixed, 0x03297c3871a1bed6),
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
/// sunlit slopes of the crystal country, two of cave clusters on the walls of its caves.
const CRYSTAL_BOXES: [([f64; 3], [f64; 3]); 4] = [
    (
        [-6_037_757.0, -1_580_280.0, 1_494_207.0],
        [-6_035_197.0, -1_577_720.0, 1_496_767.0],
    ),
    (
        [-3_248_839.0, 5_053_793.0, 2_224_404.0],
        [-3_246_279.0, 5_056_353.0, 2_226_964.0],
    ),
    (
        [6_084_994.0, 1_508_523.0, 1_585_329.0],
        [6_090_114.0, 1_513_643.0, 1_590_449.0],
    ),
    (
        [5_029_499.0, 3_141_737.0, 2_448_084.0],
        [5_034_619.0, 3_146_857.0, 2_453_204.0],
    ),
];

/// The hash of the clusters in each of the boxes above, and how many there are: the rules that
/// place them (sunlit slope, cave wall, room), the dice that shape them and the floats under all
/// of it, before they are in any brick.
const CRYSTALS_GOLDEN: [(usize, u64); 4] = [
    (10, 0x66dcf0b0de06fd3b),
    (15, 0xe48c42c933fae6b2),
    (140, 0xfe9a0a000436c885),
    (46, 0xbebadb057450351b),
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
    (0, [-754549, -197403, 186939], 240, 0x7979fa9e3eb95321),
    (1, [-377275, -98702, 93469], 46, 0x560ad3728ebad905),
    (2, [-188638, -49351, 46734], 7, 0x8dab327a97c35a9a),
    (3, [-94319, -24676, 23367], 1, 0xbbc4332115bdddfb),
    (0, [-405987, 631827, 278220], 105, 0x3e8b2a65287f9beb),
    (1, [-202994, 315913, 139110], 49, 0x6f1764d431ad2e1b),
    (2, [-101497, 157956, 69555], 12, 0x27155e2183d8bb67),
    (3, [-50749, 78978, 34777], 3, 0x8ff054e02dd45995),
    // Cave clusters.
    (0, [760908, 188685, 198739], 158, 0x8229f3ef487c3605),
    (1, [380454, 94342, 99369], 25, 0xc4880e85b6fb7739),
    (2, [190227, 47171, 49684], 14, 0x674f6df64b118bfe),
    (3, [95113, 23585, 24842], 2, 0x69df9015e53062a1),
    (0, [629083, 393153, 306217], 254, 0xf0095bb26de566e1),
    (1, [314541, 196576, 153108], 33, 0xdf83f23a8362129f),
    (2, [157270, 98288, 76554], 9, 0x3f008fca153a4f9f),
    (3, [78635, 49144, 38277], 3, 0xefb980ce6ba6bf0f),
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
