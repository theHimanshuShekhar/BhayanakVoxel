//! The Weather model on the CPU (`docs/clouds.md`, slice 3a): the Climate grid, the base weather
//! map and the travelling Weather systems. Determinism at 1, 4 and all threads, the statistical
//! targets, and the floor and ceiling of the plans.

use std::sync::OnceLock;

use machine::{GIB, Profile};
use planet_gen::weather::{Precipitation, Weather, WeatherPlan, WeatherTime};
use planet_gen::world_map::{ClimateGridPlan, TEST_RADIUS, WORLD_RADIUS, WorldMap};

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
    // The test map is the real Planet's surface at an eighth of its radius; the Weather's systems
    // are the 320 km Planet's sizes, so that the statistics are of the model at its real scale.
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
fn the_climate_grid_plans_have_a_floor_and_a_ceiling_from_the_machine() {
    let small = Profile {
        threads: 4,
        memory: 5 * GIB,
        video_memory: Some(4 * GIB),
        ray_queries: false,
    };
    let mid = Profile {
        threads: 8,
        memory: 16 * GIB,
        video_memory: None,
        ray_queries: true,
    };
    let big = Profile {
        threads: 16,
        memory: 32 * GIB,
        video_memory: None,
        ray_queries: true,
    };
    let floor = ClimateGridPlan::for_machine(&small, WORLD_RADIUS);
    let middle = ClimateGridPlan::for_machine(&mid, WORLD_RADIUS);
    let ceiling = ClimateGridPlan::for_machine(&big, WORLD_RADIUS);
    assert_eq!(
        floor,
        ClimateGridPlan::for_machine(&Profile::LOW_END, WORLD_RADIUS)
    );
    assert_eq!(floor.cells_per_face(), 128);
    assert_eq!(middle.cells_per_face(), 256);
    assert_eq!(ceiling.cells_per_face(), 512);
    assert!(floor.bytes() < middle.bytes() && middle.bytes() < ceiling.bytes());
    let cell_m = |p: ClimateGridPlan| p.cell_metres(WORLD_RADIUS);
    assert!(
        (cell_m(floor) - 4.0 * 1000.0).abs() < 120.0,
        "{}",
        cell_m(floor)
    );
    assert!(
        (cell_m(middle) - 2.0 * 1000.0).abs() < 60.0,
        "{}",
        cell_m(middle)
    );
    assert!(
        (cell_m(ceiling) - 1.0 * 1000.0).abs() < 30.0,
        "{}",
        cell_m(ceiling)
    );
    // Both ends of the plan build a map and a Weather without failing, within their extent.
    for (profile, cells) in [(&small, 16u32), (&big, 64)] {
        let plan = ClimateGridPlan::for_machine(profile, TEST_RADIUS);
        assert_eq!(plan.cells_per_face(), cells);
        let built = WorldMap::with_climate_plan(SEED, 64, TEST_RADIUS, 4, plan).0;
        assert_eq!(built.climate_grid().size(), cells);
        assert_eq!(
            built.climate_grid().cells().len(),
            6 * (cells as usize).pow(2)
        );
        let w = Weather::from_map(&built);
        let sample = w.sample(
            built.texel_direction(0, cells / 2, cells / 2),
            WeatherTime::new(3, 0.5),
        );
        assert!(sample.cover.is_finite() && (0.0..=1.0).contains(&sample.cover));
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
    assert!(small.camera_side() >= 32 && big.camera_side() <= 128);
    // The camera map covers the extent the plan says, at the resolution it says.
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

fn mean_of(
    samples: &[planet_gen::weather::WeatherSample],
    pick: impl Fn(&planet_gen::weather::WeatherSample) -> f64,
) -> f64 {
    samples.iter().map(pick).sum::<f64>() / samples.len().max(1) as f64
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
    let cover = mean_of(&all, |s| s.cover);
    assert!(
        (0.30..=0.50).contains(&cover),
        "mean cover {cover:.3} is not about 40%"
    );
    let rain = |s: &planet_gen::weather::WeatherSample| f64::from(s.precipitation > 0.05);
    let kind_ok = |s: &planet_gen::weather::WeatherSample| {
        if s.precipitation > 0.0 {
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
        (0.04..=0.18).contains(&temperate),
        "temperate rain {temperate:.3}"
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
