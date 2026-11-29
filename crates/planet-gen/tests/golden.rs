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

const WORLD_MAP_HASH: u64 = 0x3f815a2761e70385;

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
    ([562327, -544858, -170980], Air, 0x6ab05ef9aa8b9b25),
    ([562309, -544841, -170975], Air, 0x6ab05ef9aa8b9b25),
    ([562308, -544840, -170974], Mixed, 0x22cccabcee55d8eb),
    ([562305, -544837, -170973], Solid, 0xb3c594f58463b525),
    ([562298, -544830, -170971], Solid, 0x6fa64afc62031525),
    ([562283, -544815, -170967], Solid, 0xe0e4f56507851525),
    ([562248, -544782, -170956], Solid, 0x4d3463ca4f10d325),
    ([562212, -544747, -170945], Solid, 0xd97e511494bfdb25),
    // The other biomes: sand over sandstone, snow over ice over gravel over granite, basalt
    // and obsidian.
    ([481569, -446936, 456732], Air, 0x6ab05ef9aa8b9b25),
    ([481566, -446933, 456730], Mixed, 0xb9e3b2951dd596fd),
    ([481563, -446930, 456727], Solid, 0x0dc0fd820e036725),
    ([481543, -446912, 456708], Solid, 0xe0e4f56507851525),
    ([-42593, 598656, 531534], Mixed, 0xb5c9dacadc23a18d),
    ([-42593, 598655, 531533], Mixed, 0x0f6f6781939b574b),
    ([-42593, 598652, 531530], Solid, 0xfeb0233604966725),
    ([-42592, 598645, 531524], Solid, 0x4a6835539d1e5b25),
    ([774805, 91696, -181359], Mixed, 0x2b3c3df63f8f89d9),
    ([774804, 91695, -181359], Mixed, 0x2e36899731b5d095),
    ([774800, 91695, -181358], Solid, 0xfc11e2d7244c1525),
    ([774790, 91694, -181356], Solid, 0x3725155588c5a725),
    // The ocean: water, the sea's surface and the sea floor, and a coast.
    ([498277, -452386, 432516], Air, 0x6ab05ef9aa8b9b25),
    ([498276, -452385, 432514], Mixed, 0x0bde24b77b95e081),
    ([498275, -452384, 432514], Solid, 0xb812ab782d86a725),
    ([498272, -452381, 432511], Solid, 0xb812ab782d86a725),
    ([497603, -451774, 431930], Solid, 0xb812ab782d86a725),
    ([497600, -451771, 431927], Mixed, 0x1f0b8ff03eedff98),
    ([497591, -451763, 431920], Solid, 0x6fa64afc62031525),
    ([661106, -436555, -111167], Mixed, 0x1d18c97fd278bbe1),
    ([661101, -436552, -111166], Solid, 0xb812ab782d86a725),
    ([660980, -436472, -111146], Mixed, 0x74c9adf3bfd4feef),
    ([660979, -436471, -111145], Mixed, 0xbec9d64a5a9fdd65),
    ([660948, -436451, -111140], Solid, 0xe0e4f56507851525),
    // A polar sea, from the water below to the air above: the water, the ice over it, and the
    // air over that.
    ([-76546, 720066, 340124], Air, 0x6ab05ef9aa8b9b25),
    ([-76543, 720044, 340113], Mixed, 0x457e0c3801f2d705),
    ([-76543, 720043, 340113], Mixed, 0xd22c45472bc84845),
    ([-76543, 720039, 340111], Solid, 0xb812ab782d86a725),
    ([-76500, 719641, 339923], Mixed, 0x82cca54e88169a10),
    ([-76500, 719640, 339922], Mixed, 0x8d32323ec05ca325),
    // Caves (#46), at a few of the mouths on this map and under it: the sky above a mouth, bricks
    // that are mostly cave, bricks of the ground beside it, and the strata below, which the caves
    // did not change.
    ([-523940, -21661, -604458], Air, 0x6ab05ef9aa8b9b25),
    ([-523925, -21661, -604440], Air, 0x6ab05ef9aa8b9b25),
    ([-523927, -21663, -604437], Mixed, 0xb05a5b4d6a9bae95),
    ([-523921, -21661, -604442], Mixed, 0x465e30a487bcfff9),
    ([-523911, -21660, -604424], Solid, 0x6fa64afc62031525),
    ([-523900, -21660, -604411], Solid, 0xe0e4f56507851525),
    ([-500897, -80153, -618664], Air, 0x6ab05ef9aa8b9b25),
    ([-500882, -80151, -618646], Air, 0x6ab05ef9aa8b9b25),
    ([-500881, -80152, -618646], Mixed, 0xd9da09ed385d0f6d),
    ([-500869, -80149, -618629], Solid, 0x6fa64afc62031525),
    // Chambers, which are wide enough to be seen from further away: bricks wholly cave.
    ([-523534, -21587, -604267], Air, 0x6ab05ef9aa8b9b25),
    ([-523675, -21827, -604387], Air, 0x6ab05ef9aa8b9b25),
    ([-501072, -80673, -617976], Air, 0x6ab05ef9aa8b9b25),
    ([-501014, -80557, -618136], Air, 0x6ab05ef9aa8b9b25),
];

/// Boxes of Voxels from the centre, a few caves' cubes each, that [`CAVES_GOLDEN`] hashes the
/// tubes of: around the mouths and chambers of the bricks above.
const CAVES_BOXES: [([f64; 3], [f64; 3]); 2] = [
    (
        [-4_196_393.0, -178_282.0, -4_840_513.0],
        [-4_186_393.0, -168_282.0, -4_830_513.0],
    ),
    (
        [-4_012_054.0, -646_202.0, -4_954_162.0],
        [-4_002_054.0, -636_202.0, -4_944_162.0],
    ),
];

/// The hash of the tubes of the caves that the walk makes in each of the boxes above: the tubes
/// themselves, so that a change to the walk, or to the floats under it, shows here before it
/// shows in the bricks.
const CAVES_GOLDEN: [u64; 2] = [0x787c92b0ef112794, 0x36f48e81d83822fb];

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
const REGION_GROUND: [f64; 3] = [4498464.0, -4358720.0, -1367792.0];

/// The hash of the store that `region_around` makes there.
const REGION_HASH: u64 = 0x113be219c3695170;

fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::generate(SEED, WORLD_MAP_SIZE)))
}

/// The Spawn of this seed, to the bit (`f64::to_bits`): the same on every machine.
const SPAWN_BITS: [u64; 3] = [
    4703982423248868110,
    4707143049909492780,
    13925889000289384483,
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
    (2, [562308, -544840, -170974], Mixed, 0x6068fe8da813f343),
    (4, [562308, -544840, -170974], Mixed, 0x46bf1b9e5289d2d6),
    (6, [562308, -544840, -170974], Mixed, 0x00a46edc6000e2cd),
    (9, [562308, -544840, -170974], Mixed, 0x4517a568dc92e122),
    (12, [562308, -544840, -170974], Mixed, 0x08096e74a56a562d),
    (15, [562308, -544840, -170974], Mixed, 0xadf98aaeca2b9d07),
    (20, [562308, -544840, -170974], Mixed, 0xbf743f517974eff5),
    (24, [562308, -544840, -170974], Air, 0x6ab05ef9aa8b9b25),
    // The other biomes, the sky above the land, the ocean, a coast and a polar sea.
    (3, [-42593, 598656, 531534], Mixed, 0x8bd8dba0284dc25e),
    (7, [-42593, 598656, 531534], Mixed, 0xb2c45132d086a820),
    (3, [774805, 91696, -181359], Mixed, 0x3fbb87378dda29e6),
    (7, [774805, 91696, -181359], Mixed, 0x78aaf615c4b6011c),
    (4, [481566, -446933, 456730], Mixed, 0xf964c33e9d5459b2),
    (3, [562309, -544841, -170975], Mixed, 0x17c6ecb3b09ad170),
    (5, [498276, -452385, 432514], Mixed, 0x5fc7e924db155a6d),
    (10, [498276, -452385, 432514], Mixed, 0x7263647639cab9fd),
    (5, [661106, -436555, -111167], Mixed, 0x6c9d69f11bd12c0d),
    (2, [-76543, 720044, 340113], Mixed, 0xd2842f1c8ce88c59),
    (4, [-76543, 720044, 340113], Mixed, 0x73f6800a14c645a1),
    (8, [-76543, 720044, 340113], Mixed, 0xb28b4226ba8e5c69),
    // Under the caves: a Voxel is a cave at the levels where a tube holds most of it, and not
    // from level 8, so these differ from what the ground makes at levels 1 to 4 and not at 8.
    (2, [-523925, -21661, -604440], Mixed, 0xc41226d6a7cbdae9),
    (3, [-523925, -21661, -604440], Mixed, 0x444de4d7f417a1b8),
    (4, [-523925, -21661, -604440], Mixed, 0x4c0a93a665f9536a),
    (3, [-500881, -80152, -618646], Mixed, 0xad6b4e7b2055d6de),
    (4, [-500881, -80152, -618646], Mixed, 0x66a52a5937a73fdc),
    (8, [-523925, -21661, -604440], Mixed, 0x6e79b845ee13444c),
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
        [3_825_058.0, -3_552_429.0, -3_708_746.0],
        [3_827_618.0, -3_549_869.0, -3_706_186.0],
    ),
    (
        [4_350_865.0, -3_524_028.0, -3_113_181.0],
        [4_353_425.0, -3_521_468.0, -3_110_621.0],
    ),
    (
        [4_496_535.0, -4_361_882.0, 1_630_504.0],
        [4_501_655.0, -4_356_762.0, 1_635_624.0],
    ),
    (
        [4_226_508.0, -3_757_458.0, 3_021_337.0],
        [4_231_628.0, -3_752_338.0, 3_026_457.0],
    ),
];

/// The hash of the clusters in each of the boxes above, and how many there are: the rules that
/// place them (sunlit slope, cave wall, room), the dice that shape them and the floats under all
/// of it, before they are in any brick.
const CRYSTALS_GOLDEN: [(usize, u64); 4] = [
    (8, 0xab54aedb4d379696),
    (15, 0x58097dec39a32705),
    (66, 0xdc553d50ea1e7f2a),
    (82, 0xe2abdc6546017ef1),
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
    (0, [478440, -443850, -463305], 115, 0xca5e748683af3067),
    (1, [239220, -221925, -231653], 25, 0x180b12faa555bed0),
    (2, [119610, -110963, -115827], 22, 0x0647ba061d1ba925),
    (3, [59805, -55482, -57914], 4, 0x35ac33485428444e),
    (0, [544024, -440279, -389014], 23, 0x19ebaa865553432c),
    (1, [272012, -220140, -194507], 36, 0xa84fd53d839ac899),
    (2, [136006, -110070, -97254], 4, 0xad910daa485e3076),
    (3, [68003, -55035, -48627], 1, 0x8ed4afba27e89237),
    // Cave clusters.
    (0, [562181, -544638, 204338], 214, 0x4912d15da4863f65),
    (1, [281090, -272319, 102169], 76, 0xff78b6f64b8b0ecf),
    (2, [140545, -136160, 51084], 23, 0x28640e4ce7421a65),
    (3, [70272, -68080, 25542], 3, 0x33516d44a017f5ef),
    (0, [528397, -469628, 378029], 19, 0x322eb47590138837),
    (1, [264198, -234814, 189014], 31, 0x70403c23a7021d0b),
    (2, [132099, -117407, 94507], 12, 0x545836a48f12737a),
    (3, [66049, -58704, 47253], 2, 0x741597f8f8bf1e8e),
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
