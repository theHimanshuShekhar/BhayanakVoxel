//! The Weather model on the CPU (`docs/clouds.md`, slice 3a): the Climate grid, the base weather
//! map and the travelling Weather systems. Determinism at 1, 4 and all threads, the statistical
//! targets, and the floor and ceiling of the weather-map plans.

use std::sync::OnceLock;

use machine::{GIB, Profile};
use planet_gen::weather::{PRECIPITATION_MIN, Precipitation, Weather, WeatherPlan, WeatherTime};
use planet_gen::world_map::{ClimateGridPlan, Scaling, TEST_RADIUS, WORLD_RADIUS, WorldMap};

const SEED: u64 = 0xB4A7_A9AC;
const MAP_SIZE: u32 = 256;

fn fixed_plan() -> ClimateGridPlan {
    ClimateGridPlan::with_cells_per_face(32)
}

fn map() -> &'static WorldMap {
    static MAP: OnceLock<WorldMap> = OnceLock::new();
    MAP.get_or_init(|| WorldMap::with_climate_plan(SEED, MAP_SIZE, TEST_RADIUS, 4, fixed_plan()).0)
}

fn weather() -> Weather {
    // The test map samples the height field at the 40 km test radius; the Weather's systems are
    // scaled to the home Planet's radius (#397, 100 km) and the Climate grid is pinned to 32 cells
    // a face, so the statistics are of the model at the home Planet's own scale.
    Weather::new(
        SEED,
        f64::from(WORLD_RADIUS) / brick_store::VOXELS_PER_METRE / 1000.0,
        map().climate_grid().clone(),
    )
}

#[test]
fn the_climate_grid_is_the_same_at_1_4_and_all_threads() {
    let all = machine::threads().max(8);
    let alone = WorldMap::with_climate_plan(SEED, 64, TEST_RADIUS, 1, fixed_plan()).0;
    let expected = alone.climate_grid().content_hash();
    for threads in [4, all] {
        let again = WorldMap::with_climate_plan(SEED, 64, TEST_RADIUS, threads, fixed_plan()).0;
        assert_eq!(
            again.climate_grid().content_hash(),
            expected,
            "{threads} threads"
        );
        assert_eq!(
            again.climate_grid().cell(0, 3, 4),
            alone.climate_grid().cell(0, 3, 4)
        );
    }
}

#[test]
fn the_climate_grid_is_one_fixed_power_of_two_grid_on_every_machine() {
    // The grid's extent is the power-of-two cell count nearest 2 km a cell at the Planet's radius
    // (climate_grid.rs): 128 cells a face at the 100 km home radius (1.23 km cells), 32 at the
    // 40 km test radius (1.96 km cells). It depends on the radius alone, not the machine.
    let plan = ClimateGridPlan::for_radius(WORLD_RADIUS);
    assert_eq!(plan.cells_per_face(), 128);
    assert_eq!(plan.total_cells(), 6 * 128 * 128);
    assert_eq!(plan.bytes(), 6 * 128 * 128 * 8);
    assert!((plan.cell_metres(WORLD_RADIUS) - 1_227.0).abs() < 2.0);
    assert!(plan.bytes() <= 1024 * 1024, "under 1 MiB");
    let small = ClimateGridPlan::for_radius(TEST_RADIUS);
    assert_eq!(small.cells_per_face(), 32);
    assert_eq!(small.bytes(), 6 * 32 * 32 * 8);
    assert!((small.cell_metres(TEST_RADIUS) - 2_000.0).abs() < 60.0);
    // The fixed grid builds within the low-end floor's time and memory: 4 threads and the same
    // grid as 1 thread, within the small fixed footprint.
    let built_one = WorldMap::with_climate_plan(SEED, 64, TEST_RADIUS, 1, small).0;
    let built_four = WorldMap::with_climate_plan(SEED, 64, TEST_RADIUS, 4, small).0;
    assert_eq!(built_one.climate_grid(), built_four.climate_grid());
    assert_eq!(built_four.climate_grid().size(), 32);
    assert_eq!(built_four.climate_grid().cells().len(), 6 * 32 * 32);
    // The weather at a place and time is identical under the low-end, default and ceiling
    // profiles: their differences are in WeatherPlan's map resolutions and refresh rates only.
    let dir = built_one.texel_direction(0, 16, 16);
    let time = WeatherTime::new(3, 0.625);
    let expected = Weather::from_map(&built_one).sample(dir, time);
    let profiles = [
        Profile::LOW_END,
        Profile {
            threads: 8,
            memory: 16 * GIB,
            video_memory: None,
            ray_queries: true,
        },
        Profile {
            threads: 16,
            memory: 32 * GIB,
            video_memory: None,
            ray_queries: true,
        },
    ];
    for profile in profiles {
        assert_eq!(ClimateGridPlan::for_radius(TEST_RADIUS), small);
        let map = WorldMap::with_climate_plan(
            SEED,
            64,
            TEST_RADIUS,
            profile.threads.max(1),
            ClimateGridPlan::for_radius(TEST_RADIUS),
        )
        .0;
        let weather = Weather::from_map(&map);
        assert_eq!(weather.sample(dir, time), expected, "{profile:?}");
        let weather_plan = WeatherPlan::for_machine(&profile);
        let camera = weather.around(dir, time, &weather_plan, 4);
        assert_eq!(
            camera.cell(0, 0),
            weather.sample(camera.direction_at(0, 0), time)
        );
        let planet = weather.planet_map(time, &weather_plan, 4);
        assert_eq!(
            planet.cell(0, 0, 0),
            weather.sample(planet.direction_at(0, 0, 0), time)
        );
    }
}

#[test]
fn the_weather_takes_the_climates_band_scale_from_the_maps_radius() {
    let plan = fixed_plan();
    for km in [50u32, 200] {
        let radius = planet_gen::world_map::scaling::radius_voxels(km);
        let map = WorldMap::with_climate_plan(SEED, 64, radius, 4, plan).0;
        let scale = Scaling::of(radius).climate;
        assert_ne!(scale, 1.0, "{km} km");
        let from_map = Weather::from_map(&map);
        let expected =
            Weather::new(SEED, f64::from(km), map.climate_grid().clone()).with_band_scale(scale);
        assert_eq!(from_map, expected, "{km} km");
    }
}

#[test]
fn the_weather_is_the_same_however_it_is_evaluated() {
    let w = weather();
    let time = WeatherTime::new(3, 0.625);
    let plan = WeatherPlan::for_machine(&Profile::LOW_END);
    let alone_map = w.around([1.0, 0.2, -0.3], time, &plan, 1);
    let expected = alone_map.content_hash();
    for threads in [4, machine::threads().max(8)] {
        let map = w.around([1.0, 0.2, -0.3], time, &plan, threads);
        assert_eq!(
            map.content_hash(),
            expected,
            "camera map at {threads} threads"
        );
        for j in 0..plan.camera_side() {
            for i in 0..plan.camera_side() {
                let direction = map.direction_at(i, j);
                assert_eq!(map.cell(i, j), w.sample(direction, time), "cell ({i}, {j})");
            }
        }
    }
    let alone_planet = w.planet_map(time, &plan, 1);
    let expected_planet = alone_planet.content_hash();
    for threads in [4, machine::threads().max(8)] {
        let planet = w.planet_map(time, &plan, threads);
        assert_eq!(
            planet.content_hash(),
            expected_planet,
            "planet map at {threads} threads"
        );
        for face in 0..6 {
            for j in (0..plan.planet_side()).step_by(7) {
                for i in (0..plan.planet_side()).step_by(7) {
                    let direction = planet.direction_at(face, i, j);
                    assert_eq!(planet.cell(face, i, j), w.sample(direction, time));
                }
            }
        }
    }
}

#[test]
fn the_weather_map_plans_have_a_floor_and_a_ceiling_from_the_machine() {
    let small = WeatherPlan::for_machine(&Profile::LOW_END);
    let mid = WeatherPlan::for_machine(&Profile {
        threads: 8,
        memory: 16 * GIB,
        video_memory: None,
        ray_queries: true,
    });
    let big = WeatherPlan::for_machine(&Profile {
        threads: 16,
        memory: 32 * GIB,
        video_memory: None,
        ray_queries: true,
    });
    assert_eq!(small, WeatherPlan::floor());
    assert_eq!(big, WeatherPlan::ceiling());
    assert!(small.camera_side() < mid.camera_side() && mid.camera_side() < big.camera_side());
    assert!(small.planet_side() < mid.planet_side() && mid.planet_side() < big.planet_side());
    assert!(small.update_interval_s() > mid.update_interval_s());
    assert!(mid.update_interval_s() > big.update_interval_s());
    assert_eq!(small.planet_update_interval_s(), 2.0);
    assert_eq!(mid.planet_update_interval_s(), 1.0);
    assert_eq!(big.planet_update_interval_s(), 0.5);
    assert!(small.planet_update_interval_s() > small.update_interval_s());
    assert!(mid.planet_update_interval_s() > mid.update_interval_s());
    assert!(big.planet_update_interval_s() > big.update_interval_s());
    assert!(small.camera_side() >= 32 && big.camera_side() <= 128);
    let w = weather();
    let time = WeatherTime::new(3, 0.5);
    for plan in [small, mid, big] {
        let map = w.around([0.3, 0.8, 0.5], time, &plan, 4);
        assert_eq!(map.side(), plan.camera_side());
        assert_eq!(
            map.cell_count(),
            (plan.camera_side() * plan.camera_side()) as usize
        );
        let planet = w.planet_map(time, &plan, 4);
        assert_eq!(planet.side(), plan.planet_side());
        assert_eq!(
            planet.cell_count(),
            6 * (plan.planet_side() as usize).pow(2)
        );
    }
}

#[test]
fn the_seeded_weather_meets_the_cover_and_rain_targets() {
    let w = weather();
    let grid = map().climate_grid();
    let size = grid.size();
    let mut categories: [Vec<[f64; 3]>; 4] = Default::default();
    let limit = 48;
    for face in 0..6 {
        for j in (0..size).step_by(2) {
            for i in (0..size).step_by(2) {
                let cell = grid.cell(face, i, j);
                let dir = grid.direction_at(face, i, j);
                let t = cell.temperature_celsius();
                let m = cell.moisture_share();
                let ocean = cell.family == planet_gen::world_map::Family::Ocean;
                let windward = cell.arriving_share() * cell.uplift_share();
                let kind = if !ocean && t > 18.0 && m > 0.62 {
                    Some(0) // wet tropics
                } else if !ocean
                    && (5.0..18.0).contains(&t)
                    && (0.42..0.78).contains(&m)
                    && windward < 0.25
                {
                    Some(1) // temperate moist, not a windward range
                } else if cell.family == planet_gen::world_map::Family::Range
                    && cell.uplift_share() > 0.2
                    && cell.arriving_share() > 0.45
                {
                    Some(2) // windward ranges
                } else if !ocean && m < 0.2 {
                    Some(3) // deserts and rain shadows
                } else {
                    None
                };
                if let Some(k) = kind
                    && categories[k].len() < limit
                {
                    categories[k].push(dir);
                }
            }
        }
    }
    assert!(
        categories.iter().all(|c| c.len() >= 8),
        "places per category: {:?}",
        categories.iter().map(Vec::len).collect::<Vec<_>>()
    );
    let times: Vec<WeatherTime> = (0..16u64)
        .map(|k| WeatherTime::new(3 + 2 * k, (k % 4) as f64 / 4.0 + 0.0625))
        .collect();
    let evaluate = |dirs: &[[f64; 3]]| -> Vec<planet_gen::weather::WeatherSample> {
        let mut out = Vec::new();
        for &dir in dirs {
            for &time in &times {
                out.push(w.sample(dir, time));
            }
        }
        out
    };
    let all_cells: Vec<[f64; 3]> = categories.iter().flatten().copied().collect();
    let all = evaluate(&all_cells);
    // Cover is the uniform Planet-wide mean: the Planet map's cells, over four dates of the Year.
    let cover_plan = WeatherPlan::with_sizes(32, 32, 2.0);
    let mut cover_sum = 0.0;
    let mut cover_count = 0usize;
    for date in [3u64, 7, 11, 15] {
        let map = w.planet_map(
            WeatherTime::new(date, 0.625),
            &cover_plan,
            machine::threads(),
        );
        for cell in map.cells() {
            cover_sum += cell.cover;
            cover_count += 1;
        }
    }
    let cover = cover_sum / cover_count as f64;
    assert!(
        (0.35..=0.46).contains(&cover),
        "mean cover {cover:.3} is not about 40%"
    );
    let rain =
        |s: &planet_gen::weather::WeatherSample| f64::from(s.precipitation >= PRECIPITATION_MIN);
    let kind_ok = |s: &planet_gen::weather::WeatherSample| {
        if s.precipitation >= PRECIPITATION_MIN {
            !matches!(s.precipitation_kind, Precipitation::None)
        } else {
            matches!(s.precipitation_kind, Precipitation::None)
        }
    };
    assert!(
        all.iter().all(kind_ok),
        "precipitation kind disagrees with the amount"
    );
    let fraction = |k: usize| {
        let samples = evaluate(&categories[k]);
        let r = samples.iter().map(rain).sum::<f64>() / samples.len() as f64;
        (r, samples)
    };
    let (wet, wet_samples) = fraction(0);
    let (temperate, temperate_samples) = fraction(1);
    let (windward, windward_samples) = fraction(2);
    let (desert, desert_samples) = fraction(3);
    println!(
        "cover {cover:.3}; rain fractions: wet tropics {wet:.3}, temperate {temperate:.3}, windward {windward:.3}, desert {desert:.3}"
    );
    assert!((0.15..=0.38).contains(&wet), "wet tropics rain {wet:.3}");
    assert!(
        (0.05..=0.16).contains(&temperate),
        "temperate rain {temperate:.3} is not about 10%"
    );
    assert!(
        (0.15..=0.38).contains(&windward),
        "windward rain {windward:.3}"
    );
    assert!(desert < 0.03, "desert rain {desert:.3}");
    assert!(
        wet > temperate * 1.4,
        "wet {wet:.3} against temperate {temperate:.3}"
    );
    assert!(
        windward > temperate * 1.3,
        "windward {windward:.3} against temperate {temperate:.3}"
    );
    // The windward ranges are cold: some of their precipitation is snow.
    let snow = windward_samples
        .iter()
        .filter(|s| matches!(s.precipitation_kind, Precipitation::Snow))
        .count();
    assert!(snow > 0, "the windward ranges have no snow");
    let _ = (wet_samples, temperate_samples, desert_samples);
}
