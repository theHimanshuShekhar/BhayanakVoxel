//! Measures the CPU Weather map's evaluation cost (`docs/clouds.md`, slice 3a of #331): the
//! weather map around the camera and the coarse Planet map at the floor, default and ceiling of
//! [`WeatherPlan`], on 1, 4 and all threads, with the process's CPU use and how many threads were
//! busy.
//!
//! `cargo run --release -p planet-gen --example weather_cost`
//!
//! The map is the test Planet's Climate grid at a fixed 32 cells a face (the Weather's own radius
//! is the real Planet's 320 km, as the systems' sizes are in kilometres), so the measure is of
//! the Weather's evaluation and not of building the world map.

use std::hint::black_box;
use std::time::Instant;

use machine::Profile;
use planet_gen::weather::{Weather, WeatherPlan, WeatherTime};
use planet_gen::world_map::{ClimateGridPlan, TEST_MAP_SIZE, TEST_RADIUS, WorldMap};

const SEED: u64 = 0xB4A7_A9AC;

/// The process's CPU ticks (user, system) from `/proc/self/stat`, Linux only (zeros elsewhere).
fn cpu_ticks() -> (u64, u64) {
    std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|s| {
            let rest = s.rsplit_once(')')?.1.to_string();
            let f: Vec<&str> = rest.split_whitespace().collect();
            Some((f.get(11)?.parse().ok()?, f.get(12)?.parse().ok()?))
        })
        .unwrap_or((0, 0))
}

/// Each live thread's CPU ticks, by thread id.
fn thread_ticks() -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else {
        return out;
    };
    for entry in dir.filter_map(Result::ok) {
        let path = entry.path();
        let id = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Ok(text) = std::fs::read_to_string(path.join("stat")) else {
            continue;
        };
        if let Some(rest) = text.rsplit_once(')').map(|(_, r)| r) {
            let f: Vec<&str> = rest.split_whitespace().collect();
            if let (Some(u), Some(s)) = (
                f.get(11).and_then(|v| v.parse::<u64>().ok()),
                f.get(12).and_then(|v| v.parse::<u64>().ok()),
            ) {
                out.push((id, u + s));
            }
        }
    }
    out
}

fn main() {
    let all = machine::threads();
    let map = WorldMap::with_climate_plan(
        SEED,
        TEST_MAP_SIZE,
        TEST_RADIUS,
        all,
        ClimateGridPlan::with_cells_per_face(32),
    )
    .0;
    let weather = Weather::new(SEED, 320.0, map.climate_grid().clone());
    let time = WeatherTime::new(3, 0.625);
    let center = [0.3, 0.8, -0.5];
    let mid = Profile {
        threads: 8,
        memory: 16 * machine::GIB,
        video_memory: None,
        ray_queries: true,
    };
    let plans = [
        ("floor", WeatherPlan::for_machine(&Profile::LOW_END)),
        ("default", WeatherPlan::for_machine(&mid)),
        (
            "ceiling",
            WeatherPlan::for_machine(&Profile {
                threads: 16,
                memory: 32 * machine::GIB,
                video_memory: None,
                ray_queries: true,
            }),
        ),
    ];
    let thread_counts = [1, 4, all];
    for (name, plan) in plans {
        println!(
            "{name}: camera {}x{} ({} km), planet {} a face, intervals {:.2} s camera / {:.2} s orbit",
            plan.camera_side(),
            plan.camera_side(),
            plan.camera_extent_km(),
            plan.planet_side(),
            plan.update_interval_s(),
            plan.planet_update_interval_s()
        );
        for threads in thread_counts {
            // Camera map: keep going until the window is long enough for a stable mean and a
            // measurable CPU sample (a 10 ms tick).
            let camera_began = Instant::now();
            let before_threads = thread_ticks();
            let (before_user, before_sys) = cpu_ticks();
            let mut hash = 0u64;
            let mut camera_runs = 0u32;
            while camera_runs < 4 || camera_began.elapsed().as_secs_f64() < 0.5 {
                let map = weather.around(center, time, &plan, threads);
                hash = black_box(map.content_hash());
                camera_runs += 1;
                if camera_runs >= 10_000 {
                    break;
                }
            }
            let camera_took = camera_began.elapsed().as_secs_f64();
            let camera_wall = camera_took * 1000.0 / f64::from(camera_runs);
            let (after_user, after_sys) = cpu_ticks();
            let cpu = (after_user.saturating_sub(before_user)
                + after_sys.saturating_sub(before_sys)) as f64
                / 100.0
                / camera_took.max(1e-9);
            let after_threads = thread_ticks();
            let busy = after_threads
                .iter()
                .filter(|(id, t)| {
                    before_threads
                        .iter()
                        .find(|(b, _)| b == id)
                        .is_some_and(|(_, b)| t.saturating_sub(*b) > 0)
                })
                .count();

            // The coarse Planet map is dearer, so fewer runs.
            let planet_began = Instant::now();
            let (before_user, before_sys) = cpu_ticks();
            let mut planet_runs = 0u32;
            while planet_runs < 2 || planet_began.elapsed().as_secs_f64() < 0.5 {
                let planet = weather.planet_map(time, &plan, threads);
                hash = black_box(planet.content_hash());
                planet_runs += 1;
                if planet_runs >= 10_000 {
                    break;
                }
            }
            let planet_took = planet_began.elapsed().as_secs_f64();
            let planet_wall = planet_took * 1000.0 / f64::from(planet_runs);
            let (after_user, after_sys) = cpu_ticks();
            let planet_cpu = (after_user.saturating_sub(before_user)
                + after_sys.saturating_sub(before_sys)) as f64
                / 100.0
                / planet_took.max(1e-9);
            println!(
                "  {threads:2} threads: camera {camera_wall:7.3} ms/map (cpu {cpu:4.2} cores, {busy} threads busy), planet {planet_wall:8.3} ms/map (cpu {planet_cpu:4.2} cores), hash {hash:016x}"
            );
        }
    }
}
