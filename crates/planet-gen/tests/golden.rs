//! Golden hashes of generated bricks. CI runs this on Linux and Windows, debug and release,
//! and every runner checks against the values below, so all runners must agree with each other.
//!
//! If generation changes on purpose, bump `GENERATOR_VERSION`, then replace the hashes with the
//! `actual` column printed by a failing run.

use brick_store::{Brick, BrickCoord};
use planet_gen::planet::Planet;
use planet_gen::weather::{Weather, WeatherTime};
use planet_gen::world_map::{ClimateGridPlan, TEST_RADIUS, WorldMap};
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
    assert_eq!(GENERATOR_VERSION, 26);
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

/// The hash of the Province table's parsed content (`provinces::ProvinceTable::content_hash`,
/// #417): every row and every property, pinned beside `GENERATOR_VERSION` like the Biome table's.
/// It is part of the cache key too.
const PROVINCE_TABLE_HASH: u64 = 0x1a8582e12c0294d5;

#[test]
fn golden_province_table_hash() {
    let actual = planet_gen::provinces::table().content_hash();
    assert_eq!(actual, PROVINCE_TABLE_HASH, "actual {actual:#018x}");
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

const WORLD_MAP_HASH: u64 = 0x58571d0220825661;

#[test]
fn golden_world_map_hash() {
    let actual = WorldMap::generate(SEED, WORLD_MAP_SIZE).content_hash();
    assert_eq!(actual, WORLD_MAP_HASH, "actual {actual:#018x}");
}

/// The seeded Weather's own determinism hash (#320, #328): the Weather model over a fixed coarse
/// Climate grid and a fixed sample of places and times. A change to the Weather changes this and
/// not every golden.
const WEATHER_HASH: u64 = 0xce8a2c644718f099;

#[test]
fn golden_weather_hash() {
    let map = WorldMap::with_climate_plan(
        SEED,
        64,
        TEST_RADIUS,
        1,
        ClimateGridPlan::with_cells_per_face(16),
    )
    .0;
    let weather = Weather::from_map(&map);
    let dirs: Vec<[f64; 3]> = (0..32i32)
        .map(|k| {
            [
                f64::from((k * 7) % 13 - 6),
                f64::from((k * 5) % 11 - 5),
                f64::from((k * 3) % 7 - 3) + 0.5,
            ]
        })
        .collect();
    let times: Vec<WeatherTime> = (0..8u64)
        .map(|k| WeatherTime::new(3 + 2 * k, (k % 4) as f64 / 4.0 + 0.0625))
        .collect();
    let actual = weather.sample_hash(&dirs, &times);
    assert_eq!(actual, WEATHER_HASH, "actual {actual:#018x}");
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
    // spawn surface (the Spawn of #415)
    ([-19644, -184791, -167772], Air, 0x6ab05ef9aa8b9b25),
    ([-19625, -184607, -167604], Solid, 0xe0e4f56507851525),
    ([-19625, -184606, -167603], Solid, 0xe0e4f56507851525),
    ([-19624, -184603, -167601], Solid, 0xe0e4f56507851525),
    ([-19623, -184588, -167587], Solid, 0xe0e4f56507851525),
    ([-19613, -184496, -167503], Solid, 0xd97e511494bfdb25),
    ([-19574, -184127, -167168], Solid, 0xd97e511494bfdb25),
    // Meadow surface
    ([166141, -164414, 92267], Air, 0x6ab05ef9aa8b9b25),
    ([165975, -164251, 92176], Air, 0x6ab05ef9aa8b9b25),
    ([165975, -164250, 92175], Air, 0x6ab05ef9aa8b9b25),
    ([165972, -164247, 92174], Air, 0x6ab05ef9aa8b9b25),
    ([165959, -164234, 92167], Air, 0x6ab05ef9aa8b9b25),
    ([165876, -164153, 92121], Air, 0x6ab05ef9aa8b9b25),
    ([165546, -163825, 91937], Solid, 0xe0e4f56507851525),
    // Temperate forest surface
    ([177471, -175627, -25365], Air, 0x6ab05ef9aa8b9b25),
    ([177294, -175452, -25340], Solid, 0xe0e4f56507851525),
    ([177293, -175451, -25340], Solid, 0xe0e4f56507851525),
    ([177291, -175448, -25340], Solid, 0xe0e4f56507851525),
    ([177277, -175434, -25338], Solid, 0xe0e4f56507851525),
    ([177188, -175347, -25325], Solid, 0xd97e511494bfdb25),
    ([176835, -174997, -25274], Solid, 0xd97e511494bfdb25),
    // Desert dunes surface
    ([160647, -149094, -120856], Air, 0x6ab05ef9aa8b9b25),
    ([160487, -148945, -120735], Solid, 0x0dc0fd820e036725),
    ([160486, -148945, -120734], Solid, 0x0dc0fd820e036725),
    ([160484, -148943, -120732], Solid, 0x0dc0fd820e036725),
    ([160471, -148931, -120723], Solid, 0xd97e511494bfdb25),
    ([160391, -148856, -120662], Solid, 0xd97e511494bfdb25),
    ([160070, -148558, -120421], Solid, 0xd97e511494bfdb25),
    // Snowy plains surface
    ([-71857, 206482, 125358], Mixed, 0x81631a90f9948c0d),
    ([-71785, 206277, 125234], Solid, 0xd97e511494bfdb25),
    ([-71785, 206276, 125234], Solid, 0xd97e511494bfdb25),
    ([-71784, 206273, 125232], Solid, 0xd97e511494bfdb25),
    ([-71778, 206257, 125222], Solid, 0xd97e511494bfdb25),
    ([-71743, 206154, 125160], Solid, 0xd97e511494bfdb25),
    ([-71600, 205745, 124911], Solid, 0xd97e511494bfdb25),
    // Rocky mountains surface
    ([155759, -154141, 123084], Air, 0x6ab05ef9aa8b9b25),
    ([155604, -153987, 122962], Solid, 0xd97e511494bfdb25),
    ([155604, -153987, 122961], Solid, 0xd97e511494bfdb25),
    ([155601, -153984, 122959], Solid, 0xd97e511494bfdb25),
    ([155589, -153972, 122950], Solid, 0xd97e511494bfdb25),
    ([155511, -153896, 122888], Solid, 0xd97e511494bfdb25),
    ([155202, -153589, 122644], Solid, 0xd97e511494bfdb25),
    // Jungle surface
    ([176763, -101189, -146501], Solid, 0x6fa64afc62031525),
    ([176587, -101088, -146356], Solid, 0xd97e511494bfdb25),
    ([176586, -101087, -146355], Solid, 0xd97e511494bfdb25),
    ([176584, -101086, -146353], Solid, 0xd97e511494bfdb25),
    ([176569, -101078, -146341], Solid, 0xd97e511494bfdb25),
    ([176481, -101027, -146268], Solid, 0xd97e511494bfdb25),
    ([176129, -100826, -145976], Solid, 0xd97e511494bfdb25),
    // Savanna surface
    ([154837, -143702, -134403], Air, 0x6ab05ef9aa8b9b25),
    ([154682, -143559, -134268], Solid, 0x0dc0fd820e036725),
    ([154682, -143558, -134268], Solid, 0x0dc0fd820e036725),
    ([154679, -143556, -134266], Solid, 0x0dc0fd820e036725),
    ([154667, -143544, -134255], Solid, 0x0dc0fd820e036725),
    ([154590, -143472, -134188], Solid, 0xd97e511494bfdb25),
    ([154280, -143185, -133920], Solid, 0xd97e511494bfdb25),
    // Wetlands surface
    ([248891, 26457, 9322], Solid, 0x0dc0fd820e036725),
    ([248643, 26431, 9313], Solid, 0xd97e511494bfdb25),
    ([248642, 26431, 9313], Solid, 0xd97e511494bfdb25),
    ([248638, 26431, 9312], Solid, 0xd97e511494bfdb25),
    ([248618, 26428, 9312], Solid, 0xd97e511494bfdb25),
    ([248494, 26415, 9307], Solid, 0xd97e511494bfdb25),
    ([247997, 26362, 9288], Solid, 0xd97e511494bfdb25),
    // Glacial peaks surface
    ([171648, -169865, 78312], Solid, 0x40312cd046acb525),
    ([171479, -169698, 78235], Solid, 0xd97e511494bfdb25),
    ([171479, -169697, 78235], Solid, 0xd97e511494bfdb25),
    ([171476, -169694, 78234], Solid, 0xd97e511494bfdb25),
    ([171462, -169681, 78227], Solid, 0xd97e511494bfdb25),
    ([171378, -169597, 78189], Solid, 0xd97e511494bfdb25),
    ([171040, -169263, 78035], Solid, 0xd97e511494bfdb25),
    // summit surface (face 3 texel 115,84, 3 242 m)
    ([152366, -202535, 50176], Air, 0x6ab05ef9aa8b9b25),
    ([152218, -202339, 50127], Air, 0x6ab05ef9aa8b9b25),
    ([152218, -202338, 50127], Air, 0x6ab05ef9aa8b9b25),
    ([152215, -202335, 50126], Air, 0x6ab05ef9aa8b9b25),
    ([152204, -202319, 50122], Air, 0x6ab05ef9aa8b9b25),
    ([152130, -202221, 50098], Air, 0x6ab05ef9aa8b9b25),
    ([151835, -201829, 50001], Air, 0x6ab05ef9aa8b9b25),
    // steep face surface (face 3 texel 114,84, slope 1.70)
    ([147887, -201597, 49943], Air, 0x6ab05ef9aa8b9b25),
    ([147742, -201399, 49894], Air, 0x6ab05ef9aa8b9b25),
    ([147741, -201398, 49894], Air, 0x6ab05ef9aa8b9b25),
    ([147739, -201395, 49893], Air, 0x6ab05ef9aa8b9b25),
    ([147728, -201380, 49890], Air, 0x6ab05ef9aa8b9b25),
    ([147655, -201281, 49865], Air, 0x6ab05ef9aa8b9b25),
    ([147365, -200885, 49767], Solid, 0xd97e511494bfdb25),
    // ocean shallow surface (face 0 texel 5,0)
    ([150281, -148720, 133432], Air, 0x6ab05ef9aa8b9b25),
    ([150272, -148711, 133424], Solid, 0xb812ab782d86a725),
    ([150124, -148564, 133292], Solid, 0xb812ab782d86a725),
    ([149523, -147969, 132758], Solid, 0xb812ab782d86a725),
    // The deep ocean floor, 2 168 m under the sea at face 3 texel 43, 118: the sea's surface
    // with the air over it and the water under it, the water half way down, the floor where water
    // and rock are in one brick, and the deep rock under it.
    ([-47276, -190825, 154458], Air, 0x6ab05ef9aa8b9b25),
    ([-47273, -190815, 154450], Mixed, 0x101ac06aef1bf521),
    ([-47273, -190813, 154449], Solid, 0xb812ab782d86a725),
    ([-46761, -188747, 152776], Solid, 0xb812ab782d86a725),
    ([-46247, -186672, 151097], Mixed, 0x8d379f362cc94729),
    ([-46209, -186519, 150973], Solid, 0xd97e511494bfdb25),
    // A shallow coast, face 0 texel 95, 0: the land at sea level meets the sea, and the strata below it.
    ([170653, -168879, -69776], Air, 0x6ab05ef9aa8b9b25),
    ([170635, -168862, -69769], Mixed, 0x68b51ca5fc5ef66d),
    ([170632, -168859, -69768], Solid, 0x40312cd046acb525),
    // polar sea
    ([-7615, 203308, 145371], Air, 0x6ab05ef9aa8b9b25),
    ([-7614, 203266, 145341], Mixed, 0xfa5de2e50eb2d545),
    ([-7610, 203166, 145269], Solid, 0xb812ab782d86a725),
    ([-7462, 199202, 142435], Solid, 0xd97e511494bfdb25),
    // a river at face 5 texel 104, 22: water and the bank's soil in one brick
    ([178439, -165608, -56847], Solid, 0xe0e4f56507851525),
    // a lake at face 5 texel 119, 21: water and the shore in one brick
    ([181036, -171704, -23646], Solid, 0xe0e4f56507851525),
    // caves: mouths near the new Spawn and at the region site
    ([104092, -168180, -153087], Solid, 0xe0e4f56507851525),
    ([-18669, -184697, -167618], Solid, 0xe0e4f56507851525),
    // Chambers, which are wide enough to be seen from further away: bricks wholly cave, at the
    // middle of two tubes over 80 m under the ground.
    ([101545, -170506, -151309], Solid, 0xd97e511494bfdb25),
    ([101319, -170478, -151375], Solid, 0xd97e511494bfdb25),
    // The Biomes mix at a border, face 0 between texels 12 and 13 (Rocky mountains and Meadow): from the air
    // at the ground to the strata and the deep rock under it.
    ([158930, -153994, 119563], Solid, 0x40312cd046acb525),
    ([158907, -153971, 119545], Solid, 0x40312cd046acb525),
    ([158906, -153970, 119545], Solid, 0x40312cd046acb525),
    ([158904, -153968, 119543], Solid, 0x40312cd046acb525),
    ([158891, -153956, 119533], Solid, 0xd97e511494bfdb25),
    ([158812, -153879, 119474], Solid, 0xd97e511494bfdb25),
];

/// Boxes of Voxels from the centre, a few caves' cubes each, that [`CAVES_GOLDEN`] hashes the
/// tubes of: around the mouths and chambers of the bricks above.
const CAVES_BOXES: [([f64; 3], [f64; 3]); 2] = [
    (
        [830278.5252597227, -1347914.5613046696, -1227181.8792333524],
        [835278.5252597227, -1342914.5613046696, -1222181.8792333524],
    ),
    (
        [-151814.38595072104, -1480055.428530832, -1343464.010457506],
        [-146814.38595072104, -1475055.428530832, -1338464.010457506],
    ),
];

/// The hash of the tubes of the caves that the walk makes in each of the boxes above: the tubes
/// themselves, so that a change to the walk, or to the floats under it, shows here before it
/// shows in the bricks.
const CAVES_GOLDEN: [u64; 2] = [0x288676cd3d4ecfa2, 0x986c45944b5e6490];

#[test]
fn golden_caves_hash() {
    let actual: Vec<u64> = CAVES_BOXES
        .iter()
        .map(|(low, high)| planet().caves_hash(*low, *high))
        .collect();
    let hex: Vec<String> = actual.iter().map(|h| format!("{h:#018x}")).collect();
    assert_eq!(actual, CAVES_GOLDEN, "actual {hex:?}");
}

/// Voxels around the ground that the region golden covers, and the ground: the Spawn of #415 on
/// the golden seed's coarse map, which is within a brick of the ground.
const REGION_REACH: i32 = 80;
const REGION_GROUND: [f64; 3] = [
    -156993.49071320554,
    -1476850.5369445889,
    -1340829.5737946022,
];

/// The hash of the store that `region_around` makes there.
const REGION_HASH: u64 = 0xe150983721c3cfa6;

fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::generate(SEED, WORLD_MAP_SIZE)))
}

/// The Spawn of this seed, to the bit (`f64::to_bits`): the same on every machine.
const SPAWN_BITS: [u64; 3] = [
    13911287772276943364,
    13921720998968901616,
    13922572169755408716,
];

#[test]
fn golden_spawn() {
    let spawn = *planet().spawn_info();
    assert_eq!(
        spawn.step,
        planet_gen::world_map::SpawnStep::Full,
        "the golden seed's Spawn passes every rule at step 0"
    );
    let actual = spawn.point.map(f64::to_bits);
    assert_eq!(actual, SPAWN_BITS, "actual {actual:?}, {spawn:?}");
    // The search is the same at 1, 4 and all threads (ADR 0003).
    let all = machine::threads().max(8);
    for threads in [1, 4, all] {
        let map = WorldMap::with_threads(
            SEED,
            WORLD_MAP_SIZE,
            planet_gen::world_map::WORLD_RADIUS,
            threads,
        )
        .0;
        assert_eq!(map.spawn(), &spawn, "{threads} threads");
    }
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
    // spawn (#415)
    (2, [-19625, -184607, -167604], Mixed, 0xc319d6fd1c03a439),
    (4, [-19625, -184607, -167604], Mixed, 0x060ae4ee4186993d),
    (6, [-19625, -184607, -167604], Mixed, 0x5ab3eafe1f63233e),
    (9, [-19625, -184607, -167604], Mixed, 0x54359838fce86f23),
    (12, [-19625, -184607, -167604], Mixed, 0xe95fba6e3ad5cd5b),
    (15, [-19625, -184607, -167604], Mixed, 0x71ecaddfc148cee5),
    (20, [-19625, -184607, -167604], Mixed, 0xefce645930669918),
    (24, [-19625, -184607, -167604], Air, 0x6ab05ef9aa8b9b25),
    // biome
    (2, [165975, -164251, 92176], Air, 0x6ab05ef9aa8b9b25),
    (4, [165975, -164251, 92176], Air, 0x6ab05ef9aa8b9b25),
    (6, [165975, -164251, 92176], Air, 0x6ab05ef9aa8b9b25),
    (9, [165975, -164251, 92176], Air, 0x6ab05ef9aa8b9b25),
    (12, [165975, -164251, 92176], Mixed, 0xa6724f86a65c6a74),
    (15, [165975, -164251, 92176], Mixed, 0x567028b8c77fcfa1),
    (20, [165975, -164251, 92176], Mixed, 0x9172ad77c53b1453),
    (24, [165975, -164251, 92176], Air, 0x6ab05ef9aa8b9b25),
    // ocean
    (2, [150272, -148711, 133424], Mixed, 0x014704b64c8bd7bd),
    (4, [150272, -148711, 133424], Mixed, 0xb41b978823400299),
    (6, [150272, -148711, 133424], Mixed, 0x7152d800c69c4599),
    (9, [150272, -148711, 133424], Mixed, 0x07591022917e4eb9),
    (12, [150272, -148711, 133424], Mixed, 0xb1a6a98f9042c90e),
    (15, [150272, -148711, 133424], Mixed, 0x09e4b2d6d3ec2b8e),
    (20, [150272, -148711, 133424], Mixed, 0x9172ad77c53b1453),
    (24, [150272, -148711, 133424], Air, 0x6ab05ef9aa8b9b25),
    // polar
    (2, [-7614, 203267, 145341], Mixed, 0x176a84bf99bf4f2d),
    (4, [-7614, 203267, 145341], Mixed, 0x65e445cb98b6811d),
    (6, [-7614, 203267, 145341], Mixed, 0x1bae7b438a6c62fd),
    (9, [-7614, 203267, 145341], Mixed, 0x6014d1877a4abe1d),
    (12, [-7614, 203267, 145341], Mixed, 0xba3597065aa5ce78),
    (15, [-7614, 203267, 145341], Mixed, 0x308ef767bce77dc7),
    (20, [-7614, 203267, 145341], Mixed, 0xd8cc7ee72e692bea),
    (24, [-7614, 203267, 145341], Air, 0x6ab05ef9aa8b9b25),
    // summit
    (2, [152218, -202339, 50127], Air, 0x6ab05ef9aa8b9b25),
    (4, [152218, -202339, 50127], Air, 0x6ab05ef9aa8b9b25),
    (6, [152218, -202339, 50127], Air, 0x6ab05ef9aa8b9b25),
    (9, [152218, -202339, 50127], Air, 0x6ab05ef9aa8b9b25),
    (12, [152218, -202339, 50127], Mixed, 0xde693d9f2ac2e300),
    (15, [152218, -202339, 50127], Mixed, 0xaa8bc78c1f7b2bfe),
    (20, [152218, -202339, 50127], Mixed, 0x9172ad77c53b1453),
    (24, [152218, -202339, 50127], Air, 0x6ab05ef9aa8b9b25),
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
    (3, [178439, -165608, -56847], Solid, 0xe0e4f56507851525),
    (6, [178439, -165608, -56847], Mixed, 0x3bb472d6f4a66464),
    (3, [181036, -171704, -23646], Solid, 0xe0e4f56507851525),
    (6, [181036, -171704, -23646], Mixed, 0x226280295f0b6d25),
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
        [1957343.0, 378752.0, 160703.0],
        [1959903.0, 381312.0, 163263.0],
    ),
    (
        [1959150.0, 363986.0, 170885.0],
        [1961710.0, 366546.0, 173445.0],
    ),
    (
        [873534.0, 1573944.0, -876096.0],
        [876094.0, 1576504.0, -873536.0],
    ),
    (
        [924867.0, -499648.0, -1721365.0],
        [927427.0, -497088.0, -1718805.0],
    ),
];

/// The hash of the clusters in each of the boxes above, and how many there are: the rules that
/// place them (sunlit slope, cave wall, room), the dice that shape them and the floats under all
/// of it, before they are in any brick.
const CRYSTALS_GOLDEN: [(usize, u64); 4] = [
    (33, 0xeb66678162edf3cf),
    (9, 0x28871eaf46efc7e1),
    (20, 0x80e253bf37a6dbec),
    (0, 0xcbf29ce484222325),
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
    (0, [244820, 47376, 20240], 118, 0xde633dac972d6749),
    (1, [122410, 23688, 10120], 23, 0xa42a70c7a8d7acc2),
    (2, [61205, 11844, 5060], 3, 0xa95714b7238233a8),
    (3, [30602, 5922, 2530], 0, 0x1b48428fa5e964ef),
    (0, [244909, 45611, 21366], 41, 0xff97727338ee74d4),
    (1, [122454, 22805, 10683], 5, 0xd69221f2d02f7968),
    (2, [61227, 11402, 5341], 1, 0x627d6b4ad1c36308),
    (3, [30613, 5701, 2670], 1, 0x0725c9586d8d062c),
    (0, [109397, 196782, -109472], 0, 0x6ab05ef9aa8b9b25),
    (1, [54698, 98391, -54736], 0, 0x6ab05ef9aa8b9b25),
    (2, [27349, 49195, -27368], 0, 0x6ab05ef9aa8b9b25),
    (3, [13674, 24597, -13684], 0, 0x6ab05ef9aa8b9b25),
    (0, [115877, -62298, -214942], 0, 0xd97e511494bfdb25),
    (1, [57938, -31149, -107471], 0, 0xd97e511494bfdb25),
    (2, [28969, -15575, -53736], 0, 0xd97e511494bfdb25),
    (3, [14484, -7788, -26868], 0, 0xd97e511494bfdb25),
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
/// for bit, anchors, shapes and Materials: a temperate forest, two cold steppes (one on a
/// plateau), a jungle and two savannas.
const PLANT_BOXES: [([f64; 3], [f64; 3]); 6] = [
    (
        [1436608.0, -1335757.0, -417886.0],
        [1439168.0, -1333197.0, -415326.0],
    ),
    (
        [688206.0, 1458411.0, 1180234.0],
        [690766.0, 1460971.0, 1182794.0],
    ),
    (
        [-1052985.0, 1635778.0, -475592.0],
        [-1050425.0, 1638338.0, -473032.0],
    ),
    (
        [1415866.0, -740560.0, -1203485.0],
        [1418426.0, -738000.0, -1200925.0],
    ),
    (
        [1697287.0, -10162.0, -1062367.0],
        [1699847.0, -7602.0, -1059807.0],
    ),
    (
        [1955521.0, 404197.0, 137939.0],
        [1958081.0, 406757.0, 140499.0],
    ),
];

/// The hash of the Plants in each of the boxes above, and how many there are: the rules that place
/// them (the lattice, the Biome's chances, the slope, the water), the dice that grow them and the
/// floats under all of it, before they are in any brick.
const PLANTS_GOLDEN: [(usize, u64); 6] = [
    (580, 0x4f4d8a0b5d559377),
    (7, 0x70ef73d0dc2c432e),
    (277, 0x6e7655aa34894f58),
    (25, 0xcd1146dcc7125fce),
    (537, 0x7f39b17e08715a5a),
    (3, 0x896a6b999a9e297b),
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
    (0, [179906, -166759, -52123], 512, 0x2634a0aa02baa725),
    (2, [44976, -41690, -13031], 512, 0x6290c6da8c624111),
    (4, [11244, -10423, -3258], 163, 0x4c7981234ec28c5d),
    (7, [1405, -1303, -408], 149, 0xdedbe206b7eadf95),
    (0, [86072, 182605, 147719], 512, 0x6cb29503e875b033),
    (2, [21518, 45651, 36929], 483, 0x24a0ff874524a747),
    (4, [5379, 11412, 9232], 167, 0xa09369c17c789efb),
    (7, [672, 1426, 1154], 3, 0x4fae881fe68397c9),
    (0, [-131491, 204764, -59146], 512, 0x363f5865e19eb525),
    (2, [-32873, 51191, -14787], 512, 0x363f5865e19eb525),
    (4, [-8219, 12797, -3697], 274, 0x283de422dda36931),
    (7, [-1028, 1599, -463], 87, 0x1c0b8c1daecd1897),
    (0, [177126, -92361, -150428], 0, 0x6ab05ef9aa8b9b25),
    (2, [44281, -23091, -37607], 139, 0x7b262209b35e959c),
    (4, [11070, -5773, -9402], 329, 0xcc358aa16ca8775e),
    (7, [1383, -722, -1176], 130, 0xd21af1a5e296ad21),
    (0, [212441, -1222, -132550], 512, 0x363f5865e19eb525),
    (2, [53110, -306, -33138], 512, 0x363f5865e19eb525),
    (4, [13277, -77, -8285], 506, 0x9513db1063938e1e),
    (7, [1659, -10, -1036], 136, 0x59b616283fa6d299),
    (0, [244765, 50649, 17302], 0, 0x6ab05ef9aa8b9b25),
    (2, [61191, 12662, 4325], 8, 0x382ecf92932230fd),
    (4, [15297, 3165, 1081], 14, 0x2a8c7a6ab195ccf2),
    (7, [1912, 395, 135], 6, 0x9dbd780d6712aee0),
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
/// bit for bit, clump by clump: the six of [`PLANT_BOXES`] (a temperate forest, two cold steppes,
/// a jungle and two savannas) and, found by `print_cover_goldens`, a meadow and a lush valley.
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
    [-1409380.0, -1195811.0, -783281.0],
    [-1406820.0, -1193251.0, -780721.0],
);
const LUSH_BOX: ([f64; 3], [f64; 3]) = (
    [1749553.0, 971061.0, 83675.0],
    [1752113.0, 973621.0, 86235.0],
);

/// The hash of the clumps in each of the boxes above, and how many there are: the rules that place
/// them (the lattice, the Biome's cover, the slope and the ground's own surface), the dice that
/// grow them and the floats under all of it, before they are in any brick.
const COVER_GOLDEN: [(usize, u64); 8] = [
    (1962, 0x3c67d0a27d4c7325),
    (1342, 0x8fb6dc77e676baf5),
    (1200, 0xe9c4f9c276648b1c),
    (491, 0x0eb3231393a27a22),
    (2167, 0xa9399eddf1d0cd43),
    (1876, 0xe4707c9b9d92ec17),
    (2220, 0xe37f9a2cc4c84edd),
    (1857, 0xe4fac48eb055c910),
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
    (0, [179722, -166887, -52083], 11, 0x94b98174416479ad),
    (1, [89861, -83444, -26042], 2, 0x6856c32384804371),
    (2, [44930, -41722, -13021], 2, 0xe33fde4acbe0de50),
    (0, [86127, 182523, 147708], 17, 0x0d696300f66fefbc),
    (1, [43063, 91261, 73854], 4, 0xc88aaef286df3e55),
    (2, [21531, 45630, 36927], 4, 0x43f4bd2e13c00be7),
    (0, [-131562, 204612, -59289], 32, 0x5760f9301909e6e7),
    (1, [-65781, 102306, -29645], 3, 0xd680df89b6169dee),
    (2, [-32891, 51153, -14823], 1, 0x3542ccc5724233c0),
    (0, [177076, -92350, -150400], 10, 0xefd23694caaf3a7b),
    (1, [88538, -46175, -75200], 1, 0x4eb06d4e5f61badd),
    (2, [44269, -23088, -37600], 1, 0x856511ef57568aaa),
    (0, [212345, -1169, -132629], 13, 0x717b3e98a06b68e2),
    (1, [106172, -585, -66315], 1, 0xbac4ad6c720e8d8c),
    (2, [53086, -293, -33158], 0, 0x407d33f8c9d2a452),
    (0, [244749, 50597, 17413], 20, 0xdc3c20dacc4bd1eb),
    (1, [122374, 25298, 8706], 3, 0x60c26e2dcfbbadb0),
    (2, [61187, 12649, 4353], 7, 0x6f267bfb4880cdc5),
    (0, [-176008, -149317, -97759], 40, 0xbf0a5d3a467470c5),
    (1, [-88004, -74659, -48880], 12, 0x67ef9b4348d00755),
    (2, [-44002, -37330, -24440], 5, 0x6358b3ed293aa2fb),
    (0, [218858, 121536, 10620], 30, 0x7befd2813528ac1d),
    (1, [109429, 60768, 5310], 8, 0xead224134c78e469),
    (2, [54714, 30384, 2655], 4, 0x0153391fb5a55c85),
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
