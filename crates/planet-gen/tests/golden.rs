//! Golden hashes of generated bricks. CI runs this on Linux and Windows, debug and release,
//! and every runner checks against the values below, so all runners must agree with each other.
//!
//! If generation changes on purpose, bump `GENERATOR_VERSION`, then replace the hashes with the
//! `actual` column printed by a failing run.

use brick_store::{Brick, BrickCoord};
use planet_gen::planet::{Place, Planet};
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
    assert_eq!(GENERATOR_VERSION, 47);
}

/// The hash of the Biome table's parsed content (`BiomeTable::content_hash`, #293): every row,
/// every property and every Voxel depth, so an edit to `biomes.toml` shows here before it shows
/// in a brick. It is part of the cache key too.
const BIOME_TABLE_HASH: u64 = 0xe1b4f7a76052521f;

#[test]
fn golden_biome_table_hash() {
    let actual = planet_gen::biomes::table().content_hash();
    assert_eq!(actual, BIOME_TABLE_HASH, "actual {actual:#018x}");
}

/// The hash of the Province table's parsed content (`provinces::ProvinceTable::content_hash`,
/// #417): every row and every property, pinned beside `GENERATOR_VERSION` like the Biome table's.
/// It is part of the cache key too.
const PROVINCE_TABLE_HASH: u64 = 0xb2b43b7c9e0a1d6d;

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

const WORLD_MAP_HASH: u64 = 0xe75fd21abf9ea0cd;

#[test]
fn golden_world_map_hash() {
    let actual = WorldMap::generate(SEED, WORLD_MAP_SIZE).content_hash();
    assert_eq!(actual, WORLD_MAP_HASH, "actual {actual:#018x}");
}

/// The seeded Weather's own determinism hash (#320, #328): the Weather model over a fixed coarse
/// Climate grid and a fixed sample of places and times. A change to the Weather changes this and
/// not every golden.
const WEATHER_HASH: u64 = 0x6cab530956989da5;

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

/// Bricks of the home Planet (100 km, `WORLD_RADIUS`, #397) on the coarse world map above, that are
/// where they are on any ground: the core, its edge and the deep rock. The ground's places are
/// [`PLACE_GOLDEN`].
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
];

/// Bricks of the places that [`places`] finds, by name: (name, hash). What each holds is checked
/// as it is found (#512).
/// Generator 42's new read of the ice (#562) moved the glacier's.
/// The fill making the sea (#562, generator 45) moved the polar sea surface.
#[rustfmt::skip]
const PLACE_GOLDEN: &[(&str, u64)] = &[
    ("spawn surface", 0x92e2811cc2e0ee34),
    ("Meadow surface", 0xc4223596e1c3e855),
    ("Meadow ground", 0xe0e4f56507851525),
    ("Temperate forest surface", 0x8ec905ecfe6dd8a9),
    ("Temperate forest ground", 0xb3c594f58463b525),
    ("Desert dunes surface", 0xa9065b0fbcebfd97),
    ("Desert dunes ground", 0x0dc0fd820e036725),
    ("Snowy plains surface", 0x1d797da82d73298d),
    ("Snowy plains ground", 0xceeb28d52e1fe325),
    ("Rocky mountains surface", 0xf847a4da046eb513),
    ("Rocky mountains ground", 0x40312cd046acb525),
    ("Jungle surface", 0xacd93fca3d9367f5),
    ("Jungle ground", 0xe0e4f56507851525),
    ("Savanna surface", 0x046dca2487479e76),
    ("Savanna ground", 0xb3c594f58463b525),
    ("Wetlands surface", 0x82c06dceb6c54151),
    ("Wetlands ground", 0xdeb0ab5578eb6725),
    ("Glacial peaks surface", 0x55c8778af4cbe5a5),
    ("Glacial peaks ground", 0x40312cd046acb525),
    ("summit", 0x5391abfaed5451d2),
    ("steep face", 0x2d3534a070469fe1),
    ("ocean shallow floor", 0xae6701f337babf16),
    ("deep ocean surface", 0x101ac06aef1bf521),
    ("deep ocean middle", 0xb812ab782d86a725),
    ("deep ocean floor", 0x70bb4875d508449a),
    ("shallow coast", 0x4985610184332ead),
    ("polar sea surface", 0x0d8feef8c9828cd5),
    ("river", 0xf34cfb18b57d7db5),
    ("lake", 0xc33386037b24d3a1),
    ("cave mouth", 0x3c30267afa744736),
    ("chamber", 0x6ab05ef9aa8b9b25),
    ("second chamber", 0x6ab05ef9aa8b9b25),
    ("Biome border", 0xa67e5a78dcd159e8),
    ("glacier", 0x9b36eaf609e4d4e4),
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

/// Voxels around the Spawn that the region golden covers.
const REGION_REACH: i32 = 80;
/// The hash of the store that `region_around` makes there.
const REGION_HASH: u64 = 0x47d7d0a870908464;

fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::generate(SEED, WORLD_MAP_SIZE)))
}

/// The Spawn of this seed, to the bit (`f64::to_bits`): the same on every machine.
const SPAWN_BITS: [u64; 3] = [
    13911287628574582293,
    13921720906242627643,
    13922572062930568254,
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
fn golden_place_brick_hashes() {
    let got: Vec<(&str, u64)> = places::all()
        .iter()
        .map(|&(name, coord)| (name, planet().brick(coord).content_hash()))
        .collect();
    let report: String = got
        .iter()
        .map(|(name, hash)| format!("    (\"{name}\", {hash:#018x}),\n"))
        .collect();
    assert_eq!(got, PLACE_GOLDEN, "actual:\n{report}");
}

#[test]
fn golden_region_hash() {
    let region = planet().region_around(planet().spawn(), REGION_REACH);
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
/// The fill making the sea (#562, generator 45) moved level 4 of the polar sea surface: the top
/// coarse Voxel of a freezing sea is ice.
#[rustfmt::skip]
const COARSE_GOLDEN: &[(usize, [i32; 3], Kind, u64)] = &[
    // The core's edge at levels 2, 3 and 11: inside (core), across it (mixed) and outside (deep
    // rock), and the level 6 brick over it.
    (2, [28862, 28862, 28862], Solid, 0x02c5150a75e71525),
    (2, [28867, 28867, 28867], Mixed, 0x3ea3d7661efd6ccb),
    (3, [28867, 28867, 28867], Mixed, 0x615cb87a8c436e19),
    (2, [28872, 28872, 28872], Solid, 0xd97e511494bfdb25),
    (6, [28872, 28872, 28872], Solid, 0xd97e511494bfdb25),
    (11, [28867, 28867, 28867], Mixed, 0x9c31dfda9ca31e8a),
];

/// Coarse bricks over the places of [`places`] with those names: (name, mip level, expected kind,
/// hash). The rivers and lakes are at levels 3 and 6, where a coarse Voxel that a channel crosses
/// takes the water Material (#266): up to level 9 a 5 m-wide river is over an eighth of the Voxel
/// wide.
#[rustfmt::skip]
const COARSE_PLACE_GOLDEN: &[(&str, usize, Kind, u64)] = &[
    ("spawn surface", 2, Mixed, 0x5820e2b8351e3545),
    ("spawn surface", 4, Mixed, 0x7a77d8e923b2cab9),
    ("spawn surface", 6, Mixed, 0x0edffd3001723ed5),
    ("spawn surface", 9, Mixed, 0x82bd226e6f7af842),
    ("spawn surface", 12, Mixed, 0x06d7ba8327c081e7),
    ("spawn surface", 15, Mixed, 0x0837b22a17c701f1),
    ("spawn surface", 20, Mixed, 0xefce645930669918),
    ("spawn surface", 24, Air, 0x6ab05ef9aa8b9b25),
    ("Meadow surface", 2, Mixed, 0x2b11eab087bf673f),
    ("Meadow surface", 4, Mixed, 0x7ef7c66618cc95e9),
    ("Meadow surface", 6, Mixed, 0xdc6ef97281077d79),
    ("Meadow surface", 9, Mixed, 0x325e2df49131ded9),
    ("Meadow surface", 12, Mixed, 0xd8284b181b5d4035),
    ("Meadow surface", 15, Mixed, 0x43bef21f93a31a66),
    ("Meadow surface", 20, Mixed, 0x9172ad77c53b1453),
    ("Meadow surface", 24, Air, 0x6ab05ef9aa8b9b25),
    ("ocean shallow floor", 2, Mixed, 0x12fce0c6be4511b0),
    ("ocean shallow floor", 4, Mixed, 0xf6876bca55b7caf8),
    ("ocean shallow floor", 6, Mixed, 0x357850fd3b024f61),
    ("ocean shallow floor", 9, Mixed, 0x09a787fd418832a2),
    ("ocean shallow floor", 12, Mixed, 0xbae271f68ad903ad),
    ("ocean shallow floor", 15, Mixed, 0x8c27f383ec4a1963),
    ("ocean shallow floor", 20, Mixed, 0x1046f9337e4b25d8),
    ("ocean shallow floor", 24, Air, 0x6ab05ef9aa8b9b25),
    ("polar sea surface", 2, Mixed, 0x5629943d8f9faea5),
    ("polar sea surface", 4, Mixed, 0xd47761ea92e19991),
    ("polar sea surface", 6, Mixed, 0xce567653db558245),
    ("polar sea surface", 9, Mixed, 0xf0d63cb6df67c085),
    ("polar sea surface", 12, Mixed, 0xc71b43976025e64b),
    ("polar sea surface", 15, Mixed, 0x9151b4f285c5667d),
    ("polar sea surface", 20, Mixed, 0xc93979f0b790760f),
    ("polar sea surface", 24, Air, 0x6ab05ef9aa8b9b25),
    ("summit", 2, Mixed, 0x6ce7aaa04d287336),
    ("summit", 4, Mixed, 0x79ec5770801813a3),
    ("summit", 6, Mixed, 0x6faa014f0c0123f3),
    ("summit", 9, Mixed, 0xf56f03494f31b9ae),
    ("summit", 12, Mixed, 0xf4ea8fc03574a64b),
    ("summit", 15, Mixed, 0xfb2091560a6dfff3),
    ("summit", 20, Mixed, 0xf7bf37a5496d156c),
    ("summit", 24, Air, 0x6ab05ef9aa8b9b25),
    ("river", 3, Mixed, 0x7c4b4109c4b77bfc),
    ("river", 6, Mixed, 0x0cb7aee10cc428bf),
    ("lake", 3, Mixed, 0x8c279e01e8c609ae),
    ("lake", 6, Mixed, 0x88d82a76069e63c1),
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
    let mut got = Vec::new();
    let far = [2, 4, 6, 9, 12, 15, 20, 24];
    for (name, levels) in [
        ("spawn surface", &far[..]),
        ("Meadow surface", &far[..]),
        ("ocean shallow floor", &far[..]),
        ("polar sea surface", &far[..]),
        ("summit", &far[..]),
        ("river", &[3, 6][..]),
        ("lake", &[3, 6][..]),
    ] {
        let under = places::at(name);
        for &level in levels {
            let coord = BrickCoord(under.0.map(|c| c >> level));
            let brick = planet().coarse_brick(level, coord);
            got.push((name, level, kind(&brick), brick.content_hash()));
        }
    }
    for (name, level, kind, hash) in &got {
        report += &format!("    (\"{name}\", {level}, {kind:?}, {hash:#018x}),\n");
    }
    failed |= got
        .iter()
        .map(|(name, level, kind, hash)| (*name, *level, kind, *hash))
        .ne(COARSE_PLACE_GOLDEN
            .iter()
            .map(|(name, level, kind, hash)| (*name, *level, kind, *hash)));
    assert!(!failed, "golden mismatch:\n{report}");
}

/// Boxes of Voxels from the centre, (low, high), whose crystal clusters (#204) [`CRYSTALS_GOLDEN`]
/// hashes bit for bit, anchors, normals, Materials and every prism: two boxes of the crystal
/// country's caves, with clusters on their walls, and two of ground clusters on its sunlit slopes.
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
        [859573.0, 1572090.0, -892634.0],
        [862133.0, 1574650.0, -890074.0],
    ),
];

/// The hash of the clusters in each of the boxes above, and how many there are: the rules that
/// place them (sunlit slope, cave wall, room), the dice that shape them and the floats under all
/// of it, before they are in any brick.
const CRYSTALS_GOLDEN: [(usize, u64); 4] = [
    (33, 0xeb66678162edf3cf),
    (9, 0x28871eaf46efc7e1),
    (18, 0x10ea91b2a2eeace8),
    (26, 0xdd248472799c11a7),
];

#[test]
fn golden_crystal_clusters_hash() {
    // Each box holds a cluster where its name says: the first two in a cave, the others on the
    // ground (#512).
    for (k, (low, high)) in CRYSTAL_BOXES.iter().enumerate() {
        let sites = planet().crystal_sites(*low, *high);
        assert!(
            sites
                .iter()
                .any(|site| matches!(site.place, Place::Cave(_)) == (k < 2)),
            "box {k} holds no cluster {}",
            if k < 2 { "in a cave" } else { "on the ground" }
        );
    }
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

/// Bricks with crystal in them, at levels 0 to 3 (the levels that have clusters), over the longest
/// cluster of each box above: (box, mip level, how many of the brick's Voxels are crystal
/// Materials, hash). The brick is found from the box's clusters (#512). There are fewer crystal
/// Voxels at each level, as a coarse Voxel is wider than a prism.
#[rustfmt::skip]
const CRYSTAL_BRICKS: &[(usize, usize, usize, u64)] = &[
    (0, 0, 118, 0xde633dac972d6749),
    (0, 1, 23, 0xa42a70c7a8d7acc2),
    (0, 2, 3, 0xa95714b7238233a8),
    (0, 3, 0, 0x1b48428fa5e964ef),
    (1, 0, 41, 0xff97727338ee74d4),
    (1, 1, 5, 0xd69221f2d02f7968),
    (1, 2, 1, 0x627d6b4ad1c36308),
    (1, 3, 1, 0x0725c9586d8d062c),
    (2, 0, 221, 0x531fed3e529b0b99),
    (2, 1, 39, 0x9e6f778b07414eb3),
    (2, 2, 9, 0xb3523e2f611cdf20),
    (2, 3, 1, 0x47f7cd885fab9778),
    (3, 0, 290, 0x3318e72dfa874f0d),
    (3, 1, 102, 0x8a47134a34b956ef),
    (3, 2, 14, 0xd02f506669e7dc94),
    (3, 3, 4, 0x6e9adf195cda953e),
];

/// The level 0 brick a quarter of the way along the longest cluster of the box `k`.
fn crystal_brick(k: usize) -> BrickCoord {
    let (low, high) = CRYSTAL_BOXES[k];
    let site = planet()
        .crystal_sites(low, high)
        .into_iter()
        .max_by(|a, b| a.length.total_cmp(&b.length))
        .expect("a cluster");
    places::brick_of(std::array::from_fn(|i| {
        site.anchor[i] + site.normal[i] * site.length / 4.0
    }))
}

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
    let mut got = Vec::new();
    for k in 0..CRYSTAL_BOXES.len() {
        let under = crystal_brick(k);
        for level in 0..4 {
            let coord = BrickCoord(under.0.map(|c| c >> level));
            let brick = match level {
                0 => planet().brick(coord),
                n => planet().coarse_brick(n, coord),
            };
            got.push((k, level, crystal(&brick), brick.content_hash()));
        }
        assert!(
            got[got.len() - 4].2 > 0,
            "no crystal in the brick of box {k}"
        );
    }
    for (k, level, count, hash) in &got {
        report += &format!("    ({k}, {level}, {count}, {hash:#018x}),\n");
    }
    failed |= got != CRYSTAL_BRICKS;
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
/// plateau), a jungle and two savannas. #417 moved the second cold steppe, the jungle and the
/// second savanna, which held 7, 25 and 3 Plants, to the richest ground of their Biomes that
/// `print_plant_rich_boxes` finds (542, 150 and 512), so that the hashes pin Plants. The Glaciers
/// (#418) left no Plant in the first cold steppe, which moved to its richest ground the same way
/// (#512).
const PLANT_BOXES: [([f64; 3], [f64; 3]); 6] = [
    (
        [1436608.0, -1335757.0, -417886.0],
        [1439168.0, -1333197.0, -415326.0],
    ),
    (
        [-1079318.0, -1548774.0, -682622.0],
        [-1076758.0, -1546214.0, -680062.0],
    ),
    (
        [-1052985.0, 1635778.0, -475592.0],
        [-1050425.0, 1638338.0, -473032.0],
    ),
    (
        [1340765.0, -288094.0, -1479469.0],
        [1343325.0, -285534.0, -1476909.0],
    ),
    (
        [1697287.0, -10162.0, -1062367.0],
        [1699847.0, -7602.0, -1059807.0],
    ),
    (
        [-1594943.0, 415585.0, 1138232.0],
        [-1592383.0, 418145.0, 1140792.0],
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
/// of before it. On generator 26's ground (the terrain wave) they are those denser trees in
/// #417's boxes, so the counts, hashes and plant bricks moved once more. The eight species (#522,
/// generator 32) replaced the broadleaf and conifer trees: the counts, hashes and plant bricks
/// all moved (the bricks were picked again, over the new tallest Plants).
/// Where each kind grows (#523, generator 35) moved them all again; the bricks were picked again.
/// The rest of generator 35's train (the ragged Biome borders, #362; bark, roots and wood, #525; the
/// ten kinds, #524, and the dry Biomes' river mix) moved them once more; the bricks were picked again.
/// Trees that answer their place (#526, generator 36) moved the hashes, not the counts; the bricks
/// were picked again.
/// The Glaciers (#418, generator 37) moved the hashes and counts; the bricks were picked again.
/// A bed at least a Voxel under its water (#621, generator 40) widens one waterside tree in each of
/// the third and sixth boxes.
const PLANTS_GOLDEN: [(usize, u64); 6] = [
    (737, 0xf0e86a66ef47546a),
    (804, 0x022eec0e60bb8b60),
    (442, 0x74cc8562d1697126),
    (464, 0x279b44c2d6238bfe),
    (799, 0xc5d36e55211f3271),
    (783, 0xc1cd9caaad97b37a),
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

/// The Materials that Plants are made of (not snow): bark, wood, leaves, cactus, the seven leaf
/// Materials of the older kinds, the species' two leaves and five barks (#522), the barks and
/// leaves of the ten kinds (#524), and the barks, leaves, woods and trunk moss of #525.
fn is_plant(material: Option<brick_store::Material>) -> bool {
    material.is_some_and(
        |m| matches!(m.0, 18..=20 | 24 | 67..=70 | 80..=82 | 89..=110 | 120..=199 | 202..=208),
    )
}

/// Bricks over the tallest Plant of each box above, at levels 0, 2, 4 and 7 (all with shapes; the
/// last level with them is `MAX_LEVEL`, 8):
/// (mip level, brick, how many of its Voxels are Plant Materials, hash).
/// The far canopy (#793, generator 47) moved level 7.
#[rustfmt::skip]
const PLANT_BRICKS: &[(usize, [i32; 3], usize, u64)] = &[
    (0, [179813, -166828, -52221], 106, 0xfe58ff4dab6591d1),
    (2, [44953, -41707, -13056], 23, 0x01322f0e14ae0023),
    (4, [11238, -10427, -3264], 75, 0x66aa8edace3d4162),
    (7, [1404, -1304, -408], 159, 0xe57c29cd784d46d0),
    (0, [-134863, -193520, -85023], 18, 0xc2483094cfd517a9),
    (2, [-33718, -48384, -21258], 39, 0x9738f3753f7becf2),
    (4, [-8430, -12096, -5315], 21, 0xb33f5fbec45eea72),
    (7, [-1054, -1512, -665], 99, 0x5bf456dfbed6987c),
    (0, [-131452, 204703, -59334], 44, 0x94a27891855b9b24),
    (2, [-32864, 51177, -14834], 31, 0x5dd0259cc166009c),
    (4, [-8217, 12794, -3709], 3, 0x6c9aba078bf5074b),
    (7, [-1028, 1599, -464], 16, 0x70910bee8bab9d62),
    (0, [167823, -35770, -184772], 464, 0x4a6ddc2784e3770b),
    (2, [41955, -8943, -46193], 179, 0xe4c2ea2d4033a290),
    (4, [10488, -2236, -11549], 67, 0xaab2486b86a305f2),
    (7, [1311, -280, -1444], 95, 0xa2fa11a2ab8feeca),
    (0, [212339, -1002, -132686], 161, 0xc96f594ac5a4262b),
    (2, [53084, -251, -33172], 107, 0xec9fdfb2e736c277),
    (4, [13271, -63, -8293], 105, 0x7e1fa2cbde5c3d1b),
    (7, [1658, -8, -1037], 73, 0x283f782f36559c35),
    (0, [-199178, 52013, 142510], 18, 0x18d9d1115e5ee397),
    (2, [-49796, 13003, 35628], 1, 0x94cc3cd245d3699f),
    (4, [-12450, 3251, 8907], 64, 0x4d25c7d192740714),
    (7, [-1557, 406, 1113], 76, 0x8550c119dad9d265),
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

/// Finds the plant-rich ground of a Biome for [`PLANT_BOXES`] (#417: a box that holds a handful of
/// Plants pins little): of about 300 texels of the Biome spread over the map, the box of the
/// size the goldens use round the ground with the most Plants, printed as a `PLANT_BOXES` row.
#[test]
#[ignore = "prints the plant-rich boxes of some Biomes"]
fn print_plant_rich_boxes() {
    let planet = planet();
    let map = planet.map();
    for name in ["Cold steppe", "Jungle", "Savanna", "Temperate forest"] {
        let id = planet_gen::biomes::table().find(name).expect(name);
        let mut texels = Vec::new();
        for face in 0..6 {
            for j in 0..map.size() {
                for i in 0..map.size() {
                    let t = map.texel(face, i, j);
                    if t.biome == id && t.elevation > 8 {
                        texels.push(map.texel_direction(face, i, j));
                    }
                }
            }
        }
        let step = (texels.len() / 300).max(1);
        let mut best = (0, [0.0; 3], [0.0; 3]);
        for up in texels.into_iter().step_by(step) {
            let at = up.map(|u| (u * (planet.sea_radius() + planet.ground_height(up))).round());
            let (low, high) = (at.map(|c| c - 1280.0), at.map(|c| c + 1280.0));
            let n = planet.plant_sites(low, high).len();
            if n > best.0 {
                best = (n, low, high);
            }
        }
        println!(
            "{name}: {} plants\n    ({:?}, {:?}),",
            best.0, best.1, best.2
        );
    }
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
    [-1388250.0, -1177885.0, 840772.0],
    [-1385690.0, -1175325.0, 843332.0],
);
const LUSH_BOX: ([f64; 3], [f64; 3]) = (
    [1627731.0, 931245.0, 690234.0],
    [1630291.0, 933805.0, 692794.0],
);

/// The hash of the clumps in each of the boxes above, and how many there are: the rules that place
/// them (the lattice, the Biome's cover, the slope and the ground's own surface), the dice that
/// grow them and the floats under all of it, before they are in any brick (#403: packed
/// `Prim` local coordinates and level bands). Over generator 26's ground the counts are `main`'s;
/// the hashes differ by the packed prims, and the bricks that moved are those with trees in them.
/// Generator 31 (#434) moves the boxes with bushes or shrubs: each has one of its leaf shades.
/// The ten kinds of #524 (generator 35) moved it again; the cover's Voxels did not change.
/// Generator 35's train as a whole (with the ragged Biome borders of #362) moved all eight hashes,
/// not the counts.
/// The Glaciers (#418, generator 37) moved them all; the meadow and lush valley boxes were found
/// again, and so were the bricks.
/// The falls (#370, generator 41) moved the eighth hash, not its count.
const COVER_GOLDEN: [(usize, u64); 8] = [
    (2038, 0x49fb7f5fe8da024d),
    (1495, 0x9e1e5af8be86e243),
    (1218, 0x601d20fc66e36965),
    (2854, 0x11c118c9d26b1f0f),
    (2149, 0x95da1fd108c28c6d),
    (1987, 0x8824e0cefc00173a),
    (2244, 0x910f4a0ece632a83),
    (1435, 0x349d1f15cf3341a6),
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
/// (mip level, brick, how many of its Voxels are the cover's Materials, hash). The blades of
/// grass (#434) moved them: their flowers are among those Materials, and so is the tuft's green,
/// two in three of the blades'. Generator 35's train moved three, at one cold steppe site, where
/// other trees stand by the water, so fewer clumps are under a crown (whose blades are halved).
#[rustfmt::skip]
const COVER_BRICKS: &[(usize, [i32; 3], usize, u64)] = &[
    (0, [179711, -166885, -52092], 43, 0x8eec0ddd415ba30c),
    (1, [89855, -83443, -26046], 12, 0x500fcd148355db7b),
    (2, [44927, -41722, -13023], 12, 0x3e22eb306b9dd283),
    (0, [-134790, -193404, -85183], 84, 0x64da71431aca6b7c),
    (1, [-67395, -96702, -42592], 22, 0x4c10f0de71b3ad7b),
    (2, [-33698, -48351, -21296], 6, 0x9d6236e8ced5639f),
    (0, [-131598, 204580, -59295], 28, 0x06581bd820cbcfd6),
    (1, [-65799, 102290, -29648], 10, 0x3273b356a72d56b2),
    (2, [-32900, 51145, -14824], 2, 0x65d9bfee77e71e49),
    (0, [167750, -35958, -184761], 41, 0x34b2b0d67ffa1150),
    (1, [83875, -17979, -92381], 9, 0x8f76c72b1fa3e294),
    (2, [41937, -8990, -46191], 4, 0x11898069724aaff5),
    (0, [212340, -1182, -132635], 57, 0x342455f381a948b8),
    (1, [106170, -591, -66318], 17, 0x1d80e2114d9915b7),
    (2, [53085, -296, -33159], 0, 0x8aaab0dd02710095),
    (0, [-199221, 51957, 142460], 86, 0xe1fc3d863d2e157c),
    (1, [-99611, 25978, 71230], 20, 0xadbc1ecec1b0af2b),
    (2, [-49806, 12989, 35615], 1, 0xdde0e5c0c0b162fa),
    (0, [-173231, -147228, 105276], 103, 0xfc97bc1cc1592a77),
    (1, [-86616, -73614, 52638], 38, 0x28c98debb97ce4f9),
    (2, [-43308, -36807, 26319], 2, 0xae13abb005a569a3),
    (0, [203561, 116712, 86417], 73, 0x56af5019acf0049b),
    (1, [101780, 58356, 43208], 21, 0x27eb25dcb0694c1a),
    (2, [50890, 29178, 21604], 0, 0x21d48a1906180b91),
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

/// Places that a golden names, found from the map (#512): each brick is checked to hold what its
/// name says, so a new generator cannot leave the place behind without this failing.
mod places {
    use super::{Brick, BrickCoord, planet};
    use brick_store::{Material, WATER_MATERIAL};
    use planet_gen::biomes;
    use planet_gen::planet::tangents;
    use planet_gen::world_map::{NO_LAKE, NO_RECEIVER, Texel};

    const SNOW: Material = Material(14);
    const ICE: Material = Material(15);
    const PACKED_ICE: Material = Material(65);
    const BLUE_ICE: Material = Material(214);

    fn voxels(brick: &Brick) -> impl Iterator<Item = Option<Material>> + '_ {
        (0..512usize).map(|i| brick.get([(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8]))
    }

    fn air(brick: &Brick) -> bool {
        voxels(brick).any(|m| m.is_none())
    }

    fn water(brick: &Brick) -> bool {
        voxels(brick).any(|m| m == Some(WATER_MATERIAL))
    }

    /// Ground: a Material that is neither air nor water.
    fn land(brick: &Brick) -> bool {
        voxels(brick).any(|m| m.is_some_and(|m| m != WATER_MATERIAL))
    }

    fn surface(brick: &Brick) -> bool {
        air(brick) && land(brick)
    }

    fn ice(brick: &Brick) -> bool {
        voxels(brick).any(|m| m.is_some_and(|m| [SNOW, ICE, PACKED_ICE, BLUE_ICE].contains(&m)))
    }

    fn unit(p: [f64; 3]) -> [f64; 3] {
        let length = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        p.map(|c| c / length)
    }

    fn length(p: [f64; 3]) -> f64 {
        (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt()
    }

    /// The point `height` Voxels over the sea in the direction `up`.
    fn point(up: [f64; 3], height: f64) -> [f64; 3] {
        up.map(|c| c * (planet().sea_radius() + height))
    }

    pub fn brick_of(p: [f64; 3]) -> BrickCoord {
        BrickCoord(p.map(|c| (c / 8.0).floor() as i32))
    }

    fn height(up: [f64; 3]) -> f64 {
        planet().ground_height(up)
    }

    fn ground(up: [f64; 3]) -> [f64; 3] {
        point(up, height(up))
    }

    /// The first brick that `holds` takes on the ray `up`: at `from` Voxels over the sea, then a
    /// brick higher and lower, up to ten each way.
    fn brick_near(up: [f64; 3], from: f64, holds: impl Fn(&Brick) -> bool) -> Option<BrickCoord> {
        (0..=10)
            .flat_map(|k| [k, -k])
            .map(|k| brick_of(point(up, from + f64::from(k) * 8.0)))
            .find(|&coord| holds(&planet().brick(coord)))
    }

    /// The directions and texels of the map that `wanted` takes, in the map's order.
    fn texels<'a>(
        wanted: impl Fn(&Texel) -> bool + 'a,
    ) -> impl Iterator<Item = ([f64; 3], (usize, u32, u32))> + 'a {
        let map = planet().map();
        let size = map.size();
        (0..6)
            .flat_map(move |f| (0..size).flat_map(move |j| (0..size).map(move |i| (f, i, j))))
            .filter(move |&(f, i, j)| wanted(&map.texel(f, i, j)))
            .map(move |(f, i, j)| (map.texel_direction(f, i, j), (f, i, j)))
    }

    fn under_ice(up: [f64; 3]) -> bool {
        planet().map().fields_at(up).ice > height(up)
    }

    /// The surface of the Biome `name`, and the ground 32 Voxels (1.6 m) under it.
    fn biome(name: &str) -> [BrickCoord; 2] {
        let id = biomes::table().find(name).expect(name);
        texels(|t| t.biome == id && t.elevation >= 0)
            .filter(|&(up, _)| !under_ice(up) && planet().biome_at(ground(up), 1.0) == id)
            .find_map(|(up, _)| {
                let top = brick_near(up, height(up), surface)?;
                let under = brick_of(point(up, height(up) - 32.0));
                let brick = planet().brick(under);
                (!air(&brick) && land(&brick)).then_some([top, under])
            })
            .unwrap_or_else(|| panic!("no surface of {name}"))
    }

    fn river() -> BrickCoord {
        let step = std::f64::consts::FRAC_1_SQRT_2;
        let ways = [
            (1.0, 0.0),
            (0.0, 1.0),
            (-1.0, 0.0),
            (0.0, -1.0),
            (step, step),
            (-step, step),
            (-step, -step),
            (step, -step),
        ];
        texels(|t| t.drainage >= 112 && t.receiver != NO_RECEIVER && t.elevation >= 0)
            .find_map(|(up, _)| {
                let (a, b) = tangents(up);
                let at = ground(up);
                // A metre at a time, to 700 m from the texel's centre.
                (0..700)
                    .flat_map(|r| ways.map(|(x, y)| (f64::from(r) * 20.0, x, y)))
                    .map(|(r, x, y)| {
                        unit(std::array::from_fn(|k| at[k] + (a[k] * x + b[k] * y) * r))
                    })
                    .filter(|&d| planet().river_width_at(d).is_some())
                    .take(8)
                    .find_map(|d| brick_near(d, height(d), |b| water(b) && land(b)))
            })
            .expect("a river")
    }

    /// Where two Biomes meet: between two neighbouring land texels of different Biomes, found by
    /// halving until the two sides are a brick's quarter apart.
    fn border() -> BrickCoord {
        let map = planet().map();
        let size = map.size();
        let biome_of = |up: [f64; 3]| planet().biome_at(ground(up), 1.0);
        texels(|t| t.elevation >= 0)
            .filter(|&(_, (f, i, j))| {
                i + 1 < size && {
                    let (here, next) = (map.texel(f, i, j), map.texel(f, i + 1, j));
                    next.elevation >= 0 && here.biome != next.biome
                }
            })
            .find_map(|(up, (f, i, j))| {
                let (mut low, mut high) = (up, map.texel_direction(f, i + 1, j));
                if under_ice(low) || under_ice(high) || biome_of(low) == biome_of(high) {
                    return None;
                }
                while length(std::array::from_fn(|k| ground(high)[k] - ground(low)[k])) > 2.0 {
                    let middle = unit(std::array::from_fn(|k| low[k] + high[k]));
                    if biome_of(middle) == biome_of(low) {
                        low = middle;
                    } else {
                        high = middle;
                    }
                }
                // Not at a step of the ground, where the two sides are far apart.
                if biome_of(low) == biome_of(high) || (height(low) - height(high)).abs() > 4.0 {
                    return None;
                }
                brick_near(low, height(low), surface)
            })
            .expect("a border of two Biomes")
    }

    /// Whether the brick at `coord` has air of a cave: under the ground that is over it.
    fn cave_air(coord: BrickCoord, brick: &Brick) -> bool {
        (0..512usize).any(|i| {
            let local = [i % 8, i / 8 % 8, i / 64];
            brick.get(local.map(|c| c as u8)).is_none() && {
                let p: [f64; 3] =
                    std::array::from_fn(|k| f64::from(coord.0[k]) * 8.0 + local[k] as f64 + 0.5);
                length(p) - planet().sea_radius() < height(unit(p)) - 4.0
            }
        })
    }

    /// The box of `half` Voxels round the Spawn.
    fn round_spawn(half: f64) -> ([f64; 3], [f64; 3]) {
        let spawn = planet().spawn();
        (spawn.map(|c| c - half), spawn.map(|c| c + half))
    }

    fn cave_mouth() -> BrickCoord {
        let (low, high) = round_spawn(24_000.0);
        planet()
            .cave_mouths(low, high)
            .into_iter()
            .find_map(|mouth| {
                let up = unit(mouth);
                let from = length(mouth) - planet().sea_radius();
                (0..=4)
                    .flat_map(|k| [k, -k])
                    .map(|k| brick_of(point(up, from + f64::from(k) * 8.0)))
                    .find(|&coord| {
                        let brick = planet().brick(coord);
                        land(&brick) && cave_air(coord, &brick)
                    })
            })
            .expect("a cave mouth near the Spawn")
    }

    /// Bricks wholly inside a cave, in the middle of tubes over 80 m under the ground: two of
    /// different caves.
    fn chambers() -> [BrickCoord; 2] {
        let (low, high) = round_spawn(12_000.0);
        let mut found: Vec<(u64, BrickCoord)> = Vec::new();
        for tube in planet().cave_tubes(low, high) {
            let middle: [f64; 3] = std::array::from_fn(|k| (tube.a[k] + tube.b[k]) / 2.0);
            let depth = height(unit(middle)) - (length(middle) - planet().sea_radius());
            if depth < 1_600.0 || found.iter().any(|&(system, _)| system == tube.system) {
                continue;
            }
            let coord = brick_of(middle);
            if planet().brick(coord).is_air() {
                found.push((tube.system, coord));
                if found.len() == 2 {
                    return [found[0].1, found[1].1];
                }
            }
        }
        panic!("two chambers near the Spawn");
    }

    fn glacier() -> BrickCoord {
        let map = planet().map();
        map.glaciers()
            .texels()
            .map(|(f, i, j, _)| map.texel_direction(f, i, j))
            .find_map(|up| {
                let top = map.fields_at(up).ice;
                (top - height(up) >= 40.0)
                    .then(|| brick_near(up, top, |b| air(b) && ice(b)))
                    .flatten()
            })
            .expect("a Glacier's surface")
    }

    fn found() -> Vec<(&'static str, BrickCoord)> {
        let mut places = Vec::new();
        let spawn = unit(planet().spawn());
        places.push((
            "spawn surface",
            brick_near(spawn, height(spawn), surface).expect("the Spawn's ground"),
        ));
        for (name, above, below) in [
            ("Meadow", "Meadow surface", "Meadow ground"),
            (
                "Temperate forest",
                "Temperate forest surface",
                "Temperate forest ground",
            ),
            (
                "Desert dunes",
                "Desert dunes surface",
                "Desert dunes ground",
            ),
            (
                "Snowy plains",
                "Snowy plains surface",
                "Snowy plains ground",
            ),
            (
                "Rocky mountains",
                "Rocky mountains surface",
                "Rocky mountains ground",
            ),
            ("Jungle", "Jungle surface", "Jungle ground"),
            ("Savanna", "Savanna surface", "Savanna ground"),
            ("Wetlands", "Wetlands surface", "Wetlands ground"),
            (
                "Glacial peaks",
                "Glacial peaks surface",
                "Glacial peaks ground",
            ),
        ] {
            let [top, under] = biome(name);
            places.push((above, top));
            places.push((below, under));
        }

        let map = planet().map();
        let (summit, _) = texels(|_| true)
            .max_by_key(|&(_, (f, i, j))| map.texel(f, i, j).elevation)
            .expect("a texel");
        places.push((
            "summit",
            brick_near(summit, height(summit), surface).expect("the summit's ground"),
        ));
        let size = map.size();
        let (steep, _) = texels(|t| t.elevation >= 0)
            .filter(|&(_, (_, i, _))| i + 1 < size)
            .max_by_key(|&(_, (f, i, j))| {
                map.texel(f, i, j)
                    .elevation
                    .abs_diff(map.texel(f, i + 1, j).elevation)
            })
            .expect("a land texel");
        places.push((
            "steep face",
            brick_near(steep, height(steep), surface).expect("the steep face's ground"),
        ));

        let floor = texels(|t| (-60..-6).contains(&t.elevation))
            .find_map(|(up, _)| brick_near(up, height(up), |b| water(b) && land(b)))
            .expect("a shallow sea floor");
        places.push(("ocean shallow floor", floor));

        let (deep, _) = texels(|_| true)
            .min_by_key(|&(_, (f, i, j))| map.texel(f, i, j).elevation)
            .expect("a texel");
        places.push((
            "deep ocean surface",
            brick_near(deep, 0.0, |b| air(b) && (water(b) || ice(b))).expect("the sea's surface"),
        ));
        let middle = brick_of(point(deep, height(deep) / 2.0));
        assert!(
            voxels(&planet().brick(middle)).all(|m| m == Some(WATER_MATERIAL)),
            "water half way down"
        );
        places.push(("deep ocean middle", middle));
        places.push((
            "deep ocean floor",
            brick_near(deep, height(deep), |b| water(b) && land(b)).expect("the deep floor"),
        ));

        places.push((
            "shallow coast",
            texels(|t| (-4..=4).contains(&t.elevation))
                .find_map(|(up, _)| brick_near(up, 0.0, |b| water(b) && land(b) && !ice(b)))
                .expect("a coast"),
        ));
        let (polar, _) = texels(|t| t.elevation < -40)
            .min_by_key(|&(_, (f, i, j))| map.texel(f, i, j).temperature)
            .expect("an ocean texel");
        places.push((
            "polar sea surface",
            brick_near(polar, 0.0, |b| air(b) && ice(b)).expect("the polar sea's ice"),
        ));
        places.push(("river", river()));
        places.push((
            "lake",
            texels(|t| t.lake != NO_LAKE && t.elevation >= 0)
                .filter(|&(up, _)| !under_ice(up))
                .find_map(|(up, _)| brick_near(up, height(up), |b| water(b) && land(b)))
                .expect("a lake"),
        ));
        places.push(("cave mouth", cave_mouth()));
        let [a, b] = chambers();
        places.push(("chamber", a));
        places.push(("second chamber", b));
        places.push(("Biome border", border()));
        places.push(("glacier", glacier()));
        places
    }

    pub fn all() -> &'static [(&'static str, BrickCoord)] {
        static PLACES: std::sync::OnceLock<Vec<(&str, BrickCoord)>> = std::sync::OnceLock::new();
        PLACES.get_or_init(found)
    }

    pub fn at(name: &str) -> BrickCoord {
        all()
            .iter()
            .find(|&&(n, _)| n == name)
            .unwrap_or_else(|| panic!("no place {name}"))
            .1
    }
}
