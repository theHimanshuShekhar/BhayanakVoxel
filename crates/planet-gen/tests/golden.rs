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
    assert_eq!(GENERATOR_VERSION, 10);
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

const WORLD_MAP_HASH: u64 = 0xe9db1d2e6f583241;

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
    ([314873, 603591, -420483], Air, 0x6ab05ef9aa8b9b25),
    ([314863, 603571, -420470], Air, 0x6ab05ef9aa8b9b25),
    ([314863, 603570, -420469], Mixed, 0x0c5e3b13ed60b0e5),
    ([314861, 603567, -420467], Solid, 0xb3c594f58463b525),
    ([314857, 603559, -420461], Solid, 0x6fa64afc62031525),
    ([314849, 603543, -420450], Solid, 0xe0e4f56507851525),
    ([314829, 603506, -420424], Solid, 0x4d3463ca4f10d325),
    ([314809, 603467, -420397], Solid, 0xd97e511494bfdb25),
    // The other biomes: sand over sandstone, snow over ice over gravel over granite, basalt
    // and obsidian.
    ([64406, -171766, 778765], Air, 0x6ab05ef9aa8b9b25),
    ([64405, -171765, 778761], Mixed, 0xc9319ef0c0f2cfb8),
    ([64405, -171763, 778756], Solid, 0x0dc0fd820e036725),
    ([64402, -171756, 778724], Solid, 0xe0e4f56507851525),
    ([-349474, 691936, -200478], Mixed, 0xe7100edb4367184f),
    ([-349473, 691935, -200478], Mixed, 0x181f1f1d3c6b52cf),
    ([-349472, 691933, -200477], Solid, 0xfeb0233604966725),
    ([-349468, 691925, -200475], Solid, 0x4a6835539d1e5b25),
    ([-801950, 57056, 21292], Mixed, 0x883cb17eb93cca6d),
    ([-801949, 57056, 21292], Mixed, 0x009a276888d33085),
    ([-801945, 57055, 21291], Solid, 0xfc11e2d7244c1525),
    ([-801935, 57055, 21291], Solid, 0x3725155588c5a725),
    // The ocean: the sea's surface with the air over it and the water under it, and the sea
    // floor of the deep sea with the water over it and the rock under it, and a shallow coast.
    ([-704587, 367559, -91987], Air, 0x6ab05ef9aa8b9b25),
    ([-704585, 367558, -91987], Mixed, 0x4b2abd37122e9bfd),
    ([-704584, 367558, -91987], Solid, 0xb812ab782d86a725),
    ([-704579, 367555, -91986], Solid, 0xb812ab782d86a725),
    ([-566420, 394587, -394588], Solid, 0xb812ab782d86a725),
    ([-566416, 394584, -394585], Mixed, 0xeeb7875fa2c0cbc5),
    ([-566407, 394578, -394579], Solid, 0x6fa64afc62031525),
    ([-472297, 597676, -244375], Mixed, 0x37ddefa86e1075a5),
    ([-472294, 597671, -244373], Solid, 0xb812ab782d86a725),
    ([-472213, 597569, -244331], Solid, 0xe0e4f56507851525),
    ([-472213, 597569, -244332], Solid, 0xe0e4f56507851525),
    ([-472187, 597535, -244318], Solid, 0x4d3463ca4f10d325),
    // A polar sea, from the air above to the water below: the air, the surface, which is ice
    // and water in one brick, and the water; and its floor.
    ([-29909, 798525, -38747], Air, 0x6ab05ef9aa8b9b25),
    ([-29908, 798501, -38746], Mixed, 0x859ee3fc07485fa5),
    ([-29908, 798499, -38746], Mixed, 0xbe531829c82eb525),
    ([-29908, 798495, -38746], Solid, 0xb812ab782d86a725),
    ([-29633, 791148, -38389], Mixed, 0x81f10bd58b270530),
    ([-29633, 791147, -38389], Mixed, 0xed06d4573cef8d59),
    // Caves (#46), at the first mouth of the caves of each of two boxes of the map (the
    // temperate plain and the snowy range): the sky above a mouth, the mouth, a brick of ground
    // over the cave, and the strata below, which the caves did not change.
    ([159309, 223174, -751719], Air, 0x6ab05ef9aa8b9b25),
    ([159303, 223166, -751690], Air, 0x6ab05ef9aa8b9b25),
    ([159303, 223166, -751691], Air, 0x6ab05ef9aa8b9b25),
    ([159303, 223165, -751686], Mixed, 0x7a47894d1052a751),
    ([159302, 223163, -751681], Solid, 0x6fa64afc62031525),
    ([159295, 223155, -751653], Solid, 0xe0e4f56507851525),
    ([-320348, 566979, -466791], Air, 0x6ab05ef9aa8b9b25),
    ([-320340, 566965, -466779], Mixed, 0x5ef0e7a99d8551f1),
    ([-320336, 566959, -466775], Solid, 0x4a6835539d1e5b25),
    ([-320326, 566941, -466759], Solid, 0x4d3463ca4f10d325),
    // Chambers, which are wide enough to be seen from further away: bricks wholly cave.
    ([159256, 226783, -750543], Air, 0x6ab05ef9aa8b9b25),
    ([159167, 226686, -750625], Air, 0x6ab05ef9aa8b9b25),
    ([-321615, 565987, -467070], Air, 0x6ab05ef9aa8b9b25),
    ([-320246, 567286, -466900], Air, 0x6ab05ef9aa8b9b25),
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
const CAVES_GOLDEN: [u64; 2] = [0x6ec152471ee27d9d, 0xe5adcb99af687ce2];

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
const REGION_GROUND: [f64; 3] = [2518904.0, 4828560.0, -3363752.0];

/// The hash of the store that `region_around` makes there.
const REGION_HASH: u64 = 0xdf9d9c9c90e4def0;

fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::generate(SEED, WORLD_MAP_SIZE)))
}

/// The Spawn of this seed, to the bit (`f64::to_bits`): the same on every machine.
const SPAWN_BITS: [u64; 3] = [
    4700862110424340890,
    4705864367042761938,
    4706717539186881344,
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
    (2, [314863, 603570, -420469], Mixed, 0x3ef43e213d3b617f),
    (4, [314863, 603570, -420469], Mixed, 0x07b54c1d9402b5fb),
    (6, [314863, 603570, -420469], Mixed, 0xd298a8272d76ad66),
    (9, [314863, 603570, -420469], Mixed, 0xb8590213912c78ae),
    (12, [314863, 603570, -420469], Mixed, 0x8c467ea01ac00ee5),
    (15, [314863, 603570, -420469], Mixed, 0x7e7143f5e6fc937a),
    (20, [314863, 603570, -420469], Mixed, 0xf9ddaa43e7d22ec8),
    (24, [314863, 603570, -420469], Air, 0x6ab05ef9aa8b9b25),
    // The other biomes, the sky above the land, the ocean, a coast and a polar sea.
    (3, [-349474, 691936, -200478], Mixed, 0x9dc4e37d983376fc),
    (7, [-349474, 691936, -200478], Mixed, 0x294445539b86764e),
    (3, [-801950, 57056, 21292], Mixed, 0x7ff6e10ca689a2cc),
    (7, [-801950, 57056, 21292], Mixed, 0x6b664cd7ed098fda),
    (4, [64405, -171765, 778761], Mixed, 0x447b5e5fbffe5ed8),
    (3, [314863, 603571, -420470], Mixed, 0x26d818aadab8c93c),
    (5, [-704585, 367558, -91987], Mixed, 0xda5976fd34cc888d),
    (10, [-704585, 367558, -91987], Mixed, 0x43b8a7f4784868c9),
    (5, [-472297, 597676, -244375], Mixed, 0xa7812bd1c689f3d1),
    (2, [-29908, 798501, -38746], Mixed, 0xcd2682c2cf3c9871),
    (4, [-29908, 798501, -38746], Mixed, 0xe7722b37b3569e61),
    (8, [-29908, 798501, -38746], Mixed, 0xf18b7618cfa2982d),
    // Under the caves: a Voxel is a cave at the levels where a tube holds most of it, and not
    // from level 8, so these differ from what the ground makes at levels 1 to 4 and not at 8.
    (2, [159303, 223165, -751686], Mixed, 0x148f4b0f31e72cfd),
    (3, [159303, 223165, -751686], Mixed, 0xb214d2b6c568a1b5),
    (4, [159303, 223165, -751686], Mixed, 0x55db029100984be2),
    (3, [-320340, 566965, -466779], Mixed, 0xcde86711169e68da),
    (4, [-320340, 566965, -466779], Mixed, 0x78fd82f3ab145504),
    (8, [159303, 223165, -751686], Mixed, 0xbdfc86624872cb04),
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
        [4_489_722.0, -4_445_593.0, -1_176_021.0],
        [4_492_283.0, -4_443_032.0, -1_173_460.0],
    ),
    (
        [4_558_753.0, -4_419_648.0, 1_385_229.0],
        [4_561_314.0, -4_417_087.0, 1_387_790.0],
    ),
    (
        [6_414_693.0, -242_920.0, 30_993.0],
        [6_419_814.0, -237_799.0, 36_114.0],
    ),
    (
        [-4_774_224.0, -3_414_428.0, -2_571_776.0],
        [-4_769_103.0, -3_409_307.0, -2_566_655.0],
    ),
];

/// The hash of the clusters in each of the boxes above, and how many there are: the rules that
/// place them (sunlit slope, cave wall, room), the dice that shape them and the floats under all
/// of it, before they are in any brick.
const CRYSTALS_GOLDEN: [(usize, u64); 4] = [
    (20, 0x4fe13f5b7eaaa68d),
    (12, 0x467837d15b1f6564),
    (190, 0x780a3955259f0887),
    (128, 0x71e1685fec211244),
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
    (0, [561508, -555443, -146706], 350, 0xb1f6f8d57dd69045),
    (1, [280754, -277722, -73353], 78, 0x1342ef0a9e05fe49),
    (2, [140377, -138861, -36677], 20, 0xebb2c5d336ec05fc),
    (3, [70188, -69431, -18339], 3, 0xc2f47d90e3e591c7),
    (0, [570082, -552212, 173284], 256, 0x220bd0af53bb696b),
    (1, [285041, -276106, 86642], 45, 0x055b2aff422b8bca),
    (2, [142520, -138053, 43321], 7, 0xea84e91b0bc03872),
    (3, [71260, -69027, 21660], 3, 0xf90a12b61e2181b8),
    // Cave clusters.
    (0, [801837, -30144, 4368], 333, 0xfa964af5d7600c64),
    (1, [400918, -15072, 2184], 46, 0xf8d510c6ad0b9c49),
    (2, [200459, -7536, 1092], 13, 0x0e7bcd07e39064fe),
    (3, [100229, -3768, 546], 4, 0x39fcf22aa21fcfa3),
    (0, [-596333, -426350, -321385], 239, 0x48fc3db0c98eabd8),
    (1, [-298167, -213175, -160693], 48, 0xc063db665e48e2e3),
    (2, [-149084, -106588, -80347], 9, 0x16bff0fd3c793b0b),
    (3, [-74542, -53294, -40174], 1, 0xb464231bcb0cb030),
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
