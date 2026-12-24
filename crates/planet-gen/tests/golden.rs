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
    assert_eq!(GENERATOR_VERSION, 27);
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

const WORLD_MAP_HASH: u64 = 0x2cd3d6867f75b34f;

#[test]
fn golden_world_map_hash() {
    let actual = WorldMap::generate(SEED, WORLD_MAP_SIZE).content_hash();
    assert_eq!(actual, WORLD_MAP_HASH, "actual {actual:#018x}");
}

/// The seeded Weather's own determinism hash (#320, #328): the Weather model over a fixed coarse
/// Climate grid and a fixed sample of places and times. A change to the Weather changes this and
/// not every golden.
const WEATHER_HASH: u64 = 0x1275_7c70_2eb5_2a0a;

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
    ([-19625, -184607, -167604], Mixed, 0x765f6563c06413a5),
    ([-19625, -184606, -167603], Mixed, 0xb1710ad7bfcd3ef8),
    ([-19624, -184603, -167601], Solid, 0xb3c594f58463b525),
    ([-19623, -184588, -167587], Solid, 0x6fa64afc62031525),
    ([-19613, -184496, -167503], Solid, 0xd97e511494bfdb25),
    ([-19574, -184127, -167168], Solid, 0xd97e511494bfdb25),
    // Meadow surface
    ([166141, -164414, 92267], Air, 0x6ab05ef9aa8b9b25),
    ([165975, -164251, 92176], Mixed, 0x856a9f5ccac7e0ed),
    ([165975, -164250, 92175], Mixed, 0xe6e0b98d8863d208),
    ([165972, -164247, 92174], Solid, 0xb3c594f58463b525),
    ([165959, -164234, 92167], Solid, 0x6fa64afc62031525),
    ([165876, -164153, 92121], Solid, 0xd97e511494bfdb25),
    ([165546, -163825, 91937], Solid, 0xd97e511494bfdb25),
    // Temperate forest surface
    ([177471, -175627, -25365], Air, 0x6ab05ef9aa8b9b25),
    ([177294, -175452, -25340], Mixed, 0x924d9a5220023f71),
    ([177293, -175451, -25340], Mixed, 0xeee8588f2e9a6ab1),
    ([177291, -175448, -25340], Solid, 0xb3c594f58463b525),
    ([177277, -175434, -25338], Solid, 0x6fa64afc62031525),
    ([177188, -175347, -25325], Solid, 0xd97e511494bfdb25),
    ([176835, -174997, -25274], Solid, 0xd97e511494bfdb25),
    // Desert dunes surface
    ([160647, -149094, -120856], Air, 0x6ab05ef9aa8b9b25),
    ([160487, -148945, -120735], Mixed, 0xb92750611dc5ab0e),
    ([160486, -148945, -120734], Solid, 0x8be0c40c241ab525),
    ([160484, -148943, -120732], Solid, 0x0dc0fd820e036725),
    ([160471, -148931, -120723], Solid, 0x0dc0fd820e036725),
    ([160391, -148856, -120662], Solid, 0xd97e511494bfdb25),
    ([160070, -148558, -120421], Solid, 0xd97e511494bfdb25),
    // Snowy plains surface
    ([-71857, 206482, 125358], Air, 0x6ab05ef9aa8b9b25),
    ([-71785, 206277, 125234], Mixed, 0x8119db0de874d91f),
    ([-71785, 206276, 125234], Mixed, 0x7352384377126482),
    ([-71784, 206273, 125232], Solid, 0xceeb28d52e1fe325),
    ([-71778, 206257, 125222], Mixed, 0x7ce3906c81c21029),
    ([-71743, 206154, 125160], Solid, 0xd97e511494bfdb25),
    ([-71600, 205745, 124911], Solid, 0xd97e511494bfdb25),
    // Rocky mountains surface
    ([155759, -154141, 123084], Air, 0x6ab05ef9aa8b9b25),
    ([155604, -153987, 122962], Mixed, 0xfb642f7ea27ddf8d),
    ([155604, -153987, 122961], Mixed, 0x31eef1e629f31bf9),
    ([155601, -153984, 122959], Mixed, 0x18a72ef4cac5cfed),
    ([155589, -153972, 122950], Solid, 0x40312cd046acb525),
    ([155511, -153896, 122888], Solid, 0xd97e511494bfdb25),
    ([155202, -153589, 122644], Solid, 0xd97e511494bfdb25),
    // Jungle surface
    ([176763, -101189, -146501], Air, 0x6ab05ef9aa8b9b25),
    ([176587, -101088, -146356], Mixed, 0xcde75494d0611632),
    ([176586, -101087, -146355], Solid, 0xe0e4f56507851525),
    ([176584, -101086, -146353], Solid, 0xe0e4f56507851525),
    ([176569, -101078, -146341], Solid, 0x6fa64afc62031525),
    ([176481, -101027, -146268], Solid, 0xd97e511494bfdb25),
    ([176129, -100826, -145976], Solid, 0xd97e511494bfdb25),
    // Savanna surface
    ([154837, -143702, -134403], Air, 0x6ab05ef9aa8b9b25),
    ([154682, -143559, -134268], Mixed, 0xd6d97fa2d2e3a32b),
    ([154682, -143558, -134268], Mixed, 0xfb54aaf259bd384b),
    ([154679, -143556, -134266], Solid, 0xb3c594f58463b525),
    ([154667, -143544, -134255], Mixed, 0x95fb3195178749bc),
    ([154590, -143472, -134188], Solid, 0xd97e511494bfdb25),
    ([154280, -143185, -133920], Solid, 0xd97e511494bfdb25),
    // Wetlands surface
    ([248891, 26457, 9322], Air, 0x6ab05ef9aa8b9b25),
    ([248643, 26431, 9313], Mixed, 0xfc465b7df03b8ab9),
    ([248642, 26431, 9313], Mixed, 0x336cca85b13a8cf8),
    ([248638, 26431, 9312], Solid, 0xdeb0ab5578eb6725),
    ([248618, 26428, 9312], Solid, 0x6fa64afc62031525),
    ([248494, 26415, 9307], Solid, 0xd97e511494bfdb25),
    ([247997, 26362, 9288], Solid, 0xd97e511494bfdb25),
    // Glacial peaks surface
    ([171648, -169865, 78312], Air, 0x6ab05ef9aa8b9b25),
    ([171479, -169698, 78235], Mixed, 0x983d6881579408af),
    ([171479, -169697, 78235], Mixed, 0x5c8c9bd9014ece6f),
    ([171476, -169694, 78234], Solid, 0xceeb28d52e1fe325),
    ([171462, -169681, 78227], Mixed, 0x017f5cf44095f35f),
    ([171378, -169597, 78189], Solid, 0xd97e511494bfdb25),
    ([171040, -169263, 78035], Solid, 0xd97e511494bfdb25),
    // summit surface (face 3 texel 115,84, 3 242 m)
    ([152366, -202535, 50176], Air, 0x6ab05ef9aa8b9b25),
    ([152218, -202339, 50127], Mixed, 0x20baa0e00e679ee0),
    ([152218, -202338, 50127], Mixed, 0xd6ea3897ff4ad093),
    ([152215, -202335, 50126], Solid, 0x40312cd046acb525),
    ([152204, -202319, 50122], Mixed, 0x1f0ca174b8d5a1ab),
    ([152130, -202221, 50098], Solid, 0xd97e511494bfdb25),
    ([151835, -201829, 50001], Solid, 0xd97e511494bfdb25),
    // steep face surface (face 3 texel 114,84, slope 1.70)
    ([147887, -201597, 49943], Air, 0x6ab05ef9aa8b9b25),
    ([147742, -201399, 49894], Mixed, 0x882725cf4ae74e18),
    ([147741, -201398, 49894], Mixed, 0x76f43a0be748f159),
    ([147739, -201395, 49893], Solid, 0x40312cd046acb525),
    ([147728, -201380, 49890], Mixed, 0x904a9e2caad6ca79),
    ([147655, -201281, 49865], Solid, 0xd97e511494bfdb25),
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
    ([-46247, -186672, 151097], Mixed, 0xe4539070610121fe),
    ([-46209, -186519, 150973], Solid, 0xd97e511494bfdb25),
    // A shallow coast, face 0 texel 95, 0: the land at sea level meets the sea, and the strata below it.
    ([170653, -168879, -69776], Air, 0x6ab05ef9aa8b9b25),
    ([170635, -168862, -69769], Mixed, 0x55c9100346800c92),
    ([170632, -168859, -69768], Solid, 0x40312cd046acb525),
    // polar sea
    ([-7615, 203308, 145371], Air, 0x6ab05ef9aa8b9b25),
    ([-7614, 203266, 145341], Mixed, 0xfa5de2e50eb2d545),
    ([-7610, 203166, 145269], Solid, 0xb812ab782d86a725),
    ([-7462, 199202, 142435], Solid, 0xd97e511494bfdb25),
    // a river at face 5 texel 104, 22: water and the bank's soil in one brick
    ([178439, -165608, -56847], Mixed, 0xeccc0be78f612825),
    // a lake at face 5 texel 119, 21: water and the shore in one brick
    ([181036, -171704, -23646], Mixed, 0x6d4530a8b4ad245d),
    // caves: mouths near the new Spawn and at the region site
    ([104092, -168180, -153087], Mixed, 0x53782859db7479cd),
    ([-18669, -184697, -167618], Mixed, 0xcc5caa7c8010bb6d),
    // Chambers, which are wide enough to be seen from further away: bricks wholly cave, at the
    // middle of two tubes over 80 m under the ground.
    ([101545, -170506, -151309], Air, 0x6ab05ef9aa8b9b25),
    ([101319, -170478, -151375], Air, 0x6ab05ef9aa8b9b25),
    // The Biomes mix at a border, face 0 between texels 12 and 13 (Rocky mountains and Meadow): from the air
    // at the ground to the strata and the deep rock under it.
    ([158930, -153994, 119563], Air, 0x6ab05ef9aa8b9b25),
    ([158907, -153971, 119545], Mixed, 0xd9727f1445771931),
    ([158906, -153970, 119545], Mixed, 0xe2f626671908e1c1),
    ([158904, -153968, 119543], Mixed, 0x64054ae7166ce525),
    ([158891, -153956, 119533], Solid, 0x40312cd046acb525),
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
const CAVES_GOLDEN: [u64; 2] = [0xcd6c8259899423b7, 0x986c45944b5e6490];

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
const REGION_HASH: u64 = 0xa6656d59eb6558e7;

fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::generate(SEED, WORLD_MAP_SIZE)))
}

/// The Spawn of this seed, to the bit (`f64::to_bits`): the same on every machine.
const SPAWN_BITS: [u64; 3] = [
    13908006304959105932,
    13922465873332089689,
    13921881667743790075,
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
    (2, [-19625, -184607, -167604], Mixed, 0xb1903459bbe70c7a),
    (4, [-19625, -184607, -167604], Mixed, 0x9e52fd3a2cd4c551),
    (6, [-19625, -184607, -167604], Mixed, 0xef07403eda82482c),
    (9, [-19625, -184607, -167604], Mixed, 0x12ba45a25cdaa5b1),
    (12, [-19625, -184607, -167604], Mixed, 0x7bf94eebde94b0a7),
    (15, [-19625, -184607, -167604], Mixed, 0x1e840f5a5aceaf2c),
    (20, [-19625, -184607, -167604], Mixed, 0xefce645930669918),
    (24, [-19625, -184607, -167604], Air, 0x6ab05ef9aa8b9b25),
    // biome
    (2, [165975, -164251, 92176], Mixed, 0xc1299f5d87d4d5af),
    (4, [165975, -164251, 92176], Mixed, 0x83d5f323c7ae3928),
    (6, [165975, -164251, 92176], Mixed, 0x054b807e81db8073),
    (9, [165975, -164251, 92176], Mixed, 0xf6f0bb8c0a01272a),
    (12, [165975, -164251, 92176], Mixed, 0xaa5d0cfd5a4611f4),
    (15, [165975, -164251, 92176], Mixed, 0x254c2936a184a033),
    (20, [165975, -164251, 92176], Mixed, 0x9172ad77c53b1453),
    (24, [165975, -164251, 92176], Air, 0x6ab05ef9aa8b9b25),
    // ocean
    (2, [150272, -148711, 133424], Mixed, 0x014704b64c8bd7bd),
    (4, [150272, -148711, 133424], Mixed, 0xb41b978823400299),
    (6, [150272, -148711, 133424], Mixed, 0x7152d800c69c4599),
    (9, [150272, -148711, 133424], Mixed, 0x07591022917e4eb9),
    (12, [150272, -148711, 133424], Mixed, 0xc9490b91e39bd757),
    (15, [150272, -148711, 133424], Mixed, 0x48b073288515e3c7),
    (20, [150272, -148711, 133424], Mixed, 0x9172ad77c53b1453),
    (24, [150272, -148711, 133424], Air, 0x6ab05ef9aa8b9b25),
    // polar
    (2, [-7614, 203267, 145341], Mixed, 0x176a84bf99bf4f2d),
    (4, [-7614, 203267, 145341], Mixed, 0x65e445cb98b6811d),
    (6, [-7614, 203267, 145341], Mixed, 0x1bae7b438a6c62fd),
    (9, [-7614, 203267, 145341], Mixed, 0x6014d1877a4abe1d),
    (12, [-7614, 203267, 145341], Mixed, 0x70225d233e47fd36),
    (15, [-7614, 203267, 145341], Mixed, 0x950d177d41a3f6f8),
    (20, [-7614, 203267, 145341], Mixed, 0xd8cc7ee72e692bea),
    (24, [-7614, 203267, 145341], Air, 0x6ab05ef9aa8b9b25),
    // summit
    (2, [152218, -202339, 50127], Mixed, 0x31dc1d6e13ce1a0f),
    (4, [152218, -202339, 50127], Mixed, 0x1a4aab408ab3b18f),
    (6, [152218, -202339, 50127], Mixed, 0x78126b4034a0b6cf),
    (9, [152218, -202339, 50127], Mixed, 0x841d6760088ff523),
    (12, [152218, -202339, 50127], Mixed, 0xa7a40e87df03f0ec),
    (15, [152218, -202339, 50127], Mixed, 0x7bfebd46434e8917),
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
    (3, [178439, -165608, -56847], Mixed, 0xcb5da4de14f62be2),
    (6, [178439, -165608, -56847], Mixed, 0x1729272f745edef3),
    (3, [181036, -171704, -23646], Mixed, 0x2afd521c6623277e),
    (6, [181036, -171704, -23646], Mixed, 0xf82ba7c4f39a818e),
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
    (26, 0xa9f0c03ee85a3601),
    (9, 0x28871eaf46efc7e1),
    (14, 0x4fb0dcb7333c6a16),
    (5, 0xba61cee32f59bf6e),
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
    (1, [122410, 23688, 10120], 23, 0x7d97a9abae0bc1d6),
    (2, [61205, 11844, 5060], 3, 0x745e61190c5408d4),
    (3, [30602, 5922, 2530], 0, 0x83e208a7db18c82d),
    (0, [244909, 45611, 21366], 41, 0xff97727338ee74d4),
    (1, [122454, 22805, 10683], 5, 0xd69221f2d02f7968),
    (2, [61227, 11402, 5341], 1, 0x627d6b4ad1c36308),
    (3, [30613, 5701, 2670], 1, 0x0725c9586d8d062c),
    (0, [109397, 196782, -109472], 356, 0xd9149486bfdfe4ef),
    (1, [54698, 98391, -54736], 90, 0xca0e8837112f03e2),
    (2, [27349, 49195, -27368], 24, 0xacda79c578a40625),
    (3, [13674, 24597, -13684], 3, 0xfee6760b57d33559),
    (0, [115877, -62298, -214942], 161, 0x0bb6228efb0e8b0a),
    (1, [57938, -31149, -107471], 79, 0xb76b835f824e5318),
    (2, [28969, -15575, -53736], 12, 0x29b803a9e06842b3),
    (3, [14484, -7788, -26868], 1, 0xa03a4b1fdf77bb2d),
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
        [1391721.0, -1379801.0, -424833.0],
        [1394281.0, -1377241.0, -422273.0],
    ),
    (
        [950298.0, 1661015.0, 577201.0],
        [952858.0, 1663575.0, 579761.0],
    ),
    (
        [-295641.0, 1419280.0, 1404511.0],
        [-293081.0, 1421840.0, 1407071.0],
    ),
    (
        [1363266.0, -782414.0, -1240151.0],
        [1365826.0, -779854.0, -1237591.0],
    ),
    (
        [1748436.0, -86182.0, -973003.0],
        [1750996.0, -83622.0, -970443.0],
    ),
    (
        [1791774.0, 816779.0, 370266.0],
        [1794334.0, 819339.0, 372826.0],
    ),
];

/// The hash of the Plants in each of the boxes above, and how many there are: the rules that place
/// them (the lattice, the Biome's chances, the slope, the water), the dice that grow them and the
/// floats under all of it, before they are in any brick. The limb round of #403
/// changed every tree of the four crown kinds' shapes (3D golden-angle limbs and three habits,
/// tip-only clusters carved on a 1 m lattice with bites, level-aware masses and envelopes, conifer
/// whorls with per-tier notches, per-tree shades and scale, packed `Prim` coordinates), so these
/// six hashes and the plant bricks below moved on purpose (and the brick coordinates with them,
/// from print_plant_goldens); the cover voxels did not change, though `cover_hash` moved because
/// it hashes the packed prims' bands and `f32` local coordinates. Its holes round then cut small
/// holes and ragged outlines into the clusters and needle pads in place of the bites, and shrank
/// the solid coarse leaf shapes, so the six hashes, the plant bricks and the region moved again.
/// Its last round put the clusters at the limbs' ends only, varied and joined, gave the savanna
/// its umbrella and drew a conifer's far tiers wider, so they moved once more, with the level-6
/// coarse brick at the Spawn (the cover did not). The round also stands the trees denser than
/// before (`Kind::pack` raises their chances 1.35 to 2.7 times), so the counts here are not those
/// of before it.
const PLANTS_GOLDEN: [(usize, u64); 6] = [
    (825, 0x3b9a1bee7d145613),
    (186, 0x94c5cb538f925de8),
    (7, 0xeb1f3359a507da34),
    (281, 0xdbf8b4ca7221e147),
    (83, 0x88d46d160092b524),
    (791, 0x0fb0ca5d13826716),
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

/// The Materials that Plants are made of (not snow): bark, wood, leaves, cactus and the seven
/// leaf Materials of the kinds.
fn is_plant(material: Option<brick_store::Material>) -> bool {
    material.is_some_and(|m| matches!(m.0, 18..=20 | 24 | 67..=70 | 80..=82))
}

/// Bricks over the tallest Plant of each box above, at levels 0, 2, 4 and 7 (all with shapes; the
/// last level with them is `MAX_LEVEL`, 8):
/// (mip level, brick, how many of its Voxels are Plant Materials, hash).
#[rustfmt::skip]
const PLANT_BRICKS: &[(usize, [i32; 3], usize, u64)] = &[
    (0, [174197, -172259, -53067], 468, 0x7c4e2048eeb50297),
    (2, [43549, -43065, -13267], 54, 0x9c797ebb1dc90a3d),
    (4, [10887, -10767, -3317], 32, 0xf8396d8f9fd23d73),
    (7, [1360, -1346, -415], 95, 0x0d09797225b1365a),
    (0, [118999, 207848, 72230], 27, 0x67154a4dcb9fe13e),
    (2, [29749, 51962, 18057], 39, 0x81a729d2fb2c5be0),
    (4, [7437, 12990, 4514], 58, 0x8a75a2e7f1b099a1),
    (7, [929, 1623, 564], 73, 0x5ce3ad95f6440ec4),
    (0, [-36769, 177559, 175790], 484, 0xaafdc97968a99fe1),
    (2, [-9193, 44389, 43947], 104, 0x0bfe8bef1fd90283),
    (4, [-2299, 11097, 10986], 22, 0x9a2271c6d88e3f4c),
    (7, [-287, 1386, 1373], 6, 0xcee447f13cd9b3d8),
    (0, [170650, -97750, -154775], 362, 0x6cf876814e5bf89d),
    (2, [42671, -24443, -38702], 28, 0xf3151f5ecf359c1b),
    (4, [10667, -6111, -9676], 12, 0x898f3eb706734299),
    (7, [1333, -764, -1210], 140, 0x195ed36331548e1a),
    (0, [218661, -10484, -121632], 133, 0x476d79d169dd091f),
    (2, [54669, -2622, -30411], 18, 0xb201b9df81ffa00b),
    (4, [13667, -656, -7603], 54, 0x1fb1fe59b5749272),
    (7, [1708, -82, -951], 86, 0x902586e53b846dd0),
    (0, [224209, 102299, 46298], 14, 0x8eee62abc45783e5),
    (2, [56054, 25575, 11574], 5, 0xceadf4cc4adadcac),
    (4, [14013, 6393, 2893], 63, 0xc927836d21be38f2),
    (7, [1751, 799, 361], 123, 0xa27399969b2b9280),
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
        let mut tallest: Vec<_> = sites.iter().collect();
        tallest.sort_by(|a, b| b.height.total_cmp(&a.height));
        for level in [0usize, 2, 4, 7] {
            // The highest of these heights up the tallest Plant whose brick holds some of it. A
            // thin crown can fill no Voxel of a coarse level, so the next tallest stands in.
            let (coord, brick, count) = tallest
                .iter()
                .flat_map(|site| [0.6, 0.5, 0.4, 0.3, 0.2, 0.1, 0.02].map(|f| (site, f)))
                .map(|(site, f)| {
                    let p: [f64; 3] =
                        std::array::from_fn(|a| site.anchor[a] + site.up[a] * site.height * f);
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
                    (coord, brick, count)
                })
                .find(|&(_, _, count)| count > 0)
                .expect("a brick of the Plant");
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
    [1420967.0, -1408743.0, -152470.0],
    [1423527.0, -1406183.0, -149910.0],
);
const LUSH_BOX: ([f64; 3], [f64; 3]) = (
    [1542847.0, -1221486.0, -362714.0],
    [1545407.0, -1218926.0, -360154.0],
);

/// The hash of the clumps in each of the boxes above, and how many there are: the rules that place
/// them (the lattice, the Biome's cover, the slope and the ground's own surface), the dice that
/// grow them and the floats under all of it, before they are in any brick (#403: packed
/// `Prim` local coordinates and level bands).
const COVER_GOLDEN: [(usize, u64); 8] = [
    (2179, 0x2d53a22b4bbda02b),
    (65, 0x6dbd8a37275dcf44),
    (1109, 0xa500f3b7360cf0ae),
    (2061, 0x3ae82dade195c7e7),
    (2132, 0xe12a905e5706f829),
    (2183, 0x2e4ca1da3d77df6d),
    (2348, 0xdff4822714f65fcd),
    (2237, 0xc5dfd9d1a4d94e5d),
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
    (0, [174032, -172419, -52939], 15, 0xec5ee470283d3e75),
    (1, [87016, -86210, -26470], 3, 0x9bff153edc9ccebe),
    (2, [43508, -43105, -13235], 9, 0x6f939a4c8e85f12f),
    (0, [118888, 207875, 72166], 13, 0x2f91079dcd091bfe),
    (1, [59444, 103937, 36083], 3, 0x4b92a4fce37c5828),
    (2, [29722, 51968, 18041], 2, 0x17d0b0d7795eba12),
    (0, [-36788, 177588, 175680], 25, 0xb59560ff02d4a328),
    (1, [-18394, 88794, 87840], 5, 0xe24896d6c0d710be),
    (2, [-9197, 44397, 43920], 1, 0x8ac7f42297a72682),
    (0, [170567, -97727, -154861], 24, 0x23fa951b9fb0c0cc),
    (1, [85283, -48864, -77431], 14, 0xcdcc1f67747dd7f4),
    (2, [42641, -24432, -38716], 12, 0xa965c17ca005110c),
    (0, [218701, -10469, -121485], 35, 0x11af50192c5adc9c),
    (1, [109350, -5235, -60743], 10, 0x6d8dae95c64daf13),
    (2, [54675, -2618, -30372], 3, 0x5a735d206bd4a392),
    (0, [224138, 102251, 46439], 13, 0x3408c9170cad07a8),
    (1, [112069, 51125, 23219], 7, 0x6df44f6ca3e85c88),
    (2, [56034, 25562, 11609], 0, 0xa459b86467ea8549),
    (0, [177796, -175920, -18906], 42, 0xd441490aae12f869),
    (1, [88898, -87960, -9453], 14, 0xad8a1826a1fd0645),
    (2, [44449, -43980, -4727], 4, 0x36f0ac745d873cd9),
    (0, [193022, -152522, -45172], 10, 0x80f04ad9a79dabd5),
    (1, [96511, -76261, -22586], 4, 0x59efad26364c5f16),
    (2, [48255, -38131, -11293], 1, 0x5395e36aa0928b60),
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
