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
    assert_eq!(GENERATOR_VERSION, 8);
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

const WORLD_MAP_HASH: u64 = 0x877b11ec7f0c6883;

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
    ([562415, -556568, -124046], Air, 0x6ab05ef9aa8b9b25),
    ([562397, -556551, -124043], Air, 0x6ab05ef9aa8b9b25),
    ([562396, -556550, -124042], Mixed, 0x511e59ee88642b94),
    ([562393, -556547, -124042], Solid, 0xb3c594f58463b525),
    ([562386, -556540, -124040], Solid, 0x6fa64afc62031525),
    ([562370, -556525, -124037], Solid, 0xe0e4f56507851525),
    ([562336, -556490, -124029], Solid, 0x4d3463ca4f10d325),
    ([562300, -556455, -124021], Solid, 0xd97e511494bfdb25),
    // The other biomes: sand over sandstone, snow over ice over gravel over granite, basalt
    // and obsidian.
    ([465218, -460382, 460382], Air, 0x6ab05ef9aa8b9b25),
    ([465215, -460380, 460379], Mixed, 0x7527ea74cee5f4a0),
    ([465212, -460377, 460376], Solid, 0x0dc0fd820e036725),
    ([465193, -460358, 460357], Solid, 0xe0e4f56507851525),
    ([-42528, 597743, 530723], Mixed, 0x4fa983bb6a90777b),
    ([-42528, 597742, 530722], Mixed, 0xb4d728314bca5abe),
    ([-42528, 597739, 530719], Solid, 0xfeb0233604966725),
    ([-42527, 597731, 530713], Solid, 0x4a6835539d1e5b25),
    ([751026, 88881, -261359], Mixed, 0x6b2f174ca5162d49),
    ([751025, 88881, -261359], Solid, 0x3725155588c5a725),
    ([751021, 88880, -261357], Solid, 0xfc11e2d7244c1525),
    ([751012, 88879, -261354], Solid, 0x3725155588c5a725),
    // The ocean: water, the sea's surface and the sea floor, and a coast.
    ([477786, -472820, 433781], Air, 0x6ab05ef9aa8b9b25),
    ([477785, -472818, 433780], Mixed, 0x953d0eba638c3059),
    ([477784, -472818, 433779], Mixed, 0x186070a4213aa719),
    ([477782, -472815, 433776], Solid, 0xb812ab782d86a725),
    ([477258, -472297, 433301], Solid, 0xb812ab782d86a725),
    ([477255, -472294, 433298], Mixed, 0x6c194a3da93642a7),
    ([477247, -472286, 433291], Solid, 0x6fa64afc62031525),
    ([579413, -549531, -47920], Mixed, 0x874e84d3448acd79),
    ([579409, -549527, -47919], Solid, 0xb812ab782d86a725),
    ([579392, -549510, -47918], Mixed, 0xcedf4cee11d7595a),
    ([579391, -549509, -47918], Mixed, 0xdfe8aec454e163c7),
    ([579364, -549484, -47916], Solid, 0xe0e4f56507851525),
    // A polar sea, from the water below to the air above: the water, the ice over it, and the
    // air over that.
    ([-76546, 720066, 340124], Air, 0x6ab05ef9aa8b9b25),
    ([-76543, 720044, 340114], Mixed, 0xd2842f1c8ce88c59),
    ([-76543, 720043, 340113], Mixed, 0xd22c45472bc84845),
    ([-76543, 720039, 340111], Solid, 0xb812ab782d86a725),
    ([-76231, 717108, 338727], Mixed, 0x21a649a2f12cb8fe),
    ([-76231, 717107, 338726], Mixed, 0x810521630d0b5f25),
    // Caves (#46), at a few of the mouths on this map and under it: the sky above a mouth, bricks
    // that are mostly cave, one wholly cave under the ground (air, where the strata would be), and
    // the strata below, which the caves did not change.
    ([-518940, -47858, -609813], Air, 0x6ab05ef9aa8b9b25),
    ([-518921, -47856, -609797], Mixed, 0x4b2289fbfe2a1986),
    ([-518922, -47861, -609799], Mixed, 0x1ceb3df5fa9f6208),
    ([-518917, -47855, -609786], Solid, 0x6fa64afc62031525),
    ([-518903, -47854, -609769], Solid, 0xe0e4f56507851525),
    ([-518345, -45716, -610733], Mixed, 0x65632a9241743eec),
    ([-518346, -45719, -610735], Mixed, 0xd81ebc5e2ed63dc5),
    ([-518341, -45716, -610722], Solid, 0x6fa64afc62031525),
    // Chambers, which are wide enough to be seen from further away: bricks wholly cave.
    ([-518919, -47834, -609790], Air, 0x6ab05ef9aa8b9b25),
    ([-518919, -47833, -609790], Air, 0x6ab05ef9aa8b9b25),
    ([-518343, -45688, -610724], Air, 0x6ab05ef9aa8b9b25),
];

/// Boxes of Voxels from the centre, a few caves' cubes each, that [`CAVES_GOLDEN`] hashes the
/// tubes of: around the mouths and chambers of the bricks above.
const CAVES_BOXES: [([f64; 3], [f64; 3]); 2] = [
    (
        [-4_156_413.0, -387_847.0, -4_881_376.0],
        [-4_146_413.0, -377_847.0, -4_875_376.0],
    ),
    (
        [-4_151_806.0, -370_731.0, -4_888_862.0],
        [-4_141_806.0, -360_731.0, -4_882_862.0],
    ),
];

/// The hash of the tubes of the caves that the walk makes in each of the boxes above: the tubes
/// themselves, so that a change to the walk, or to the floats under it, shows here before it
/// shows in the bricks.
const CAVES_GOLDEN: [u64; 2] = [0x2fca4557eaff4687, 0x9c0452fb03931213];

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
const REGION_GROUND: [f64; 3] = [4499175.0, -4452399.0, -992338.0];

/// The hash of the store that `region_around` makes there.
const REGION_HASH: u64 = 0x08131af007ca23e8;

fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::generate(SEED, WORLD_MAP_SIZE)))
}

/// The Spawn of this seed, to the bit (`f64::to_bits`): the same on every machine.
const SPAWN_BITS: [u64; 3] = [
    4703914955577245351,
    4705622922597792275,
    13929263278962894745,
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
    (2, [562396, -556550, -124042], Mixed, 0x6898e36fd2996299),
    (4, [562396, -556550, -124042], Mixed, 0x1b0d6c2531648444),
    (6, [562396, -556550, -124042], Mixed, 0x63184cc0b85d0fe7),
    (9, [562396, -556550, -124042], Mixed, 0x1964039f7451def2),
    (12, [562396, -556550, -124042], Mixed, 0x00fefe40ea946fe2),
    (15, [562396, -556550, -124042], Mixed, 0xf575608dfb393351),
    (20, [562396, -556550, -124042], Mixed, 0x9774d318bb5f099b),
    (24, [562396, -556550, -124042], Air, 0x6ab05ef9aa8b9b25),
    // The other biomes, the sky above the land, the ocean, a coast and a polar sea.
    (3, [-42528, 597743, 530723], Mixed, 0xa89f05e276693319),
    (7, [-42528, 597743, 530723], Mixed, 0x535c9238b5f51d83),
    (3, [751026, 88881, -261359], Mixed, 0x03a8aa954b2a6444),
    (7, [751026, 88881, -261359], Mixed, 0xe60809bf63ef49df),
    (4, [465215, -460380, 460379], Mixed, 0x8dfdac1ff1bf6fbf),
    (3, [562397, -556551, -124043], Mixed, 0x4057c29d20b562fc),
    (5, [477785, -472818, 433780], Mixed, 0x8e2fc5bdf13d90ed),
    (10, [477785, -472818, 433780], Mixed, 0x93c68ab81738db30),
    (5, [579413, -549531, -47920], Mixed, 0x2f2fdbe1b3186441),
    (2, [-76543, 720044, 340114], Mixed, 0xd2842f1c8ce88c59),
    (4, [-76543, 720044, 340114], Mixed, 0x73f6800a14c645a1),
    (8, [-76543, 720044, 340114], Mixed, 0xb28b4226ba8e5c69),
    // Under the caves: a Voxel is a cave at the levels where a tube holds most of it, and not
    // from level 8, so these differ from what the ground makes at levels 1 to 4 and not at 8.
    (2, [-518921, -47856, -609797], Mixed, 0x4e75c934174ffef4),
    (3, [-518921, -47856, -609797], Mixed, 0xbbe5b6d3bc52d21b),
    (4, [-518921, -47856, -609797], Mixed, 0x65c549c2d42f7336),
    (3, [-518922, -47861, -609799], Mixed, 0x69d8e09ae0a72b89),
    (3, [-518345, -45716, -610733], Mixed, 0x85180e66b43be6c7),
    (8, [-518921, -47856, -609797], Mixed, 0xe79400483707d299),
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
        [4037109.0, -3192646.0, -3836653.0],
        [4039669.0, -3190086.0, -3834093.0],
    ),
    (
        [4008835.0, -3170005.0, -3894227.0],
        [4011395.0, -3167445.0, -3891667.0],
    ),
    (
        [4494293.0, 2465166.0, 3902224.0],
        [4499413.0, 2470286.0, 3907344.0],
    ),
    (
        [6070251.0, -49845.0, 2226443.0],
        [6075371.0, -44725.0, 2231563.0],
    ),
];

/// The hash of the clusters in each of the boxes above, and how many there are: the rules that
/// place them (sunlit slope, cave wall, room), the dice that shape them and the floats under all
/// of it, before they are in any brick.
const CRYSTALS_GOLDEN: [(usize, u64); 4] = [
    (17, 0x2c725ff28b4f1625),
    (16, 0x20512f3cb65ca5a6),
    (266, 0x5a10820c89c3485b),
    (233, 0x34bc057e75e9751a),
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
    (0, [504893, -398920, -479311], 204, 0x0875fa9d353166dd),
    (1, [252446, -199460, -239656], 41, 0x77ebb3edeced5e0c),
    (2, [126223, -99730, -119828], 14, 0xdac1489bb5e07464),
    (3, [63111, -49865, -59914], 2, 0xbcdd9b6b22eef333),
    (0, [501224, -395944, -486760], 109, 0x982965285a8b3079),
    (1, [250612, -197972, -243380], 44, 0xf653cbad122d9f5f),
    (2, [125306, -98986, -121690], 6, 0x12b9fe81d06b74d6),
    (3, [62653, -49493, -60845], 1, 0x998efeaa5a48bf2a),
    // Cave clusters.
    (0, [561932, 308492, 488153], 180, 0x2c050cd089492917),
    (1, [280966, 154246, 244076], 88, 0x9cef53e2f0a75757),
    (2, [140483, 77123, 122038], 20, 0x9b6ba61c50165159),
    (3, [70241, 38561, 61019], 2, 0x873f47042c0b7a43),
    (0, [758873, -6183, 278520], 226, 0x7a94c58a7348d02b),
    (1, [379436, -3092, 139260], 131, 0x169ae07e444f4eb2),
    (2, [189718, -1546, 69630], 17, 0x5b9fc78f78f6353e),
    (3, [94859, -773, 34815], 2, 0x8c8c3d38581bcf57),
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
