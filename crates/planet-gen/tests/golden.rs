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
    assert_eq!(GENERATOR_VERSION, 25);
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

const WORLD_MAP_HASH: u64 = 0xdfab4cf80f463a38;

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
    // Cold steppe (it was a Meadow before the choice of #293's review), from the sky down: air, the ground, the strata and the boundaries between
    // them, and deep rock.
    ([314847, 603539, -420448], Air, 0x6ab05ef9aa8b9b25),
    ([314837, 603520, -420435], Mixed, 0xc36c1cca05465c87),
    ([314836, 603519, -420434], Solid, 0xb3c594f58463b525),
    ([314834, 603516, -420432], Solid, 0x4a6835539d1e5b25),
    ([314830, 603508, -420426], Solid, 0x4a6835539d1e5b25),
    ([314822, 603492, -420415], Solid, 0x4d3463ca4f10d325),
    ([314802, 603455, -420389], Solid, 0x0dc0fd820e036725),
    ([314782, 603416, -420362], Solid, 0xd97e511494bfdb25),
    // The other Biomes of the Biome table (#293): Desert dunes (sand over sandstone over
    // limestone over shale), Snowy plains (snow over ice over gravel over shale over granite) and
    // Rocky mountains (gravel and soil over granite), each from the air down to the layers.
    ([-611056, 102750, 506440], Air, 0x6ab05ef9aa8b9b25),
    ([-611036, 102746, 506424], Mixed, 0x5fbddfe0569dbad4),
    ([-611033, 102746, 506421], Solid, 0x0dc0fd820e036725),
    ([-611008, 102742, 506401], Solid, 0xe0e4f56507851525),
    ([-610971, 102735, 506370], Solid, 0x0dc0fd820e036725),
    ([-84701, -796789, 56688], Mixed, 0x90be059b34f1681a),
    ([-84701, -796785, 56688], Air, 0x6ab05ef9aa8b9b25),
    ([-84700, -796774, 56687], Mixed, 0x3aa54da908c28d10),
    ([-84698, -796753, 56686], Solid, 0x4a6835539d1e5b25),
    ([-84692, -796705, 56682], Solid, 0x4d3463ca4f10d325),
    ([-457755, -343342, -565529], Solid, 0x40312cd046acb525),
    ([-457752, -343340, -565526], Solid, 0x40312cd046acb525),
    ([-457746, -343336, -565518], Solid, 0x40312cd046acb525),
    // The ocean: the sea's surface with the air over it and the water under it, and the sea
    // floor of the deep sea with the water over it and the rock under it, and a shallow coast.
    ([-704587, 367559, -91987], Air, 0x6ab05ef9aa8b9b25),
    ([-704585, 367558, -91987], Mixed, 0x4b2abd37122e9bfd),
    ([-704584, 367558, -91987], Solid, 0xb812ab782d86a725),
    ([-704579, 367555, -91986], Solid, 0xb812ab782d86a725),
    ([-566420, 394587, -394588], Solid, 0xb812ab782d86a725),
    ([-566416, 394584, -394585], Solid, 0xb812ab782d86a725),
    ([-566407, 394578, -394579], Solid, 0x4d3463ca4f10d325),
    ([-472297, 597676, -244375], Mixed, 0x37ddefa86e1075a5),
    ([-472294, 597671, -244373], Solid, 0xb812ab782d86a725),
    ([-472213, 597569, -244331], Solid, 0xe0e4f56507851525),
    ([-472213, 597569, -244332], Solid, 0xe0e4f56507851525),
    ([-472187, 597535, -244318], Solid, 0x0dc0fd820e036725),
    // A polar sea, from the air above to the water below: the air, the surface, which is ice
    // and water in one brick, and the water; and its floor.
    ([-29909, 798525, -38747], Air, 0x6ab05ef9aa8b9b25),
    ([-29908, 798501, -38746], Mixed, 0x859ee3fc07485fa5),
    ([-29908, 798499, -38746], Mixed, 0xbe531829c82eb525),
    ([-29908, 798495, -38746], Solid, 0xb812ab782d86a725),
    ([-29633, 791148, -38389], Solid, 0x6fa64afc62031525),
    ([-29633, 791147, -38389], Solid, 0x6fa64afc62031525),
    // Caves (#46), at the first mouth of the caves of each of two boxes of the map (the
    // desert dunes and the glacial peaks, which were the arid peaks before the choice of #293's
    // review): the sky above a mouth, the mouth, a brick of ground
    // over the cave, and the strata below, which the caves did not change.
    ([160335, 221078, -751993], Air, 0x6ab05ef9aa8b9b25),
    ([160329, 221069, -751964], Air, 0x6ab05ef9aa8b9b25),
    ([160329, 221069, -751965], Air, 0x6ab05ef9aa8b9b25),
    ([160328, 221068, -751960], Mixed, 0x0e7a0ffdd629aebd),
    ([160327, 221066, -751955], Solid, 0x0dc0fd820e036725),
    ([160321, 221058, -751927], Solid, 0xe0e4f56507851525),
    ([-321782, 566962, -467277], Solid, 0xd97e511494bfdb25),
    ([-321774, 566948, -467265], Solid, 0xd97e511494bfdb25),
    ([-321771, 566942, -467260], Solid, 0xd97e511494bfdb25),
    ([-321760, 566924, -467245], Solid, 0xd97e511494bfdb25),
    // Chambers, which are wide enough to be seen from further away: bricks wholly cave.
    ([155699, 215826, -754151], Air, 0x6ab05ef9aa8b9b25),
    ([155660, 215837, -754156], Air, 0x6ab05ef9aa8b9b25),
    ([-324082, 561845, -472504], Air, 0x6ab05ef9aa8b9b25),
    ([-324062, 561871, -472481], Air, 0x6ab05ef9aa8b9b25),
    // A river (a texel of drainage 112 or more, about 5 m wide, #292) on its surface, an inland
    // one about 470 m up: 467 water and 45 air Voxels (the sea-level mouth that stood here before
    // was not told from the sea). And a lake of the map, with its water level with the lake's.
    ([609260, -510791, -98871], Mixed, 0x5e0738a4a0fa7e65),
    ([578665, -548821, -75548], Mixed, 0x465a43fac11dc525),
    // The Biomes mix at a border, and the ground takes what its Biome picked (#294): on a
    // border of two Biomes of the map (Biome 13 and Biome 14 of face 0, where the border's warp
    // (#362) has them weigh a half each, found by `print_border_site_goldens`) down the strata; on
    // the steepest ground of the map (the Glacial peaks' bedrock, a slope of 0.64) and on a summit above the
    // snowline (snow over its strata, 5.7 km up and -27 C).
    ([691583, -395897, -71387], Solid, 0xb3c594f58463b525),
    ([691583, -395896, -71387], Solid, 0xb3c594f58463b525),
    ([691582, -395896, -71387], Solid, 0xb3c594f58463b525),
    ([691580, -395895, -71387], Solid, 0xb3c594f58463b525),
    ([691576, -395892, -71387], Solid, 0x6fa64afc62031525),
    ([691567, -395888, -71386], Solid, 0x6fa64afc62031525),
    ([481731, -624668, 163398], Solid, 0xd97e511494bfdb25),
    ([481729, -624666, 163397], Solid, 0xd97e511494bfdb25),
    ([481728, -624666, 163397], Solid, 0xd97e511494bfdb25),
    ([481727, -624664, 163397], Solid, 0xd97e511494bfdb25),
    ([481724, -624660, 163396], Solid, 0xd97e511494bfdb25),
    ([481706, -624637, 163390], Solid, 0xd97e511494bfdb25),
    // The relief drama of #383 (the default preset, `strong`): the steepest ground of this map (a
    // slope of 1.23, 51 degrees; it was 0.64 on the talus of 0.2) from its top to the strata, and
    // the high range beside it (a slope of 0.79), whose bedrock shows through its soil.
    ([470381, -641213, 158855], Mixed, 0x33098ec49f44c85f),
    ([470381, -641212, 158854], Solid, 0x40312cd046acb525),
    ([470380, -641212, 158854], Solid, 0x40312cd046acb525),
    ([470379, -641210, 158854], Solid, 0x40312cd046acb525),
    ([481638, -640222, 158609], Mixed, 0x1780a4febe3b0da2),
    ([481637, -640222, 158609], Mixed, 0x32436386e808c2b6),
    ([-280188, -526144, -554756], Mixed, 0xb1ce874a5faa63e2),
    ([-280187, -526143, -554754], Solid, 0xceeb28d52e1fe325),
    ([-280187, -526142, -554753], Solid, 0xceeb28d52e1fe325),
    ([-280187, -526141, -554752], Solid, 0xceeb28d52e1fe325),
    ([-280185, -526138, -554749], Mixed, 0x058a827a7b2eb051),
    ([-280175, -526118, -554728], Solid, 0x40312cd046acb525),
];

/// Boxes of Voxels from the centre, a few caves' cubes each, that [`CAVES_GOLDEN`] hashes the
/// tubes of: around the mouths and chambers of the bricks above.
const CAVES_BOXES: [([f64; 3], [f64; 3]); 2] = [
    (
        [1_277_640.0, 1_763_570.0, -6_020_763.0],
        [1_287_640.0, 1_773_570.0, -6_010_763.0],
    ),
    (
        [-2_579_196.0, 4_530_606.0, -3_743_133.0],
        [-2_569_196.0, 4_540_606.0, -3_733_133.0],
    ),
];

/// The hash of the tubes of the caves that the walk makes in each of the boxes above: the tubes
/// themselves, so that a change to the walk, or to the floats under it, shows here before it
/// shows in the bricks.
const CAVES_GOLDEN: [u64; 2] = [0x12021705c5745cd5, 0xf19a1552298d5a4c];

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
const REGION_GROUND: [f64; 3] = [2518688.0, 4828152.0, -3363472.0];

/// The hash of the store that `region_around` makes there.
const REGION_HASH: u64 = 0x00fe4f58c1f8a1a8;

fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::generate(SEED, WORLD_MAP_SIZE)))
}

/// The Spawn of this seed, to the bit (`f64::to_bits`): the same on every machine.
const SPAWN_BITS: [u64; 3] = [
    13930501101840714008,
    4705134623525149030,
    4699594447189817970,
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
/// ice Material (#392, generator 21): on main's #401 ground the polar sea's levels 4 and 8 and the
/// Cold steppe's level 20 brick (whose box spans the polar sea's surface bricks) moved. On the
/// merged generator 25 (#416's rivers, #415's Spawn and #362's warped Biomes) the two bricks over
/// the river also moved; level 0 and the rest did not.
#[rustfmt::skip]
const COARSE_GOLDEN: &[(usize, [i32; 3], Kind, u64)] = &[
    // Cold steppe (it was a Meadow), from 5 cm Voxels up to orbit: a brick is 1.6 km across at level 12, 13 km at
    // level 15, 410 km at level 20, and at level 24 a Voxel is 840 km, which is wider than the
    // Planet, so it is air.
    (2, [314836, 603519, -420434], Mixed, 0x18cf91e57ad075c0),
    (4, [314836, 603519, -420434], Mixed, 0xe08417fc9fc32be6),
    (6, [314836, 603519, -420434], Mixed, 0x9f7966141fbb4ad9),
    (9, [314836, 603519, -420434], Mixed, 0xb995037671991797),
    (12, [314836, 603519, -420434], Mixed, 0x9dc9d7728c1be901),
    (15, [314836, 603519, -420434], Mixed, 0x428f0144bcc3e87f),
    (20, [314836, 603519, -420434], Mixed, 0x625b5a0fdc3f9ca8),
    (24, [314836, 603519, -420434], Air, 0x6ab05ef9aa8b9b25),
    // The other Biomes, the sky above the land, the ocean, a coast and a polar sea.
    (3, [-84701, -796789, 56688], Mixed, 0x033ae8fc604897ce),
    (7, [-84701, -796789, 56688], Mixed, 0x55d405b463b9f168),
    (3, [-457755, -343342, -565529], Solid, 0x40312cd046acb525),
    (7, [-457755, -343342, -565529], Mixed, 0xfc36d1b0953d7632),
    (4, [-611036, 102746, 506424], Mixed, 0xc93819135e1c5d30),
    (3, [314837, 603520, -420435], Mixed, 0x71ab22e420313f09),
    (5, [-704585, 367558, -91987], Mixed, 0xda5976fd34cc888d),
    (10, [-704585, 367558, -91987], Mixed, 0x43b8a7f4784868c9),
    (5, [-472297, 597676, -244375], Mixed, 0xa7812bd1c689f3d1),
    (2, [-29908, 798501, -38746], Mixed, 0xcd2682c2cf3c9871),
    (4, [-29908, 798501, -38746], Mixed, 0xbfbb26e1688a9e59),
    (8, [-29908, 798501, -38746], Mixed, 0x5daa16a722b9fbc1),
    // Under the caves: a Voxel is a cave at the levels where a tube holds most of it, and not
    // from level 8, so these differ from what the ground makes at levels 1 to 4 and not at 8.
    (2, [160328, 221068, -751960], Mixed, 0xaa222d2f825c907d),
    (3, [160328, 221068, -751960], Mixed, 0xb66fa6bd3e33dbf5),
    (4, [160328, 221068, -751960], Mixed, 0xf169053216933f31),
    (3, [-321774, 566948, -467265], Solid, 0xd97e511494bfdb25),
    (4, [-321774, 566948, -467265], Solid, 0xd97e511494bfdb25),
    (8, [160328, 221068, -751960], Mixed, 0x9596e9a7d5d3d004),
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
    // The same river and lake from level 3 and level 6, where a coarse Voxel the river crosses
    // takes the water Material (#266): the river is 5 m wide, over 1/8 of a Voxel up to level 9.
    // On the merged generator 25 the river's junction and wider skirt (#389, #334) and #362's
    // warped Biomes move the level 3 and level 6 bricks over the river; the second pair did not.
    (3, [609260, -510791, -98871], Mixed, 0x130e7b302f2e1fc3),
    (6, [609260, -510791, -98871], Mixed, 0x02a719079ddb1a7e),
    (3, [578665, -548821, -75548], Mixed, 0x6163fcba94590be3),
    (6, [578665, -548821, -75548], Mixed, 0xec41e4c523aa2e11),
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
        [5_733_463.0, -2_257_398.0, 1_742_407.0],
        [5_736_023.0, -2_254_838.0, 1_744_967.0],
    ),
    (
        [-4_317_542.0, 3_660_324.0, -3_008_139.0],
        [-4_314_982.0, 3_662_884.0, -3_005_579.0],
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
    (10, 0xc276b6ead06bcf4f),
    (8, 0x0be37aaf46b6e2a2),
    (202, 0xd05d545ec7b3fcac),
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
    // Ground clusters.
    (0, [716985, -282086, 217945], 115, 0xc1dff8d66ae8dea8),
    (1, [358492, -141043, 108972], 51, 0x54ba345f33a90d45),
    (2, [179246, -70522, 54486], 6, 0x0c37c6989d8ab90f),
    (3, [89623, -35261, 27243], 0, 0x95c0f13048552ea4),
    (0, [-539547, 457596, -375943], 221, 0xf92328dd442d8e67),
    (1, [-269774, 228798, -187972], 25, 0xbf45b72a1c2d1933),
    (2, [-134887, 114399, -93986], 9, 0x0fe6e4954e6d88d3),
    (3, [-67444, 57199, -46993], 1, 0x1f6d7647675cf31f),
    // Cave clusters.
    (0, [801837, -30144, 4368], 333, 0xfa964af5d7600c64),
    (1, [400918, -15072, 2184], 46, 0xf8d510c6ad0b9c49),
    (2, [200459, -7536, 1092], 13, 0x0e7bcd07e39064fe),
    (3, [100229, -3768, 546], 4, 0x39fcf22aa21fcfa3),
    (0, [-596333, -426350, -321385], 0, 0x6ab05ef9aa8b9b25),
    (1, [-298167, -213175, -160693], 0, 0xff5ac8441b41efd9),
    (2, [-149084, -106588, -80347], 0, 0x12fb429043ed506f),
    (3, [-74542, -53294, -40174], 0, 0xfdecf7a37b7d6681),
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
        [4_507_165.0, 4_554_529.0, 70_739.0],
        [4_509_725.0, 4_557_089.0, 73_299.0],
    ),
    (
        [3_633_929.0, 5_216_962.0, 744_532.0],
        [3_636_489.0, 5_219_522.0, 747_092.0],
    ),
    (
        [-822_052.0, 4_485_981.0, 4_533_122.0],
        [-819_492.0, 4_488_541.0, 4_535_682.0],
    ),
    (
        [4_092_830.0, -409_817.0, -4_941_106.0],
        [4_095_390.0, -407_257.0, -4_938_546.0],
    ),
    (
        [1_529_661.0, 805_491.0, -6_180_866.0],
        [1_532_221.0, 808_051.0, -6_178_306.0],
    ),
    (
        [-5_406_710.0, 1_263_968.0, 3_186_309.0],
        [-5_404_150.0, 1_266_528.0, 3_188_869.0],
    ),
];

/// The hash of the Plants in each of the boxes above, and how many there are: the rules that place
/// them (the lattice, the Biome's chances, the slope, the water), the dice that grow them and the
/// floats under all of it, before they are in any brick.
const PLANTS_GOLDEN: [(usize, u64); 6] = [
    (255, 0x31d7531d895142f1),
    (388, 0x2433e86598e28cd7),
    (9, 0x2474971dc71222a6),
    (440, 0x20663f08884cd5db),
    (30, 0xf0855e246b70d8b9),
    (538, 0x85135ba8787399e2),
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
    (0, [563537, 569566, 9074], 512, 0xa6e06132acb1cf62),
    (2, [140884, 142391, 2268], 512, 0x3bf9b77af7984ea9),
    (4, [35221, 35597, 567], 65, 0x3e890cf8def6367f),
    (7, [4402, 4449, 70], 65, 0xdfa7c2a557cee792),
    (0, [454298, 652413, 93317], 512, 0xe1cffa5c3905b368),
    (2, [113574, 163103, 23329], 512, 0x81e251cdc3dc5844),
    (4, [28393, 40775, 5832], 273, 0xa89e5258a3228737),
    (7, [3549, 5096, 729], 4, 0x3e9e393b08a976d9),
    (0, [-102555, 560937, 566847], 512, 0x64f88e70d2d592c7),
    (2, [-25639, 140234, 141711], 512, 0x4fd2b1fcb94e8294),
    (4, [-6410, 35058, 35427], 172, 0xf1d8a900ca7a4e5a),
    (7, [-802, 4382, 4428], 2, 0x2676edec3e1ee1cd),
    (0, [511929, -51078, -617407], 512, 0x2634a0aa02baa725),
    (2, [127982, -12770, -154352], 512, 0x6f2dbbec4913e84f),
    (4, [31995, -3193, -38588], 237, 0xd5ba7bc50ee0c672),
    (7, [3999, -400, -4824], 101, 0x390de3026faaedcc),
    (0, [191522, 100973, -772633], 512, 0xe6dca3326c5b1525),
    (2, [47880, 25243, -193159], 512, 0x02d2a6fa1b22543d),
    (4, [11970, 6310, -48290], 467, 0x29d058d2684f162e),
    (7, [1496, 788, -6037], 100, 0xbe8f1970df275405),
    (0, [-675772, 158185, 398370], 512, 0x363f5865e19eb525),
    (2, [-168943, 39546, 99592], 512, 0x363f5865e19eb525),
    (4, [-42236, 9886, 24898], 484, 0x4c484ee34b512fca),
    (7, [-5280, 1235, 3112], 126, 0x5b1d50c19805bc7b),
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
    [-4_098_119.0, -3_720_792.0, -3_238_693.0],
    [-4_095_559.0, -3_718_232.0, -3_236_133.0],
);
const LUSH_BOX: ([f64; 3], [f64; 3]) = (
    [-4_907_332.0, -3_153_103.0, 2_640_294.0],
    [-4_904_772.0, -3_150_543.0, 2_642_854.0],
);

/// The hash of the clumps in each of the boxes above, and how many there are: the rules that place
/// them (the lattice, the Biome's cover, the slope and the ground's own surface), the dice that
/// grow them and the floats under all of it, before they are in any brick.
const COVER_GOLDEN: [(usize, u64); 8] = [
    (1836, 0xa14ada606e70628a),
    (1882, 0xb1758928e662d250),
    (0, 0xcbf29ce484222325),
    (2423, 0x28773a6089b8e7c6),
    (114, 0xc101452cdd72e008),
    (105, 0xf41ba5248f8cf165),
    (2061, 0x45a56bf2a938fb42),
    (2124, 0x2ea57db620993dcd),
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
    (0, [563488, 569547, 8996], 9, 0x41ffb543ae5fd891),
    (1, [281744, 284773, 4498], 3, 0xb461f88ceaf79376),
    (2, [140872, 142386, 2249], 1, 0x45ec4844c627dae6),
    (0, [454561, 652164, 93223], 1, 0x12c6ccce98d810b9),
    (1, [227280, 326082, 46611], 0, 0x6c56cafdab10cd15),
    (2, [113640, 163041, 23305], 0, 0x18395d0bb4669538),
    (0, [511754, -51136, -617480], 54, 0x919e1d4682ec9df1),
    (1, [255877, -25568, -308740], 25, 0x2b9c80588406314f),
    (2, [127938, -12784, -154370], 16, 0xeaaf574a1109b5b8),
    (0, [191514, 100954, -772595], 22, 0x4af80443f61a348d),
    (1, [95757, 50477, -386298], 5, 0xf384b82904e3a9b6),
    (2, [47878, 25238, -193149], 1, 0x65b18259ed1cafe6),
    (0, [-675689, 158049, 398479], 36, 0xbec9267a564788f1),
    (1, [-337845, 79024, 199239], 11, 0x6e61d4e4b323f5a7),
    (2, [-168923, 39512, 99619], 3, 0xd7a551069113c59d),
    (0, [-512099, -464948, -404677], 28, 0xca24d596fd160ba1),
    (1, [-256050, -232474, -202339], 11, 0x3f66ee6bf6ade8c8),
    (2, [-128025, -116237, -101170], 5, 0x51855b060c8972f2),
    (0, [-613317, -393899, 330179], 5, 0xa6f3af34d5421ded),
    (1, [-306659, -196950, 165089], 1, 0x7492cb050b41dae1),
    (2, [-153330, -98475, 82544], 0, 0x8f763a16f3938ddc),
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

/// Finds a place where two Biomes of the map mix on low gentle land with no water near (#362: the
/// border is warped, so the middle of two texels is no longer one) and prints the bricks down its
/// column, as the rows that [`PLANET_GOLDEN`] keeps for a border: every one is solid, over a depth
/// of the strata that the two Biomes make differently.
#[test]
#[ignore = "prints the data of the border site's goldens"]
fn print_border_site_goldens() {
    let planet = planet();
    let map = planet.map();
    let sea = planet.sea_radius();
    let size = map.size();
    let table = planet_gen::biomes::table();
    let mut found = 0;
    'texels: for face in 0..6 {
        for j in 8..size - 8 {
            for i in 8..size - 9 {
                let (a, b) = (map.texel(face, i, j), map.texel(face, i + 1, j));
                if a.biome == b.biome || a.is_ocean() || b.is_ocean() {
                    continue;
                }
                let (da, db) = (
                    map.texel_direction(face, i, j),
                    map.texel_direction(face, i + 1, j),
                );
                for step in -24..=24 {
                    let f = 0.5 + f64::from(step) / 8.0;
                    let up: [f64; 3] = std::array::from_fn(|k| da[k] + (db[k] - da[k]) * f);
                    let (fields, blend) = map.fields_and_blend_at(up);
                    let mut weights: Vec<(f64, usize)> =
                        (0..4).map(|k| (blend.weights[k], k)).collect();
                    weights.sort_by(|x, y| y.0.total_cmp(&x.0));
                    let (first, second) = (weights[0], weights[1]);
                    let (ba, bb) = (blend.biomes[first.1], blend.biomes[second.1]);
                    // Two Biomes that weigh near evenly, whose strata differ right under the surface.
                    if ba == bb
                        || second.0 < 0.4
                        || blend.slope > 0.1
                        || !(400.0..2000.0).contains(&fields.elevation)
                        || table.get(ba).strata[1].1 == table.get(bb).strata[1].1
                    {
                        continue;
                    }
                    let length = up.iter().map(|c| c * c).sum::<f64>().sqrt();
                    let up = up.map(|c| c / length);
                    let ground = sea + planet.ground_height(up);
                    let rows: Vec<(BrickCoord, Brick)> = [12.0, 16.0, 24.0, 40.0, 80.0, 160.0]
                        .iter()
                        .map(|depth| {
                            let at = up.map(|c| (c * (ground - depth)).round() as i32);
                            let coord = brick_store::VoxelCoord(at).brick();
                            (coord, planet.brick(coord))
                        })
                        .collect();
                    if rows
                        .iter()
                        .any(|(c, b)| kind(b) != Solid || planet.water_near(0, *c))
                    {
                        continue;
                    }
                    found += 1;
                    println!(
                        "// face {face} texels {i} {j}, {ba:?} and {bb:?} weigh {:.2} and {:.2}",
                        first.0, second.0
                    );
                    for (c, b) in rows {
                        println!(
                            "    ({}, {}, {}), Solid, {:#018x}),",
                            c.0[0],
                            c.0[1],
                            c.0[2],
                            b.content_hash()
                        );
                    }
                    if found >= 6 {
                        break 'texels;
                    }
                }
            }
        }
    }
}
