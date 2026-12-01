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

const WORLD_MAP_HASH: u64 = 0xae8ebf5f95a83ff5;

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
    ([347028, 571601, -440807], Air, 0x6ab05ef9aa8b9b25),
    ([347017, 571583, -440793], Air, 0x6ab05ef9aa8b9b25),
    ([347016, 571582, -440792], Mixed, 0x13821878225b3c51),
    ([347014, 571579, -440790], Solid, 0xb3c594f58463b525),
    ([347010, 571571, -440784], Solid, 0x6fa64afc62031525),
    ([347001, 571556, -440773], Solid, 0xe0e4f56507851525),
    ([346979, 571521, -440745], Solid, 0x4d3463ca4f10d325),
    ([346957, 571484, -440717], Solid, 0xd97e511494bfdb25),
    // The other biomes: sand over sandstone, snow over ice over gravel over granite, basalt
    // and obsidian.
    ([130793, -318141, 722574], Air, 0x6ab05ef9aa8b9b25),
    ([130792, -318139, 722570], Mixed, 0x64e60cb87514edcd),
    ([130792, -318137, 722565], Solid, 0x0dc0fd820e036725),
    ([130786, -318124, 722536], Solid, 0xe0e4f56507851525),
    ([-349513, 692012, -200501], Mixed, 0x4469f443e7b39981),
    ([-349512, 692011, -200500], Mixed, 0x66b2d4f7472e4a3b),
    ([-349510, 692008, -200499], Solid, 0xfeb0233604966725),
    ([-349506, 692000, -200497], Solid, 0x4a6835539d1e5b25),
    ([-360785, 649641, -296392], Mixed, 0x8593cb56fec18035),
    ([-360785, 649640, -296392], Mixed, 0x31a9858f17bcba45),
    ([-360783, 649637, -296390], Solid, 0xfc11e2d7244c1525),
    ([-360778, 649629, -296386], Solid, 0x3725155588c5a725),
    // The ocean: water, the sea's surface and the sea floor, and a coast.
    ([-746207, 259681, -125477], Air, 0x6ab05ef9aa8b9b25),
    ([-746205, 259680, -125476], Mixed, 0x0ff756b8d06e3595),
    ([-746204, 259680, -125476], Solid, 0xb812ab782d86a725),
    ([-746199, 259678, -125475], Solid, 0xb812ab782d86a725),
    ([-739122, 257215, -124285], Solid, 0xb812ab782d86a725),
    ([-739117, 257213, -124284], Mixed, 0x7d5872f72a483f51),
    ([-739104, 257209, -124282], Solid, 0x6fa64afc62031525),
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
    ([-56565, 795045, -56565], Mixed, 0xe535ae00cf16e0da),
    ([-56565, 795044, -56565], Mixed, 0x0d78dfe3b41db94f),
    // Caves (#46), at the first mouth of the caves of each of two boxes of the map (the
    // temperate plain and the snowy range): the sky above a mouth, the mouth, a brick of ground
    // over the cave, and the strata below, which the caves did not change.
    ([155112, 227549, -751423], Air, 0x6ab05ef9aa8b9b25),
    ([155108, 227544, -751406], Air, 0x6ab05ef9aa8b9b25),
    ([155108, 227544, -751404], Air, 0x6ab05ef9aa8b9b25),
    ([155106, 227541, -751395], Mixed, 0x2d7059f3dbf8b527),
    ([155104, 227538, -751385], Solid, 0x6fa64afc62031525),
    ([155098, 227529, -751357], Solid, 0xe0e4f56507851525),
    ([-325755, 568991, -462596], Air, 0x6ab05ef9aa8b9b25),
    ([-325749, 568981, -462587], Mixed, 0xbdb69246ad80ed87),
    ([-325745, 568973, -462581], Solid, 0x4a6835539d1e5b25),
    ([-325733, 568952, -462564], Solid, 0x4d3463ca4f10d325),
    // Chambers, which are wide enough to be seen from further away: bricks wholly cave.
    ([154036, 227159, -751163], Air, 0x6ab05ef9aa8b9b25),
    ([158480, 226273, -751031], Air, 0x6ab05ef9aa8b9b25),
    ([-326170, 569850, -460005], Air, 0x6ab05ef9aa8b9b25),
    ([-326088, 570340, -459067], Air, 0x6ab05ef9aa8b9b25),
];

/// Boxes of Voxels from the centre, a few caves' cubes each, that [`CAVES_GOLDEN`] hashes the
/// tubes of: around the mouths and chambers of the bricks above.
const CAVES_BOXES: [([f64; 3], [f64; 3]); 2] = [
    (
        [1_240_012.0, 1_821_873.0, -6_013_329.0],
        [1_250_012.0, 1_831_873.0, -6_003_329.0],
    ),
    (
        [-2_613_942.0, 4_552_512.0, -3_693_977.0],
        [-2_603_942.0, 4_562_512.0, -3_683_977.0],
    ),
];

/// The hash of the tubes of the caves that the walk makes in each of the boxes above: the tubes
/// themselves, so that a change to the walk, or to the floats under it, shows here before it
/// shows in the bricks.
const CAVES_GOLDEN: [u64; 2] = [0x480568c75312da64, 0xf9d7f5663edb96ba];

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
const REGION_GROUND: [f64; 3] = [2776128.0, 4572656.0, -3526336.0];

/// The hash of the store that `region_around` makes there.
const REGION_HASH: u64 = 0xf2ed10cc3e6c6145;

fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::generate(SEED, WORLD_MAP_SIZE)))
}

/// The Spawn of this seed, to the bit (`f64::to_bits`): the same on every machine.
const SPAWN_BITS: [u64; 3] = [
    4705436209477166307,
    13930434779945032415,
    13922270691190087240,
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
    (2, [347016, 571582, -440792], Mixed, 0xccac56a22de8c681),
    (4, [347016, 571582, -440792], Mixed, 0x8cb0b8ca08115a8b),
    (6, [347016, 571582, -440792], Mixed, 0xb7c40557f303f94b),
    (9, [347016, 571582, -440792], Mixed, 0x2c03b7f70498b8a5),
    (12, [347016, 571582, -440792], Mixed, 0x8db08b3640f578f9),
    (15, [347016, 571582, -440792], Mixed, 0xfaa24e3d247abc90),
    (20, [347016, 571582, -440792], Mixed, 0xa88f78d71daeb1d2),
    (24, [347016, 571582, -440792], Air, 0x6ab05ef9aa8b9b25),
    // The other biomes, the sky above the land, the ocean, a coast and a polar sea.
    (3, [-349513, 692012, -200501], Mixed, 0x5d9a16a29b502c07),
    (7, [-349513, 692012, -200501], Mixed, 0x4a9bd9c92baaea10),
    (3, [-360785, 649641, -296392], Mixed, 0x1ecb231aef3365f1),
    (7, [-360785, 649641, -296392], Mixed, 0x4fe6869e96e29bfa),
    (4, [130792, -318139, 722570], Mixed, 0xfc0704416065dc38),
    (3, [347017, 571583, -440793], Mixed, 0xd67f9d7144cb27e5),
    (5, [-746205, 259680, -125476], Mixed, 0xcead9da5da0fd411),
    (10, [-746205, 259680, -125476], Mixed, 0xf627b08c71b328c5),
    (5, [-488575, 589499, -231917], Mixed, 0x624873f53ffdbfb3),
    (2, [-56632, 795981, -56632], Mixed, 0x421ff49a862a1cd5),
    (4, [-56632, 795981, -56632], Mixed, 0x5c22c1ea708fdedd),
    (8, [-56632, 795981, -56632], Mixed, 0xb80b73700d10194d),
    // Under the caves: a Voxel is a cave at the levels where a tube holds most of it, and not
    // from level 8, so these differ from what the ground makes at levels 1 to 4 and not at 8.
    (2, [155108, 227544, -751404], Mixed, 0x75d0f7b3a6385ac5),
    (3, [155108, 227544, -751404], Mixed, 0xad3a641966b6f6de),
    (4, [155108, 227544, -751404], Mixed, 0xfb7403850810b2df),
    (3, [-325753, 568988, -462593], Mixed, 0x692a0e47925c73e1),
    (4, [-325753, 568988, -462593], Mixed, 0xa2aabc4a8b83fc4b),
    (8, [155108, 227544, -751404], Mixed, 0x94896d2bcecee3da),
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
        [5_736_731.0, 1_264_300.0, -2_619_177.0],
        [5_739_291.0, 1_266_860.0, -2_616_617.0],
    ),
    (
        [1_921_257.0, 4_527_669.0, 4_110_544.0],
        [1_923_817.0, 4_530_229.0, 4_113_104.0],
    ),
    (
        [2_322_986.0, -921_498.0, 5_908_658.0],
        [2_328_106.0, -916_378.0, 5_913_778.0],
    ),
    (
        [-938_569.0, 5_168_474.0, 3_694_868.0],
        [-933_449.0, 5_173_594.0, 3_699_988.0],
    ),
];

/// The hash of the clusters in each of the boxes above, and how many there are: the rules that
/// place them (sunlit slope, cave wall, room), the dice that shape them and the floats under all
/// of it, before they are in any brick.
const CRYSTALS_GOLDEN: [(usize, u64); 4] = [
    (25, 0x4a32f055062db839),
    (25, 0x2d319331ace75ecd),
    (142, 0xc4bea1d96784b9b3),
    (154, 0x4ccee3c1984ba73f),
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
    (0, [717268, 158136, -327204], 149, 0x832c9d3f6cd1b08a),
    (1, [358634, 79068, -163602], 61, 0x2cc1db61d5de654a),
    (2, [179317, 39534, -81801], 6, 0x2c2ac0fa8cf36252),
    (3, [89658, 19767, -40901], 2, 0x3198e332cc3d100d),
    (0, [240389, 566120, 513931], 140, 0x3e8ca6e5ae222695),
    (1, [120194, 283060, 256965], 30, 0xc6865a0e72986200),
    (2, [60097, 141530, 128482], 5, 0xf64dfedbb702f526),
    (3, [30048, 70765, 64241], 3, 0xf33e11e8135cf49d),
    // Cave clusters.
    (0, [290710, -115038, 738692], 118, 0x5c38c1073d2de5a7),
    (1, [145355, -57519, 369346], 118, 0x77dd24c197e3fe99),
    (2, [72677, -28760, 184673], 17, 0xd0b466f436a80267),
    (3, [36338, -14380, 92336], 1, 0xc1094d61d5f9d78b),
    (0, [-117251, 646557, 461899], 160, 0x8ec485b4131632fb),
    (1, [-58626, 323278, 230949], 81, 0xbfae27a57596a6e0),
    (2, [-29313, 161639, 115474], 15, 0x9b28ec69062c11c0),
    (3, [-14657, 80819, 57737], 3, 0xce271afb598c97c8),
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
