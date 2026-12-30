//! The water cases of `client bench --water` (#366, `docs/water.md`, "Testing and look-dev"): the
//! Primary frame timed from a river, a lake shore, a sea shore and a fall, so that the tickets
//! that draw the water (3a, 2, 3b) have their before-numbers.
//!
//! Each case is a place that the look-dev tour's searches find on the home 100 km Planet (the river
//! mouth, the lake and the cliff coast; the fall is a river texel whose water has the entry's fall
//! flag), built as the tour builds it (the level 0 ring, the Guard, the rings' bricks) and drawn as
//! the player's frame is (the upscaled Primary with the denoiser) from one still camera, the water
//! time held. Nothing is gated: the owner's policy of 2026-12-10 records perf and does not block on
//! it. The report has the whole frame's GPU time and the wall time with its p99, and **every pass's
//! mean**, so the `water` pass that ticket 3b adds is in the cases' lines with no change here.
//!
//! The cases also say what the side table held at the place: its entries and bytes.

use std::error::Error;
use std::time::Instant;

use planet_gen::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WorldMap};
use serde::Serialize;

use super::lookdev::tour::{Settings, World, place, water_cases};
use super::stats::Stats;

/// Frames timed in a case, and drawn first to settle the denoiser's history and the clocks.
pub const FRAMES: u32 = 60;
pub const WARMUP: u32 = 32;
/// The same for `--short`, a smoke test whose times mean nothing.
pub const SHORT_FRAMES: u32 = 4;
pub const SHORT_WARMUP: u32 = 2;

/// The water time every case is drawn at, in seconds: held, so that cases compare.
pub const WATER_TIME: f64 = 0.0;

/// What one pass cost in a case.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PassReport {
    pub name: String,
    pub stats: Stats,
}

/// What one case measured, or why it could not.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CaseReport {
    pub name: String,
    /// What the search found, or why it did not (`missing`).
    pub found: Option<String>,
    pub missing: Option<String>,
    pub frames: u32,
    /// The side table's entries and bytes, held at the place (the ring, the Guard and the bricks
    /// the rings asked for).
    pub water_entries: usize,
    pub water_entry_bytes: usize,
    /// The water tier's D in metres, the bricks the scene draws at the place (each is a box on the
    /// hardware path), and the MiB of the scene's two buffers in use (ADR 0014, ticket 3a).
    pub water_depth_m: f64,
    pub drawn_bricks: usize,
    pub scene_used_mib: f64,
    /// The whole profiler frame's GPU time, and each pass's.
    pub gpu_total: Stats,
    pub passes: Vec<PassReport>,
    /// The frames' wall time, with the 99th percentile (nearest rank).
    pub frame_ms: Stats,
    pub frame_p99_ms: Option<f64>,
}

impl CaseReport {
    fn missing(name: &str, why: String) -> Self {
        Self {
            name: name.to_string(),
            found: None,
            missing: Some(why),
            frames: 0,
            water_entries: 0,
            water_entry_bytes: 0,
            water_depth_m: 0.0,
            drawn_bricks: 0,
            scene_used_mib: 0.0,
            gpu_total: Stats::of(&[]),
            passes: Vec::new(),
            frame_ms: Stats::of(&[]),
            frame_p99_ms: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WaterReport {
    pub profile: String,
    pub low_end: bool,
    pub water_time: f64,
    /// Whether the device can time passes. Without it every pass has no samples, and that is no
    /// bug.
    pub gpu_timestamps: bool,
    pub cases: Vec<CaseReport>,
}

/// The 99th percentile of `times` by nearest rank.
fn p99(times: &[f64]) -> Option<f64> {
    if times.is_empty() {
        return None;
    }
    let mut sorted = times.to_vec();
    sorted.sort_by(f64::total_cmp);
    Some(sorted[(sorted.len() * 99).div_ceil(100) - 1])
}

/// The MiB that `(refs, data)` words of the scene's two buffers are.
fn scene_mib((refs, data): (usize, usize)) -> f64 {
    ((refs + data) * 4) as f64 / (1 << 20) as f64
}

fn fmt(ms: Option<f64>) -> String {
    ms.map_or_else(|| "n/a".to_string(), |v| format!("{v:.2}"))
}

/// Runs the cases at the output resolution `size`. `short` is the smoke test on the test Planet.
pub fn run(size: (u32, u32), short: bool) -> Result<WaterReport, Box<dyn Error>> {
    let (frames, warmup) = if short {
        (SHORT_FRAMES, SHORT_WARMUP)
    } else {
        (FRAMES, WARMUP)
    };
    let profile = machine::profile();
    let (planet, guard_first) = if short {
        let map = WorldMap::with_radius(crate::SEED, TEST_MAP_SIZE, TEST_RADIUS);
        (crate::planet_of(map), crate::loader::GUARD_FIRST + 2)
    } else {
        eprintln!("water: making the world map (about 25 s)...");
        let (map, _) = crate::world_map();
        (crate::planet_of(map), crate::loader::GUARD_FIRST)
    };
    let world = World::new(&planet, machine::bulk_threads());
    let places = water_cases(&world);
    eprintln!("water: {} cases, {frames} frames each", places.len());
    let settings = Settings {
        size,
        weather: render::Weather::Clear,
        water_time: WATER_TIME,
        water_wind: None,
        water_tier: None,
        specular_tier: None,
        d0_shift: 0,
        date: render::daylight::PINNED_DATE,
        short: false,
    };
    let mut cases = Vec::new();
    let mut gpu_timestamps = false;
    for (name, found) in places {
        let found = match found {
            Ok(found) => found,
            Err(why) => {
                eprintln!("  {name:<11} MISSING: {why}");
                cases.push(CaseReport::missing(name, why));
                continue;
            }
        };
        let began = Instant::now();
        let mut placed = place(&planet, &world, &found, guard_first, &settings)?;
        let built = began.elapsed().as_secs_f64();
        gpu_timestamps = placed.gpu.timers_supported();
        // A series keeps its values only when asked to: without this every pass and the total
        // read back as no samples, whatever the GPU timed (#368).
        placed.gpu.set_keep_history(true);
        for _ in 0..warmup {
            placed.gpu.draw_upscaled(&placed.camera);
        }
        let mut wall = Vec::with_capacity(frames as usize);
        for _ in 0..frames {
            let began = Instant::now();
            placed.gpu.draw_upscaled(&placed.camera);
            wall.push(began.elapsed().as_secs_f64() * 1e3);
        }
        let tail = |h: &[f64]| h[h.len().saturating_sub(frames as usize)..].to_vec();
        let total = tail(placed.gpu.timings().total().history());
        let passes: Vec<PassReport> = placed
            .gpu
            .timings()
            .passes()
            .iter()
            .map(|p| PassReport {
                name: p.name.to_string(),
                stats: Stats::of(&tail(p.times.history())),
            })
            .collect();
        let frame_p99 = p99(&wall);
        eprintln!(
            "  {name:<11} gpu {} ms, frame p99 {} ms, {} water entries ({} B), {} bricks drawn, scene {:.1} MiB, place built in {built:.0} s",
            fmt(Stats::of(&total).mean_ms),
            fmt(frame_p99),
            placed.water_entries,
            placed.water_bytes,
            placed.drawn_bricks,
            scene_mib(placed.scene_words),
        );
        cases.push(CaseReport {
            name: name.to_string(),
            found: Some(found.note),
            missing: None,
            frames,
            water_entries: placed.water_entries,
            water_entry_bytes: placed.water_bytes,
            water_depth_m: planet.water_reach_metres(),
            drawn_bricks: placed.drawn_bricks,
            scene_used_mib: scene_mib(placed.scene_words),
            gpu_total: Stats::of(&total),
            passes,
            frame_ms: Stats::of(&wall),
            frame_p99_ms: frame_p99,
        });
    }
    Ok(WaterReport {
        profile: profile.describe(),
        low_end: profile.is_low_end(),
        water_time: WATER_TIME,
        gpu_timestamps,
        cases,
    })
}

#[cfg(test)]
mod tests {
    use planet_gen::planet::Planet;

    use super::super::lookdev::tour::build;
    use super::*;

    #[test]
    fn the_99th_percentile_is_the_nearest_rank() {
        assert_eq!(p99(&[]), None);
        assert_eq!(p99(&[3.0]), Some(3.0));
        let times: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(p99(&times), Some(99.0));
    }

    #[test]
    fn a_case_that_is_not_found_says_why_and_has_no_numbers() {
        let case = CaseReport::missing("fall", "no drop".into());
        assert_eq!(case.missing.as_deref(), Some("no drop"));
        assert_eq!((case.frames, case.passes.len()), (0, 0));
        assert_eq!(case.frame_p99_ms, None);
    }

    /// The four cases on the test Planet, small: it needs a GPU (lavapipe in CI), so
    /// `windows-tests` skips it by name like the tour's. Each case is found or says why not, and the
    /// report names all four in order. The real Planet's numbers are the 4090's.
    #[test]
    fn a_short_run_reports_the_four_cases_found_or_missing() {
        let report = run((64, 36), true).unwrap();
        eprintln!("GPU timestamps on this device: {}", report.gpu_timestamps);
        let names: Vec<&str> = report.cases.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["river", "lake shore", "sea shore", "fall"]);
        for case in &report.cases {
            assert_eq!(
                case.found.is_some(),
                case.missing.is_none(),
                "{}",
                case.name
            );
            if case.found.is_some() {
                assert_eq!(case.frames, SHORT_FRAMES);
                assert_eq!(case.frame_ms.samples, SHORT_FRAMES as usize);
                // The GPU's times are in the report whenever the device can take them: the
                // cases had every pass at 0 samples on the 4090 (#368).
                if report.gpu_timestamps {
                    assert!(case.gpu_total.samples > 0, "{}: no total", case.name);
                    assert!(
                        case.passes.iter().any(|p| p.stats.samples > 0),
                        "{}: no pass was timed",
                        case.name
                    );
                }
            }
        }
    }

    /// What the scene draws at each place on the test Planet, for no reach, the floor's and the
    /// ceiling's: the bed within D of the water is drawn (ADR 0014, ticket 3a), so a place that
    /// has water draws more with the reach, and never fewer, and the ceiling's draws at least the
    /// floor's. The same twice. No GPU is touched. Prints the counts (the PR's numbers).
    #[test]
    #[ignore = "builds the scene at four places three times: about 8 minutes in a debug build; `cargo test --release -p client --bin client -- --ignored --nocapture the_bed_within_reach`"]
    fn the_bed_within_reach_adds_drawn_bricks_at_the_places_with_water_and_the_ceiling_adds_more() {
        let counts = |metres: f64| -> Vec<(&'static str, Option<(usize, usize)>)> {
            let map = WorldMap::with_radius(crate::SEED, TEST_MAP_SIZE, TEST_RADIUS);
            let planet = Planet::new(map).with_water_reach(metres);
            let world = World::new(&planet, machine::bulk_threads());
            water_cases(&world)
                .into_iter()
                .map(|(name, found)| {
                    let drawn = found.ok().map(|found| {
                        let env = Settings {
                            size: (64, 36),
                            weather: render::Weather::Clear,
                            water_time: WATER_TIME,
                            water_wind: None,
                            water_tier: None,
                            specular_tier: None,
                            d0_shift: 0,
                            date: render::daylight::PINNED_DATE,
                            short: false,
                        };
                        let (_, scene) = build(
                            &planet,
                            &world,
                            &found,
                            crate::loader::GUARD_FIRST + 2,
                            &env,
                        )
                        .unwrap();
                        let bricks = (0..render::lod::LEVELS)
                            .map(|l| scene.level_bricks(l))
                            .sum();
                        (bricks, scene.used_words().map_or(0, |(r, d)| r + d))
                    });
                    (name, drawn)
                })
                .collect()
        };
        let (none, floor, ceiling) = (counts(0.0), counts(2.0), counts(8.0));
        assert_eq!(counts(2.0), floor, "the same twice");
        eprintln!(
            "drawn bricks and words, no reach: {none:?}\nfloor: {floor:?}\nceiling: {ceiling:?}"
        );
        let mut more = 0;
        for ((a, b), c) in none.iter().zip(&floor).zip(&ceiling) {
            if let (Some(a), Some(b), Some(c)) = (a.1, b.1, c.1) {
                assert!(a.0 <= b.0 && b.0 <= c.0, "{}: {a:?} {b:?} {c:?}", a.0);
                more += usize::from(c.0 > a.0);
            }
        }
        assert!(
            more > 0,
            "no place draws more bricks with the reach: {none:?} {ceiling:?}"
        );
    }
}
