//! The cloud cases of `client bench --clouds` (#335, slice 1a of `docs/clouds.md`): the Primary view's
//! cloud pass timed from the places where it is most or least work, under a Weather override.
//!
//! Each case is a still camera (it sways a little, so that the pass's history is reprojected and not
//! just kept), a regime and a cover, drawn as the player's frame is (the upscaled Primary with the
//! denoiser) with the Weather's time held. The cases are the ones of `docs/clouds.md`, "The gates":
//!
//! - `broken-cumulus`: from the ground, a fair sky of cumulus at its own cover;
//! - `overcast`: from the ground, a stratocumulus deck at nearly full cover under the cirrus (two
//!   layers, so the pass's most marching from the ground);
//! - `inside`: in the middle of a cumulus layer, where every ray starts in cloud;
//! - `peak`: from a peak above a sea of clouds, looking down at its top;
//! - `gap`: between a deck and the cirrus over it, looking at both;
//! - `towers`: from the ground, towers with anvils up to 6.5 km (the layer with the most to march);
//! - `orbit`: from 400 km up, looking at the Planet's limb under cumulus.
//!
//! **What is held:** the `clouds` pass's mean over a case's frames at most [`CloudBudgets::mean_ms`]
//! (2.0 ms on the default profile) or [`CloudBudgets::low_end_mean_ms`] (0.25 ms of floor work under
//! `--profile low-end`), and the case's frame p99 at most [`CloudBudgets::frame_p99_ms`] (the
//! real-time mode's 16.7 ms). Both are the budgets file's `[clouds]` table.
//!
//! The cases are drawn from the real Planet's heights over the sky, where the bench's scene (the test
//! Planet at the origin) is out of view: every ray is a sky ray, which is the pass's most work (a ray
//! that hits ground is marched less far), so the times are an upper bound of a frame with ground in it
//! (the surface hit path is held by the render tests). The counters of a diagnostic frame (outside the timed ones) say what the march did: steps a ray, the
//! worst ray, and how many pixels of the history the depth check threw away.

use std::error::Error;
use std::time::Instant;

use render::clouds::Counters;
use render::{Offscreen, Regime, Weather, WeatherOverride};
use serde::Serialize;

use super::budget::{CloudBudgets, Status, status};
use super::path::{CameraPath, Keyframe};
use super::stats::Stats;

/// Frames timed in a case, and drawn before them to settle the history and the clocks (the clouds'
/// history takes a whole period of the 4 x 4 jitter to fill).
pub const FRAMES: u32 = 90;
pub const WARMUP: u32 = 24;
/// The same for `--short`, a smoke test whose times mean nothing.
pub const SHORT_FRAMES: u32 = 6;
pub const SHORT_WARMUP: u32 = 17;

/// A place to look at the Weather from.
#[derive(Clone, Copy, Debug)]
pub struct Case {
    pub name: &'static str,
    pub regime: Regime,
    /// The cover the override says (`None`: the regime's own).
    pub cover: Option<f32>,
    /// The camera's height above sea level, in metres, straight above the pole.
    pub height_m: f64,
    /// Degrees above (negative below) the horizon.
    pub pitch_deg: f64,
}

pub const CASES: [Case; 7] = [
    Case {
        name: "broken-cumulus",
        regime: Regime::Cumulus,
        cover: None,
        height_m: 2.0,
        pitch_deg: 12.0,
    },
    Case {
        name: "overcast",
        regime: Regime::Deck,
        cover: Some(0.95),
        height_m: 2.0,
        pitch_deg: 25.0,
    },
    Case {
        name: "inside",
        regime: Regime::Cumulus,
        cover: Some(0.6),
        height_m: 1000.0,
        pitch_deg: 4.0,
    },
    Case {
        name: "peak",
        regime: Regime::Sea,
        cover: None,
        height_m: 1500.0,
        pitch_deg: -8.0,
    },
    Case {
        name: "gap",
        regime: Regime::Deck,
        cover: Some(0.8),
        height_m: 2800.0,
        pitch_deg: 12.0,
    },
    Case {
        name: "towers",
        regime: Regime::Tower,
        cover: Some(0.5),
        height_m: 2.0,
        pitch_deg: 10.0,
    },
    Case {
        name: "orbit",
        regime: Regime::Cumulus,
        cover: Some(0.5),
        height_m: 400_000.0,
        pitch_deg: -72.0,
    },
];

/// The Planet's sea level and the Weather it has, for a case: the Weather is the override with the
/// time held at 0.
fn weather_of(case: &Case) -> Weather {
    let w = WeatherOverride::new(case.regime);
    Weather::Override(w.with_cover(case.cover.unwrap_or(case.regime.default_cover())))
}

/// The case's path: from its place to a place a few metres off (the camera sways, so the history is
/// reprojected), at `sea_level` Voxels from the Planet's centre, over the +y pole.
pub fn path_of(case: &Case, sea_level: f64) -> CameraPath {
    let metres = brick_store::VOXELS_PER_METRE;
    let y = sea_level + case.height_m * metres;
    let (sin, cos) = case.pitch_deg.to_radians().sin_cos();
    let key = |x: f64, yaw_z: f64| Keyframe {
        position: [x, y, 0.0],
        target: [x, y + 1000.0 * sin, yaw_z - 1000.0 * cos],
    };
    CameraPath::new(vec![key(0.0, 0.0), key(2.0 * metres, 200.0)])
}

/// The passes that are the clouds' cost: the march over the lit image, the shadow map's fill and the
/// sky table's composite. `passes[clouds]` is their sum.
const CLOUD_PASSES: [&str; 3] = ["clouds", "cloud_shadow", "cloud_sky"];

/// What one case measured.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CaseReport {
    pub name: String,
    pub regime: String,
    pub cover: f32,
    pub height_m: f64,
    pub pitch_deg: f64,
    pub frames: u32,
    /// `passes[clouds]`: what the clouds cost a frame over the frames, and its status against the
    /// limit. Since #336 it is the sum, frame by frame, of the march (`clouds_march`), the shadow
    /// map's fill (`shadow_fill`) and the sky table's composite (`sky_composite`); the cloud shadows'
    /// apply is a few instructions inside the lit image's own passes and is not a pass of its own
    /// (`docs/perf/resource-audit.md`).
    pub clouds_pass: Stats,
    pub clouds_status: Status,
    /// The march, the history's resolve, the composite and the copy: the `clouds` pass alone.
    pub clouds_march: Stats,
    /// `shadow fill ms` (#336): the `cloud_shadow` pass, the rows a frame fills of the shadow map's
    /// next generation (mean, p95, and the worst frame in `max_ms`). A whole generation is this over
    /// the share of its rows a frame fills (`ShadowReport::rows_per_frame`).
    pub shadow_fill: Stats,
    /// The `cloud_sky` pass: the clouds over black in the sun-free sky table, and its sampling
    /// distribution made again.
    pub sky_composite: Stats,
    /// The whole profiler frame's GPU time.
    pub gpu_total: Stats,
    /// The frames' wall time, in ms, with the 99th percentile (nearest rank), which is held to the
    /// frame limit.
    pub frame_ms: Stats,
    pub frame_p99_ms: Option<f64>,
    pub frame_p99_status: Status,
    /// What the march did in a diagnostic frame after the timed ones (null if the counters could not
    /// be read): marched rays, the mean steps of a ray that met a layer and the worst ray's, the
    /// pixels of the cloud history that were valid, clamped, thrown away because the cloud's front
    /// depth moved (`history_depth_rejected`) or new, and the pixels that had cloud in them.
    pub counters: Option<CountersReport>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CountersReport {
    pub marched_pixels: u32,
    pub rays: u32,
    pub steps_per_ray_mean: Option<f64>,
    pub steps_per_ray_worst: u32,
    pub history_valid: u32,
    pub history_clamped: u32,
    pub history_depth_rejected: u32,
    pub history_new: u32,
    pub cloud_pixels: u32,
    pub rays_starting_inside: u32,
    /// Marched radiances that were not finite and were dropped: always 0.
    pub bad: u32,
}

impl CountersReport {
    fn of(c: &Counters) -> Self {
        Self {
            marched_pixels: c.raw[Counters::PIXELS],
            rays: c.raw[Counters::RAYS],
            steps_per_ray_mean: c.steps_per_ray(),
            steps_per_ray_worst: c.raw[Counters::STEPS_MAX],
            history_valid: c.raw[Counters::HIST_VALID],
            history_clamped: c.raw[Counters::HIST_CLAMPED],
            history_depth_rejected: c.raw[Counters::HIST_DEPTH_REJECT],
            history_new: c.raw[Counters::HIST_NEW],
            cloud_pixels: c.raw[Counters::CLOUD_PIXELS],
            rays_starting_inside: c.raw[Counters::INSIDE],
            bad: c.raw[Counters::BAD],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CloudsReport {
    /// What the profile was: the limit that applied follows from it.
    pub profile: String,
    pub low_end: bool,
    /// The tier the pass ran at (see `render::CloudTier`).
    pub tier: TierReport,
    /// The limits held, from the budgets' `[clouds]` table: the pass's mean (the profile's own) and
    /// the frame p99.
    pub mean_limit_ms: f64,
    pub frame_p99_limit_ms: f64,
    pub cases: Vec<CaseReport>,
    /// Bytes of GPU memory the clouds hold.
    pub bytes: u64,
    pub gates: CloudGates,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TierReport {
    pub block: u32,
    pub octaves: u32,
    pub density_cache: bool,
    /// The Beer shadow map (null where the tier has none): size, cascades and what they cost in
    /// memory.
    pub shadow: Option<ShadowReport>,
    pub near_steps: u32,
    pub light_steps: u32,
}

/// The shadow map a tier has (`render::cloud_shadow::ShadowPlan`), from the machine's profile and
/// the measured fill: floor 256² of one cascade, ceiling up to three cascades of 512².
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ShadowReport {
    /// Texels on a side of a cascade, and the cascades.
    pub size: u32,
    pub cascades: u32,
    /// Frames a generation is filled over, and the rows a frame fills of its `total_rows`.
    pub fill_frames: u32,
    pub rows_per_frame: u32,
    pub total_rows: u32,
    /// GPU bytes of both generations of every cascade.
    pub bytes: u64,
    /// Texels' side in the finest cascade, in metres.
    pub finest_texel_m: f32,
}

impl ShadowReport {
    fn of(plan: &render::cloud_shadow::ShadowPlan) -> Self {
        Self {
            size: plan.size,
            cascades: plan.cascades,
            fill_frames: plan.fill_frames,
            rows_per_frame: plan.rows_per_frame(),
            total_rows: plan.total_rows(),
            bytes: plan.bytes(),
            finest_texel_m: plan.finest_texel_m(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CloudGates {
    /// What is over (or could not be checked): `case: what`.
    pub over: Vec<String>,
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

/// The last `n` times of the pass `name`, in ms (none if it has none: it never ran, or the GPU
/// cannot time passes).
fn pass_tail(gpu: &Offscreen, name: &str, n: usize) -> Vec<f64> {
    gpu.timings()
        .passes()
        .iter()
        .find(|p| p.name == name)
        .map(|p| {
            let h = p.times.history();
            h[h.len().saturating_sub(n)..].to_vec()
        })
        .unwrap_or_default()
}

/// The last `n` frames' times of the passes `names` added up frame by frame (the clouds' work is in
/// three passes, and a profiler frame names a pass once). The tails are aligned at their ends: a pass
/// that has fewer samples than another is missing its earliest frames and not its latest.
fn summed_tail(gpu: &Offscreen, names: &[&str], n: usize) -> Vec<f64> {
    let tails: Vec<Vec<f64>> = names.iter().map(|name| pass_tail(gpu, name, n)).collect();
    let len = tails.iter().map(Vec::len).max().unwrap_or(0);
    (0..len)
        .map(|k| {
            tails
                .iter()
                .filter(|t| k + t.len() >= len)
                .map(|t| t[k + t.len() - len])
                .sum()
        })
        .collect()
}

/// Runs the cases on `gpu`, whose ground level is `sea_level` Voxels (set by the caller); the
/// Weather is left clear.
pub fn run(
    gpu: &mut Offscreen,
    sea_level: f64,
    short: bool,
    budgets: &CloudBudgets,
) -> Result<CloudsReport, Box<dyn Error>> {
    let (frames, warmup) = if short {
        (SHORT_FRAMES, SHORT_WARMUP)
    } else {
        (FRAMES, WARMUP)
    };
    let profile = machine::profile();
    let low_end = profile.is_low_end();
    let mean_limit = if low_end {
        budgets.low_end_mean_ms
    } else {
        budgets.mean_ms
    };
    let tier = gpu.cloud_tier();
    eprintln!(
        "clouds: {} cases, {frames} frames each (limit {mean_limit} ms of pass, {} ms frame p99, {})",
        CASES.len(),
        budgets.frame_p99_ms,
        if low_end {
            "low-end profile"
        } else {
            "default profile"
        },
    );
    gpu.set_cloud_counters(false);
    let mut cases = Vec::new();
    let mut over = Vec::new();
    for case in CASES {
        let weather = weather_of(&case);
        gpu.set_weather(weather);
        let path = path_of(&case, sea_level);
        let first = path.camera_at(0, frames);
        // A new view starts a new history: draw the settle frames at the first camera.
        for _ in 0..warmup {
            gpu.draw_upscaled(&first);
        }
        let mut wall = Vec::with_capacity(frames as usize);
        for frame in 0..frames {
            let camera = path.camera_at(frame, frames);
            let began = Instant::now();
            gpu.draw_upscaled(&camera);
            wall.push(began.elapsed().as_secs_f64() * 1e3);
        }
        let pass = summed_tail(gpu, &CLOUD_PASSES, frames as usize);
        let march = pass_tail(gpu, "clouds", frames as usize);
        let fill = pass_tail(gpu, "cloud_shadow", frames as usize);
        let sky = pass_tail(gpu, "cloud_sky", frames as usize);
        let total = gpu.timings().total().history();
        let total = total[total.len().saturating_sub(frames as usize)..].to_vec();
        // The diagnostic frames, after the timed ones: atomics are not in a timed frame.
        gpu.set_cloud_counters(true);
        let last = path.camera_at(frames - 1, frames);
        gpu.draw_upscaled(&last);
        gpu.draw_upscaled(&last);
        let counters = gpu.read_cloud_counters().map(|c| CountersReport::of(&c));
        gpu.set_cloud_counters(false);

        let clouds_pass = Stats::of(&pass);
        let shadow_fill = Stats::of(&fill);
        let clouds_status = status(Some(mean_limit), clouds_pass.mean_ms);
        let frame_p99 = p99(&wall);
        let frame_p99_status = status(Some(budgets.frame_p99_ms), frame_p99);
        let cover = weather_cover(&weather);
        eprintln!(
            "  {:<15} clouds {} ms (shadow fill {} ms, worst {}), frame p99 {} ms, steps/ray {} (worst {}), depth-rejected {}",
            case.name,
            fmt(clouds_pass.mean_ms),
            fmt(shadow_fill.mean_ms),
            fmt(shadow_fill.max_ms),
            fmt(frame_p99),
            fmt(counters.as_ref().and_then(|c| c.steps_per_ray_mean)),
            counters.as_ref().map_or(0, |c| c.steps_per_ray_worst),
            counters.as_ref().map_or(0, |c| c.history_depth_rejected),
        );
        if clouds_status.fails() {
            over.push(format!(
                "{}: passes[clouds] {} ms against {mean_limit} ms",
                case.name,
                fmt(clouds_pass.mean_ms)
            ));
        }
        if frame_p99_status.fails() {
            over.push(format!(
                "{}: frame p99 {} ms against {} ms",
                case.name,
                fmt(frame_p99),
                budgets.frame_p99_ms
            ));
        }
        cases.push(CaseReport {
            name: case.name.to_string(),
            regime: case.regime.name().to_string(),
            cover,
            height_m: case.height_m,
            pitch_deg: case.pitch_deg,
            frames,
            clouds_pass,
            clouds_status,
            clouds_march: Stats::of(&march),
            shadow_fill,
            sky_composite: Stats::of(&sky),
            gpu_total: Stats::of(&total),
            frame_ms: Stats::of(&wall),
            frame_p99_ms: frame_p99,
            frame_p99_status,
            counters,
        });
    }
    let bytes = gpu.cloud_bytes();
    // The plan the last frame ran (the frames a generation takes follow the measured fill).
    let plan = gpu.cloud_shadow_stats().map(|s| s.plan).or(tier.shadow);
    gpu.set_weather(Weather::Clear);
    Ok(CloudsReport {
        profile: profile.describe(),
        low_end,
        tier: TierReport {
            block: tier.block,
            octaves: tier.octaves,
            density_cache: tier.density_cache,
            shadow: plan.as_ref().map(ShadowReport::of),
            near_steps: tier.near_steps,
            light_steps: tier.light_steps,
        },
        mean_limit_ms: mean_limit,
        frame_p99_limit_ms: budgets.frame_p99_ms,
        cases,
        bytes,
        gates: CloudGates { over },
    })
}

fn weather_cover(weather: &Weather) -> f32 {
    match weather {
        Weather::Override(w) => w.cover,
        Weather::Clear => 0.0,
    }
}

fn fmt(v: Option<f64>) -> String {
    v.map_or("n/a".into(), |v| format!("{v:.3}"))
}

/// The cloud phase's exit status: 2 if a gate is over (or could not be checked), unless `no_fail`.
pub fn exit_code(report: &CloudsReport, no_fail: bool) -> u8 {
    if !no_fail && !report.gates.over.is_empty() {
        super::budget::EXIT_OVER_BUDGET
    } else {
        0
    }
}

/// The exit status of the cloud phase for a run: `asked` is whether `--clouds` was given and `report`
/// is what ran. **Cases that were asked for and did not run are a failure**, the same status as a
/// gate that is over: nothing checked the `[clouds]` gates, and a run that exits 0 with `clouds`
/// null would pass a PR that never measured them. `no_fail` (report only) silences both.
pub fn phase_exit_code(asked: bool, report: Option<&CloudsReport>, no_fail: bool) -> u8 {
    match report {
        Some(report) => exit_code(report, no_fail),
        None if asked && !no_fail => super::budget::EXIT_OVER_BUDGET,
        None => 0,
    }
}

/// A camera for tests: the case's first.
#[cfg(test)]
pub fn first_camera(case: &Case, sea_level: f64) -> render::Camera {
    path_of(case, sea_level).camera_at(0, 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cases_are_the_ones_of_the_spec_and_each_regime_is_in_one() {
        let names: Vec<&str> = CASES.iter().map(|c| c.name).collect();
        assert_eq!(
            names,
            [
                "broken-cumulus",
                "overcast",
                "inside",
                "peak",
                "gap",
                "towers",
                "orbit"
            ]
        );
        for regime in Regime::ALL {
            assert!(CASES.iter().any(|c| c.regime == regime), "{regime:?}");
        }
    }

    #[test]
    fn each_case_stands_where_it_says_and_looks_where_it_says() {
        let sea = 6_400_000.0;
        for case in CASES {
            let camera = first_camera(&case, sea);
            let height = (camera.position[1] - sea) / brick_store::VOXELS_PER_METRE;
            assert!((height - case.height_m).abs() < 1e-6, "{}", case.name);
            let pitch = camera.pitch.to_degrees();
            assert!(
                (pitch - case.pitch_deg).abs() < 0.01,
                "{}: {pitch}",
                case.name
            );
        }
    }

    #[test]
    fn the_inside_case_is_inside_the_cumulus_layer_and_the_peak_above_the_sea() {
        // The layers' altitudes are `docs/clouds.md`'s: cumulus 600 to 1800 m, a sea below 900 m, a
        // deck 450 to 1100 m under cirrus at 5 to 5.7 km.
        let by_name = |n: &str| CASES.iter().find(|c| c.name == n).unwrap();
        assert!((600.0..1800.0).contains(&by_name("inside").height_m));
        assert!(by_name("peak").height_m > 900.0 && by_name("peak").pitch_deg < 0.0);
        let gap = by_name("gap");
        assert!(gap.height_m > 1100.0 && gap.height_m < 5000.0);
    }

    #[test]
    fn the_case_sways_so_that_the_history_is_reprojected() {
        let path = path_of(&CASES[0], 1535.0);
        assert_ne!(
            path.camera_at(0, 10).position,
            path.camera_at(9, 10).position
        );
    }

    #[test]
    fn a_pass_over_its_limit_or_with_no_times_fails_and_a_p99_is_nearest_rank() {
        assert_eq!(status(Some(2.0), Some(1.9)), Status::Within);
        assert!(status(Some(0.25), Some(0.3)).fails());
        assert!(status(Some(2.0), None).fails());
        let times: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(p99(&times), Some(99.0));
        assert_eq!(p99(&[]), None);
    }

    #[test]
    fn the_shadow_report_is_the_plans_size_cascades_rows_and_memory() {
        use render::cloud_shadow::ShadowPlan;
        let floor = ShadowReport::of(&ShadowPlan::FLOOR);
        assert_eq!((floor.size, floor.cascades), (256, 1));
        assert_eq!(floor.bytes, 2 * 256 * 256 * 16);
        assert_eq!(floor.total_rows, 256);
        assert!(floor.rows_per_frame > 0 && floor.rows_per_frame < floor.total_rows);
        let ceiling = ShadowReport::of(&ShadowPlan::CEILING);
        assert_eq!((ceiling.size, ceiling.cascades), (512, 3));
        assert!(ceiling.bytes > floor.bytes && ceiling.finest_texel_m < floor.finest_texel_m);
    }

    #[test]
    fn the_clouds_passes_are_one_name_each_and_the_gate_is_their_sum() {
        // A profiler frame names a pass once, so the clouds' three are three names.
        let mut names = CLOUD_PASSES.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), CLOUD_PASSES.len());
        assert_eq!(CLOUD_PASSES[0], "clouds");
    }

    #[test]
    fn cloud_cases_that_were_asked_for_and_did_not_run_fail_the_bench() {
        // Asked for, no report: nothing checked the gates, so the run fails like a gate over.
        assert_eq!(
            phase_exit_code(true, None, false),
            super::super::budget::EXIT_OVER_BUDGET
        );
        // Report only, or not asked for: no failure.
        assert_eq!(phase_exit_code(true, None, true), 0);
        assert_eq!(phase_exit_code(false, None, false), 0);
        // A report is judged by its gates, as before.
        let report = CloudsReport {
            profile: String::new(),
            low_end: false,
            tier: TierReport {
                block: 2,
                octaves: 1,
                density_cache: false,
                shadow: None,
                near_steps: 64,
                light_steps: 6,
            },
            mean_limit_ms: 2.0,
            frame_p99_limit_ms: 16.7,
            cases: Vec::new(),
            bytes: 0,
            gates: CloudGates { over: Vec::new() },
        };
        assert_eq!(phase_exit_code(true, Some(&report), false), 0);
        let over = CloudsReport {
            gates: CloudGates {
                over: vec!["x".into()],
            },
            ..report
        };
        assert_eq!(
            phase_exit_code(true, Some(&over), false),
            super::super::budget::EXIT_OVER_BUDGET
        );
        assert_eq!(phase_exit_code(true, Some(&over), true), 0);
    }
}
