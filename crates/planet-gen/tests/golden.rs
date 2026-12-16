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
    assert_eq!(GENERATOR_VERSION, 24);
}

/// The hash of the Biome table's parsed content (`BiomeTable::content_hash`, #293): every row,
/// every property and every Voxel depth, so an edit to `biomes.toml` shows here before it shows
/// in a brick. It is part of the cache key too.
const BIOME_TABLE_HASH: u64 = 0xfde2a74e61d852ae;

#[test]
fn golden_biome_table_hash() {
    let actual = planet_gen::biomes::table().content_hash();
    assert_eq!(actual, BIOME_TABLE_HASH, "actual {actual:#018x}");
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

const WORLD_MAP_HASH: u64 = 0xe90bf5752f6d62be;

#[test]
fn golden_world_map_hash() {
    let actual = WorldMap::generate(SEED, WORLD_MAP_SIZE).content_hash();
    assert_eq!(actual, WORLD_MAP_HASH, "actual {actual:#018x}");
}

/// Bricks of the home Planet (100 km, `WORLD_RADIUS`, #397) on the coarse world map above, with a sample
/// of every layer of it.
#[rustfmt::skip]
const PLANET_GOLDEN: &[([i32; 3], Kind, u64)] = &[
    // The core, its edge, deep rock, and the interior's outer edge. The molten core is 40 km,
    // 800 000 Voxels, from the centre, brick 28867 along each axis of the diagonal. Brick
    // [28867, 28867, 28867] is across the edge (core and deep rock in one brick); the one over
    // 28862 is wholly inside it (molten core) and the one over 28872 is wholly outside it (deep
    // rock).
    ([0, 0, 0], Solid, 0x02c5150a75e71525),
    ([28862, 28862, 28862], Solid, 0x02c5150a75e71525),
    ([28867, 28867, 28867], Mixed, 0x901a2925f5a4f051),
    ([28872, 28872, 28872], Solid, 0xd97e511494bfdb25),
    // interior
    ([0, 125000, 0], Solid, 0xd97e511494bfdb25),
    // deep rock
    ([0, 235000, 0], Solid, 0xd97e511494bfdb25),
    // spawn surface
    ([-19650, -184842, -167818], Air, 0x6ab05ef9aa8b9b25),
    ([-19630, -184656, -167649], Solid, 0xb3c594f58463b525),
    ([-19626, -184620, -167617], Solid, 0xe0e4f56507851525),
    ([-19621, -184572, -167573], Solid, 0xe0e4f56507851525),
    ([-19620, -184565, -167566], Solid, 0xd97e511494bfdb25),
    ([-19591, -184288, -167315], Solid, 0xd97e511494bfdb25),
    // Meadow surface
    ([166610, -164878, 92528], Air, 0x6ab05ef9aa8b9b25),
    ([166443, -164714, 92436], Solid, 0xe0e4f56507851525),
    ([166411, -164682, 92418], Solid, 0xe0e4f56507851525),
    ([166368, -164639, 92394], Solid, 0xe0e4f56507851525),
    ([166362, -164633, 92390], Solid, 0xd97e511494bfdb25),
    ([166114, -164388, 92253], Solid, 0xd97e511494bfdb25),
    // Temperate forest surface
    ([174635, -172820, -53100], Air, 0x6ab05ef9aa8b9b25),
    ([174460, -172647, -53046], Solid, 0xb3c594f58463b525),
    ([174426, -172614, -53036], Solid, 0xe0e4f56507851525),
    ([174381, -172569, -53022], Solid, 0xe0e4f56507851525),
    ([174374, -172562, -53020], Solid, 0xd97e511494bfdb25),
    ([174114, -172305, -52941], Solid, 0xd97e511494bfdb25),
    // Desert dunes surface
    ([160665, -149111, -120869], Air, 0x6ab05ef9aa8b9b25),
    ([160504, -148961, -120748], Solid, 0x8be0c40c241ab525),
    ([160472, -148932, -120724], Solid, 0xe0e4f56507851525),
    ([160431, -148893, -120693], Solid, 0x0dc0fd820e036725),
    ([160424, -148887, -120688], Solid, 0xd97e511494bfdb25),
    ([160184, -148664, -120507], Solid, 0xd97e511494bfdb25),
    // Snowy plains surface
    ([-37108, 179079, 177217], Air, 0x6ab05ef9aa8b9b25),
    ([-37072, 178902, 177042], Mixed, 0x5b3e3ccc8017c9ec),
    ([-37064, 178868, 177008], Solid, 0x4d3463ca4f10d325),
    ([-37055, 178822, 176963], Solid, 0x0dc0fd820e036725),
    ([-37054, 178815, 176956], Solid, 0xd97e511494bfdb25),
    ([-36999, 178551, 176695], Solid, 0xd97e511494bfdb25),
    // Rocky mountains surface
    ([156164, -154541, 123404], Air, 0x6ab05ef9aa8b9b25),
    ([156008, -154387, 123281], Solid, 0x40312cd046acb525),
    ([155978, -154357, 123257], Solid, 0x40312cd046acb525),
    ([155938, -154317, 123225], Solid, 0x40312cd046acb525),
    ([155931, -154311, 123220], Solid, 0xd97e511494bfdb25),
    ([155699, -154081, 123037], Solid, 0xd97e511494bfdb25),
    // Jungle surface
    ([172515, -98757, -153173], Air, 0x6ab05ef9aa8b9b25),
    ([172343, -98658, -153020], Solid, 0xe0e4f56507851525),
    ([172309, -98639, -152990], Solid, 0xe0e4f56507851525),
    ([172264, -98613, -152951], Solid, 0xe0e4f56507851525),
    ([172258, -98609, -152945], Solid, 0xd97e511494bfdb25),
    ([172000, -98462, -152716], Solid, 0xd97e511494bfdb25),
    // Savanna surface
    ([154767, -143637, -134342], Air, 0x6ab05ef9aa8b9b25),
    ([154612, -143493, -134207], Mixed, 0x4d290fcb467260f9),
    ([154582, -143465, -134181], Solid, 0x0dc0fd820e036725),
    ([154541, -143428, -134146], Solid, 0x0dc0fd820e036725),
    ([154535, -143422, -134141], Solid, 0xd97e511494bfdb25),
    ([154303, -143207, -133939], Solid, 0xd97e511494bfdb25),
    // Wetlands surface
    ([249726, 20653, 3947], Air, 0x6ab05ef9aa8b9b25),
    ([249475, 20632, 3943], Solid, 0xf65bf38923781525),
    ([249427, 20628, 3943], Solid, 0xe0e4f56507851525),
    ([249362, 20622, 3942], Solid, 0xe0e4f56507851525),
    ([249352, 20622, 3941], Solid, 0xd97e511494bfdb25),
    ([248978, 20591, 3935], Solid, 0xd97e511494bfdb25),
    // Glacial peaks surface
    ([171612, -169829, 81061], Air, 0x6ab05ef9aa8b9b25),
    ([171443, -169662, 80981], Mixed, 0xe0e152234093cc85),
    ([171410, -169629, 80966], Solid, 0x40312cd046acb525),
    ([171366, -169586, 80945], Solid, 0x40312cd046acb525),
    ([171360, -169579, 80942], Solid, 0xd97e511494bfdb25),
    ([171107, -169329, 80822], Solid, 0xd97e511494bfdb25),
    // summit surface
    ([-91028, -170934, -180229], Air, 0x6ab05ef9aa8b9b25),
    ([-90942, -170772, -180058], Mixed, 0x189e8c8921ea3e0a),
    ([-90925, -170740, -180025], Solid, 0x40312cd046acb525),
    ([-90902, -170698, -179981], Solid, 0x40312cd046acb525),
    ([-90899, -170692, -179974], Solid, 0xd97e511494bfdb25),
    ([-90770, -170450, -179718], Solid, 0xd97e511494bfdb25),
    // steep face surface
    ([-164997, 156486, 105999], Air, 0x6ab05ef9aa8b9b25),
    ([-164831, 156329, 105893], Solid, 0x0dc0fd820e036725),
    ([-164799, 156299, 105872], Solid, 0xe0e4f56507851525),
    ([-164757, 156259, 105845], Solid, 0x0dc0fd820e036725),
    ([-164750, 156252, 105841], Solid, 0xd97e511494bfdb25),
    ([-164503, 156018, 105682], Solid, 0xd97e511494bfdb25),
    // ocean shallow surface
    ([145372, -143861, 143860], Air, 0x6ab05ef9aa8b9b25),
    ([145342, -143832, 143831], Solid, 0xb812ab782d86a725),
    ([145270, -143761, 143760], Solid, 0xb812ab782d86a725),
    ([142436, -140956, 140955], Solid, 0xb812ab782d86a725),
    // The deep ocean floor, 3 471 m under the sea at face 0 texel 112, 116: the sea's surface
    // with the air over it and the water under it, the water half way down, the floor where water
    // and rock are in one brick, and the rock under it.
    ([173351, 133685, -120763], Air, 0x6ab05ef9aa8b9b25),
    ([173343, 133678, -120757], Mixed, 0xb513318d42233e91),
    ([173341, 133677, -120756], Solid, 0xb812ab782d86a725),
    ([170334, 131358, -118661], Solid, 0xb812ab782d86a725),
    ([167322, 129035, -116563], Mixed, 0x535f539c1f44b038),
    ([167291, 129011, -116541], Solid, 0xe0e4f56507851525),
    // A shallow coast, face 0 texel 118, 0: the land at sea level meets the sea (330 water Voxels
    // in the brick at the ground) and the strata below it.
    ([154039, -152438, -124684], Air, 0x6ab05ef9aa8b9b25),
    ([154024, -152423, -124672], Mixed, 0xf6f99b4f83c9efd1),
    ([154022, -152422, -124671], Mixed, 0x102712b2b7e98626),
    ([154016, -152416, -124666], Solid, 0x0dc0fd820e036725),
    // polar sea
    ([-7615, 203308, 145371], Air, 0x6ab05ef9aa8b9b25),
    ([-7614, 203266, 145341], Mixed, 0xfa5de2e50eb2d545),
    ([-7610, 203166, 145269], Solid, 0xb812ab782d86a725),
    ([-7462, 199202, 142435], Solid, 0xd97e511494bfdb25),
    // a river at face 5 texel 104, 22, about 744 m up: water and the bank's soil in one brick
    ([-110089, -113221, -195918], Mixed, 0x3f28ee19e7414c4d),
    // a lake at face 5 texel 119, 21: water and the shore in one brick
    ([-147150, -104700, -177547], Mixed, 0x7b01964a646bf15f),
    // caves: 370 mouths near spawn
    ([-28846, -159502, -190446], Mixed, 0x6a1638c6540a7252),
    ([-24276, -160729, -189985], Mixed, 0x259f5bd51c2a9e85),
    // Chambers, which are wide enough to be seen from further away: bricks wholly cave, at the
    // middle of two tubes over 80 m under the ground.
    ([-36943, -164540, -185079], Air, 0x6ab05ef9aa8b9b25),
    ([-36832, -164454, -185184], Air, 0x6ab05ef9aa8b9b25),
    // The Biomes mix at a border, face 0 between texels 22 and 23 (Biomes 2 and 10): from the air
    // at the ground to the strata and the deep rock under it.
    ([166544, -164813, 93911], Air, 0x6ab05ef9aa8b9b25),
    ([166519, -164789, 93897], Mixed, 0xcfd6a59a8e923971),
    ([166511, -164780, 93893], Solid, 0x40312cd046acb525),
    ([166478, -164748, 93874], Solid, 0x40312cd046acb525),
    ([166420, -164691, 93842], Solid, 0xd97e511494bfdb25),
];

/// Boxes of Voxels from the centre, a few caves' cubes each, that [`CAVES_GOLDEN`] hashes the
/// tubes of: around the mouths and chambers of the bricks above.
const CAVES_BOXES: [([f64; 3], [f64; 3]); 2] = [
    (
        [-233252.16353367758, -1278497.0175067978, -1526081.58853773],
        [-228252.16353367758, -1273497.0175067978, -1521081.58853773],
    ),
    (
        [-196690.5027145054, -1288325.0981873283, -1522375.1403654725],
        [-191690.5027145054, -1283325.0981873283, -1517375.1403654725],
    ),
];

/// The hash of the tubes of the caves that the walk makes in each of the boxes above: the tubes
/// themselves, so that a change to the walk, or to the floats under it, shows here before it
/// shows in the bricks.
const CAVES_GOLDEN: [u64; 2] = [0xa03021f1fbbf802d, 0x5c5d6558e19d8b26];

#[test]
fn golden_caves_hash() {
    let actual: Vec<u64> = CAVES_BOXES
        .iter()
        .map(|(low, high)| planet().caves_hash(*low, *high))
        .collect();
    let hex: Vec<String> = actual.iter().map(|h| format!("{h:#018x}")).collect();
    assert_eq!(actual, CAVES_GOLDEN, "actual {hex:?}");
}

/// Voxels around the ground that the region golden covers, and the ground: the cold steppe (a Meadow
/// before the choice of #293's review)
/// above, at the corner of its brick (which is within a brick of the ground).
const REGION_REACH: i32 = 80;
const REGION_GROUND: [f64; 3] = [-157036.5210348193, -1477255.3266800838, -1341197.0815653226];

/// The hash of the store that `region_around` makes there.
const REGION_HASH: u64 = 0xd475557dcde3b343;

fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::generate(SEED, WORLD_MAP_SIZE)))
}

/// The Spawn of this seed, to the bit (`f64::to_bits`): the same on every machine.
const SPAWN_BITS: [u64; 3] = [
    4695296373173630300,
    13921928290172811221,
    13921393597095946618,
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
/// in them, the sea, the sky and the interior did not. A coarse polar sea surface brick takes the
/// ice Material (#392, generator 21): on the ground merged with #394's standing Formations, the
/// polar sea's levels 4 and 8 and the Cold steppe's level 20 brick (whose box spans the polar sea's
/// surface bricks) moved; level 0 and the rest did not.
#[rustfmt::skip]
const COARSE_GOLDEN: &[(usize, [i32; 3], Kind, u64)] = &[
    // spawn
    (2, [-19630, -184657, -167650], Mixed, 0xfce243652d316ba9),
    (4, [-19630, -184657, -167650], Mixed, 0x50a96bef5ee98502),
    (6, [-19630, -184657, -167650], Mixed, 0xc68dc9ed27bedf96),
    (9, [-19630, -184657, -167650], Mixed, 0x0cbca20b6f4ebc8f),
    (12, [-19630, -184657, -167650], Mixed, 0x14df61d6b6aace7a),
    (15, [-19630, -184657, -167650], Mixed, 0x46b6e1b0a68e7e3e),
    (20, [-19630, -184657, -167650], Mixed, 0xefce645930669918),
    (24, [-19630, -184657, -167650], Air, 0x6ab05ef9aa8b9b25),
    // biome
    (2, [174461, -172648, -53047], Mixed, 0x7c7ae9f0b2e7965d),
    (4, [174461, -172648, -53047], Mixed, 0xa5092704627731e7),
    (6, [174461, -172648, -53047], Mixed, 0xc7ef44c404a148f5),
    (9, [174461, -172648, -53047], Mixed, 0x5f12bf8917683cfe),
    (12, [174461, -172648, -53047], Mixed, 0xa5ebe504ec4e7c02),
    (15, [174461, -172648, -53047], Mixed, 0xeeb337549ec68812),
    (20, [174461, -172648, -53047], Mixed, 0x1046f9337e4b25d8),
    (24, [174461, -172648, -53047], Air, 0x6ab05ef9aa8b9b25),
    // ocean
    (2, [145343, -143833, 143832], Mixed, 0xe578a9aed8d921bd),
    (4, [145343, -143833, 143832], Mixed, 0x014704b64c8bd7bd),
    (6, [145343, -143833, 143832], Mixed, 0xea9dd2c6fd31e2a5),
    (9, [145343, -143833, 143832], Mixed, 0x940da57cf5b35e01),
    (12, [145343, -143833, 143832], Mixed, 0xb41b978823400299),
    (15, [145343, -143833, 143832], Mixed, 0x16eb7db27e169853),
    (20, [145343, -143833, 143832], Mixed, 0x9172ad77c53b1453),
    (24, [145343, -143833, 143832], Air, 0x6ab05ef9aa8b9b25),
    // polar
    (2, [-7614, 203267, 145341], Mixed, 0x176a84bf99bf4f2d),
    (4, [-7614, 203267, 145341], Mixed, 0x65e445cb98b6811d),
    (6, [-7614, 203267, 145341], Mixed, 0x1bae7b438a6c62fd),
    (9, [-7614, 203267, 145341], Mixed, 0x6014d1877a4abe1d),
    (12, [-7614, 203267, 145341], Mixed, 0x5a5b63c7a9cb8cb3),
    (15, [-7614, 203267, 145341], Mixed, 0x822df2363b1966b0),
    (20, [-7614, 203267, 145341], Mixed, 0xd8cc7ee72e692bea),
    (24, [-7614, 203267, 145341], Air, 0x6ab05ef9aa8b9b25),
    // summit
    (2, [-164832, 156330, 105893], Mixed, 0xcab3011745c9bb31),
    (4, [-164832, 156330, 105893], Mixed, 0xc1140ca623a5aa57),
    (6, [-164832, 156330, 105893], Mixed, 0x3e40f2e16bd76452),
    (9, [-164832, 156330, 105893], Mixed, 0x485e011d68743945),
    (12, [-164832, 156330, 105893], Mixed, 0xd7ff28a6e6a1b68f),
    (15, [-164832, 156330, 105893], Mixed, 0x598fe1db67b1d5c6),
    (20, [-164832, 156330, 105893], Mixed, 0xd8cc7ee72e692bea),
    (24, [-164832, 156330, 105893], Air, 0x6ab05ef9aa8b9b25),
    // The core's edge at levels 2, 3 and 11: inside (core), across it (mixed) and outside (deep
    // rock), and the level 6 brick over it.
    (2, [28862, 28862, 28862], Solid, 0x02c5150a75e71525),
    (2, [28867, 28867, 28867], Mixed, 0x3ea3d7661efd6ccb),
    (3, [28867, 28867, 28867], Mixed, 0x615cb87a8c436e19),
    (2, [28872, 28872, 28872], Solid, 0xd97e511494bfdb25),
    (6, [28872, 28872, 28872], Solid, 0xd97e511494bfdb25),
    (11, [28867, 28867, 28867], Mixed, 0x9c31dfda9ca31e8a),
    // The coarse river and lake water Material (#266, levels 3 and 6): a coarse Voxel that a
    // channel crosses takes the water Material, and at up to level 9 a 5 m-wide river is over an
    // eighth of the Voxel wide (level 3 and 6 here).
    (3, [-110089, -113221, -195918], Mixed, 0xc6604fa783ec2bec),
    (6, [-110089, -113221, -195918], Mixed, 0x01c4588602068831),
    (3, [-147150, -104700, -177547], Mixed, 0xac550e681f03ef39),
    (6, [-147150, -104700, -177547], Mixed, 0x41df7624806fafa3),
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
        [1958573.0, 378991.0, 160805.0],
        [1961133.0, 381551.0, 163365.0],
    ),
    (
        [-2021968.0, 9285.0, -168397.0],
        [-2019408.0, 11845.0, -165837.0],
    ),
    (
        [874578.0, 1575823.0, -877139.0],
        [877138.0, 1578383.0, -874579.0],
    ),
    (
        [930593.0, -502728.0, -1731998.0],
        [933153.0, -500168.0, -1729438.0],
    ),
];

/// The hash of the clusters in each of the boxes above, and how many there are: the rules that
/// place them (sunlit slope, cave wall, room), the dice that shape them and the floats under all
/// of it, before they are in any brick.
const CRYSTALS_GOLDEN: [(usize, u64); 4] = [
    (3, 0x9937df26e243273a),
    (17, 0xeeb2905408a9e6e7),
    (23, 0xa8f7a4b8d5d7cdce),
    (18, 0x311fd39c047ad687),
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
    (0, [244824, 47398, 20256], 59, 0x836d12cc7f94e107),
    (1, [122412, 23699, 10128], 7, 0x81668c22466102c7),
    (2, [61206, 11849, 5064], 2, 0x048a5d0a6b8115c7),
    (3, [30603, 5924, 2532], 0, 0x15f37cfd3fb8cf39),
    (0, [-252625, 1426, -20747], 121, 0x9839d5833f1c18ac),
    (1, [-126313, 713, -10374], 40, 0x434183b656efa267),
    (2, [-63157, 356, -5187], 7, 0x3cab93d92bf7fcca),
    (3, [-31579, 178, -2594], 0, 0x6ab05ef9aa8b9b25),
    (0, [109565, 197165, -109341], 236, 0xee4a38fb77ce4885),
    (1, [54782, 98582, -54671], 43, 0x4557e6f5514027bf),
    (2, [27391, 49291, -27336], 6, 0x879033be7ba774c1),
    (3, [13695, 24645, -13668], 2, 0xdd2d443d976900a5),
    (0, [116458, -62655, -216360], 121, 0xe5d30b4a1c111343),
    (1, [58229, -31328, -108180], 19, 0x1feea08bb8f79207),
    (2, [29114, -15664, -54090], 8, 0x19827d71825470ff),
    (3, [14557, -7832, -27045], 2, 0xee27a5dfd24a1a72),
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

/// Boxes of Voxels from the centre, (low, high), whose Plants (#205) [`PLANTS_GOLDEN`] hashes bit
/// for bit, anchors, shapes and Materials: a temperate forest, a boreal forest, the snowy
/// conifers of the snowy plains, a jungle, a savanna and the riparian trees and cacti of the desert.
const PLANT_BOXES: [([f64; 3], [f64; 3]); 6] = [
    (
        [1394413.0, -1382464.0, -425651.0],
        [1396973.0, -1379904.0, -423091.0],
    ),
    (
        [950618.0, 1661574.0, 577396.0],
        [953178.0, 1664134.0, 579956.0],
    ),
    (
        [-297851.0, 1429946.0, 1415066.0],
        [-295291.0, 1432506.0, 1417626.0],
    ),
    (
        [1364269.0, -782987.0, -1241060.0],
        [1366829.0, -780427.0, -1238500.0],
    ),
    (
        [1750673.0, -86290.0, -974244.0],
        [1753233.0, -83730.0, -971684.0],
    ),
    (
        [1795538.0, 818496.0, 371046.0],
        [1798098.0, 821056.0, 373606.0],
    ),
];

/// The hash of the Plants in each of the boxes above, and how many there are: the rules that place
/// them (the lattice, the Biome's chances, the slope, the water), the dice that grow them and the
/// floats under all of it, before they are in any brick.
const PLANTS_GOLDEN: [(usize, u64); 6] = [
    (512, 0xf6b11c36d7fbb3ce),
    (225, 0xdee67b9a900af9e1),
    (57, 0xcb736478a204084f),
    (23, 0x1112f391e910f59e),
    (53, 0x42b3a8116fd83b3f),
    (489, 0xfc4d7fe5c57ef291),
];

#[test]
fn golden_plants_hash() {
    let actual: Vec<(usize, u64)> = PLANT_BOXES
        .iter()
        .map(|(low, high)| {
            (
                planet().plant_sites(*low, *high).len(),
                planet().plants_hash(*low, *high),
            )
        })
        .collect();
    let hex: Vec<String> = actual
        .iter()
        .map(|(n, h)| format!("({n}, {h:#018x})"))
        .collect();
    assert_eq!(actual, PLANTS_GOLDEN, "actual {hex:?}");
}

/// The Materials that Plants are made of (not snow): bark, wood, leaves, cactus and the four
/// leaf Materials of the kinds.
fn is_plant(material: Option<brick_store::Material>) -> bool {
    material.is_some_and(|m| matches!(m.0, 18..=20 | 24 | 67..=70))
}

/// Bricks over the tallest Plant of each box above, at levels 0, 2, 4 and 7 (all with shapes; the
/// last level with them is `MAX_LEVEL`, 8):
/// (mip level, brick, how many of its Voxels are Plant Materials, hash).
#[rustfmt::skip]
const PLANT_BRICKS: &[(usize, [i32; 3], usize, u64)] = &[
    (0, [174508, -172671, -53078], 512, 0x92fd42be60c2e468),
    (2, [43627, -43168, -13270], 512, 0xbc4098e94e7f3e04),
    (4, [10906, -10792, -3318], 303, 0x396f1abd6ee4fe89),
    (7, [1363, -1349, -415], 110, 0xcb3fc6c14255a8fe),
    (0, [118993, 207931, 72320], 512, 0x363f5865e19eb525),
    (2, [29748, 51982, 18080], 512, 0x363f5865e19eb525),
    (4, [7437, 12995, 4520], 255, 0x2f329179275a7725),
    (7, [929, 1624, 565], 25, 0x868578e9926aacec),
    (0, [-37095, 178935, 177065], 512, 0x5e356e08fdf05259),
    (2, [-9274, 44733, 44266], 512, 0x4f96fbaa76903f92),
    (4, [-2319, 11183, 11066], 202, 0x0c6febabd626f076),
    (7, [-290, 1397, 1383], 6, 0x5144f0deaf43b6c4),
    (0, [170875, -97640, -154909], 5, 0x2242151ed0017e30),
    (2, [42718, -24410, -38728], 3, 0x3dd35a2d57e749aa),
    (4, [10679, -6103, -9682], 100, 0x05da55533d63170c),
    (7, [1334, -763, -1211], 4, 0xa5674b897ec86f02),
    (0, [218967, -10520, -121753], 512, 0xe6dca3326c5b1525),
    (2, [54741, -2630, -30439], 512, 0xe6dca3326c5b1525),
    (4, [13685, -658, -7610], 481, 0xdebab38f85d13bdd),
    (7, [1710, -83, -952], 116, 0xa987d665929ce2c1),
    (0, [224691, 102471, 46503], 512, 0x363f5865e19eb525),
    (2, [56172, 25617, 11625], 512, 0x84a000f82356c405),
    (4, [14043, 6404, 2906], 510, 0xc5c739d0481df492),
    (7, [1755, 800, 363], 114, 0x1a4e8ce8772b6528),
];

#[test]
fn golden_plant_brick_hashes() {
    let mut report = String::new();
    let mut failed = false;
    for (level, coord, want_count, want_hash) in PLANT_BRICKS {
        let coord = BrickCoord(*coord);
        let brick = match level {
            0 => planet().brick(coord),
            n => planet().coarse_brick(*n, coord),
        };
        let count = (0..512usize)
            .filter(|&i| is_plant(brick.get([(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8])))
            .count();
        let hash = brick.content_hash();
        failed |= count != *want_count || hash != *want_hash;
        report += &format!(
            "({level}, {:?}) {count} Plant Voxels, actual {hash:#018x} want {want_hash:#018x}\n",
            coord.0
        );
    }
    assert!(!failed, "golden mismatch:\n{report}");
}

#[test]
#[ignore = "prints the data of the plants goldens"]
fn print_plant_goldens() {
    let planet = planet();
    let mut hashes = Vec::new();
    for (low, high) in PLANT_BOXES {
        let sites = planet.plant_sites(low, high);
        hashes.push(format!(
            "({}, {:#018x})",
            sites.len(),
            planet.plants_hash(low, high)
        ));
        let tallest = sites
            .iter()
            .max_by(|a, b| a.height.total_cmp(&b.height))
            .unwrap();
        let at = |f: f64| -> [f64; 3] {
            std::array::from_fn(|a| tallest.anchor[a] + tallest.up[a] * tallest.height * f)
        };
        for level in [0usize, 2, 4, 7] {
            let p = at(0.6);
            let mut coord = brick_store::VoxelCoord(p.map(|c| c.round() as i32)).brick();
            for _ in 0..level {
                coord = coord.parent();
            }
            let brick = if level == 0 {
                planet.brick(coord)
            } else {
                planet.coarse_brick(level, coord)
            };
            let count = (0..512usize)
                .filter(|&i| {
                    is_plant(brick.get([(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8]))
                })
                .count();
            println!(
                "    ({level}, {:?}, {count}, {:#018x}),",
                coord.0,
                brick.content_hash()
            );
        }
    }
    println!("PLANTS_GOLDEN {hashes:?}");
}

/// Boxes of Voxels from the centre, (low, high), whose ground cover (#273) [`COVER_GOLDEN`] hashes
/// bit for bit, clump by clump: the six of [`PLANT_BOXES`] (a temperate forest, a boreal forest,
/// the snowy plains, a jungle, a savanna and the desert) and, found by `print_cover_goldens`, a
/// meadow and a lush valley.
const COVER_BOXES: [([f64; 3], [f64; 3]); 8] = [
    PLANT_BOXES[0],
    PLANT_BOXES[1],
    PLANT_BOXES[2],
    PLANT_BOXES[3],
    PLANT_BOXES[4],
    PLANT_BOXES[5],
    MEADOW_BOX,
    LUSH_BOX,
];

const MEADOW_BOX: ([f64; 3], [f64; 3]) = (
    [1424559.0, -1412297.0, -152851.0],
    [1427119.0, -1409737.0, -150291.0],
);
const LUSH_BOX: ([f64; 3], [f64; 3]) = (
    [1543395.0, -1221918.0, -362842.0],
    [1545955.0, -1219358.0, -360282.0],
);

/// The hash of the clumps in each of the boxes above, and how many there are: the rules that place
/// them (the lattice, the Biome's cover, the slope and the ground's own surface), the dice that
/// grow them and the floats under all of it, before they are in any brick.
const COVER_GOLDEN: [(usize, u64); 8] = [
    (1890, 0xf5e02fe6407a5f1b),
    (328, 0xc159feaa8124a257),
    (0, 0xcbf29ce484222325),
    (576, 0x9be4f866a47677f9),
    (2119, 0x1cd3cbb3c01a8833),
    (94, 0xc4a578fa4037dc20),
    (2428, 0xe04aa638804a80c3),
    (2175, 0x39a6412cccee92bb),
];

#[test]
fn golden_cover_hash() {
    let actual: Vec<(usize, u64)> = COVER_BOXES
        .iter()
        .map(|(low, high)| {
            (
                planet().cover_sites(*low, *high).len(),
                planet().cover_hash(*low, *high),
            )
        })
        .collect();
    let hex: Vec<String> = actual
        .iter()
        .map(|(n, h)| format!("({n}, {h:#018x})"))
        .collect();
    assert_eq!(actual, COVER_GOLDEN, "actual {hex:?}");
}

/// The Materials that only ground cover is made of: the tufts, ferns, flowers, mushrooms and caps
/// (ids 71 to 79, and the pink flowers, 23).
fn is_cover(material: Option<brick_store::Material>) -> bool {
    material.is_some_and(|m| matches!(m.0, 23 | 71..=79))
}

/// Bricks over a clump of each of the boxes above, at levels 0 to 2 (the cover's levels):
/// (mip level, brick, how many of its Voxels are the cover's Materials, hash).
#[rustfmt::skip]
const COVER_BRICKS: &[(usize, [i32; 3], usize, u64)] = &[
    (0, [174461, -172657, -53038], 0, 0x8f8a81a129188cc8),
    (1, [87230, -86329, -26519], 0, 0xc402d89a3558de54),
    (2, [43615, -43165, -13260], 0, 0xe2046260e4198181),
    (0, [119002, 207895, 72212], 6, 0x0ea7e5bb6669472f),
    (1, [59501, 103947, 36106], 1, 0xa889b48dc82757c6),
    (2, [29750, 51973, 18053], 1, 0x69c321a0d1e842b7),
    (0, [170716, -97672, -154968], 72, 0x6533b273dd074fdf),
    (1, [85358, -48836, -77484], 28, 0x0c345c7939d5f9b3),
    (2, [42679, -24418, -38742], 12, 0x1707c254ce0768c0),
    (0, [218991, -10639, -121625], 31, 0xd3fb381f719d4a8a),
    (1, [109495, -5320, -60813], 9, 0xe6b0ff67c815a540),
    (2, [54747, -2660, -30407], 6, 0x6ea0a77b3438950e),
    (0, [224613, 102450, 46546], 79, 0x536a10682b67cfa4),
    (1, [112306, 51225, 23273], 17, 0xeda69af0bc24baeb),
    (2, [56153, 25612, 11636], 4, 0x9269a2494a2b72d5),
    (0, [178328, -176291, -18950], 2, 0x07a56f8c139aa299),
    (1, [89164, -88146, -9475], 0, 0x6ab05ef9aa8b9b25),
    (2, [44582, -44073, -4738], 0, 0x708353ae1f475a45),
    (0, [193068, -152605, -45199], 6, 0x2085bee21c7eca19),
    (1, [96534, -76303, -22600], 1, 0xc389d07623a445ad),
    (2, [48267, -38152, -11300], 0, 0x6fa1a006ac71a07d),
];

#[test]
fn golden_cover_brick_hashes() {
    let mut report = String::new();
    let mut failed = false;
    for (level, coord, want_count, want_hash) in COVER_BRICKS {
        let coord = BrickCoord(*coord);
        let brick = match level {
            0 => planet().brick(coord),
            n => planet().coarse_brick(*n, coord),
        };
        let count = (0..512usize)
            .filter(|&i| is_cover(brick.get([(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8])))
            .count();
        let hash = brick.content_hash();
        failed |= count != *want_count || hash != *want_hash;
        report += &format!(
            "({level}, {:?}) {count} cover Voxels, actual {hash:#018x} want {want_hash:#018x}\n",
            coord.0
        );
    }
    assert!(
        !COVER_BRICKS.is_empty() && !failed,
        "golden mismatch:\n{report}"
    );
}

#[test]
#[ignore = "prints the data of the cover goldens"]
fn print_cover_goldens() {
    let planet = planet();
    let map = planet.map();
    // The boxes of a meadow and of a lush valley: the first land texel of each that has clumps,
    // from a fifth of the way through the map's texels.
    let mut boxes = Vec::from(COVER_BOXES);
    for (k, name) in ["Meadow", "Lush valley"].into_iter().enumerate() {
        let id = planet_gen::biomes::table().find(name).unwrap();
        let mut found = Vec::new();
        for face in 0..6 {
            for j in 0..map.size() {
                for i in 0..map.size() {
                    let t = map.texel(face, i, j);
                    if t.biome == id && t.elevation > 8 {
                        found.push(map.texel_direction(face, i, j));
                    }
                }
            }
        }
        for &up in found.iter().skip(found.len() / 5).step_by(7) {
            let at = up.map(|u| u * (planet.sea_radius() + planet.ground_height(up)));
            let (low, high) = (
                at.map(|c| c.floor() - 1280.0),
                at.map(|c| c.floor() + 1280.0),
            );
            if planet.cover_sites(low, high).len() > 400 {
                println!("{name} box ({low:?}, {high:?})");
                boxes[6 + k] = (low, high);
                break;
            }
        }
    }
    let mut hashes = Vec::new();
    for (low, high) in &boxes {
        let sites = planet.cover_sites(*low, *high);
        hashes.push(format!(
            "({}, {:#018x})",
            sites.len(),
            planet.cover_hash(*low, *high)
        ));
        let Some(clump) = sites.get(sites.len() / 2) else {
            continue;
        };
        // The brick of level 0 round the middle clump with the most Voxels of cover.
        let p: [f64; 3] = std::array::from_fn(|a| clump.anchor[a] + clump.up[a] * 0.3 * 20.0);
        let base = brick_store::VoxelCoord(p.map(|c| c.round() as i32)).brick();
        let count_of = |brick: &brick_store::Brick| {
            (0..512usize)
                .filter(|&i| {
                    is_cover(brick.get([(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8]))
                })
                .count()
        };
        let mut best = (0, base);
        for (x, y, z) in (0..18).map(|k| (k % 3 - 1, k / 3 % 3 - 1, k / 9)) {
            let c = BrickCoord([base.0[0] + x, base.0[1] + y, base.0[2] + z - 1]);
            let n = count_of(&planet.brick(c));
            if n > best.0 {
                best = (n, c);
            }
        }
        for level in 0..=2usize {
            let mut coord = best.1;
            for _ in 0..level {
                coord = coord.parent();
            }
            let brick = if level == 0 {
                planet.brick(coord)
            } else {
                planet.coarse_brick(level, coord)
            };
            let count = (0..512usize)
                .filter(|&i| {
                    is_cover(brick.get([(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8]))
                })
                .count();
            println!(
                "    ({level}, {:?}, {count}, {:#018x}),",
                coord.0,
                brick.content_hash()
            );
        }
    }
    println!("COVER_GOLDEN {hashes:?}");
}
