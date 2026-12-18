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
//! real-time mode's 16.7 ms). Both are the budgets file's `[clouds]` table. The gated run of a case
//! is **pinned at the machine's ceiling** ([`render::CloudTier::for_machine`]: the full resolution,
//! three octaves, the cache and the extras on a big machine, the floor on the low end): the
//! controller (#337) is not in it, so that the numbers are of one tier and the same on every run.
//!
//! **The scaling's measures** (#337, `docs/clouds.md`, "Scaling"; recorded, not gated): where the
//! machine has a ladder, each case is also run with the cache off (`no_cache`, whose difference with
//! the ceiling is the cache's gain), at quarter and at half resolution (`quarter`, `half`: half over
//! quarter is the spike's 1.7 to 2.1x), and **under the controller** (`auto`: the tier it settles at
//! from the top of the ladder, with that run's pass time and frame p99, which is what a player sees).
//!
//! The cases are drawn from the real Planet's heights over the sky, where the bench's scene (the test
//! Planet at the origin) is out of view: every ray is a sky ray, which is the pass's most work (a ray
//! that hits ground is marched less far), so the times are an upper bound of a frame with ground in it
//! (the surface hit path is held by the render tests). The counters of a diagnostic frame (outside the timed ones) say what the march did: steps a ray, the
//! worst ray, and how many pixels of the history the depth check threw away.

use std::error::Error;
use std::time::Instant;

use render::cloud_control::PASSES as CLOUD_PASSES;
use render::clouds::Counters;
use render::{CloudTier, Offscreen, Regime, Weather, WeatherOverride};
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
pub(crate) fn weather_of(case: &Case) -> Weather {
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

/// Seconds of wall time the controller is given to settle in a case's `auto` run, at the most, and the
/// time its rung must have held for it to be called settled (`--short` draws only its warm-up frames).
const AUTO_SETTLE_MAX_S: f64 = 15.0;
const AUTO_HELD_S: f64 = 3.0;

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
    /// The `cloud_cache` pass (#337): the density cache's fill of a frame's slabs, one of the passes
    /// `clouds_pass` is the sum of (the amortised refresh counts, as in the spike's sum).
    pub cache_fill: Stats,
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
    /// The scaling's measures (#337), where the machine has a ladder (null on the low end, whose
    /// ladder is the floor alone).
    pub scaling: Option<ScalingReport>,
}

/// What the case cost at another tier than the ceiling's.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VariantReport {
    pub tier: TierReport,
    pub clouds_pass: Stats,
    pub frame_p99_ms: Option<f64>,
}

/// The scaling's measures of a case: the cache's gain, half against quarter, and the controller.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ScalingReport {
    /// The ceiling with no density cache.
    pub no_cache: VariantReport,
    /// The ceiling at quarter resolution, and at half.
    pub quarter: VariantReport,
    pub half: VariantReport,
    /// The cache's gain: how much less the pass costs with it, as a share of the cost without
    /// (the spike: 23% under broken cumulus, 30 to 41% inside, about 0 in the gap and overcast).
    pub cache_gain: Option<f64>,
    /// Half over quarter resolution, as a ratio of the pass's mean (the spike: 1.7 to 2.1).
    pub half_over_quarter: Option<f64>,
    /// Under the controller, from the top of the ladder.
    pub auto: AutoReport,
}

/// A case under the controller: where it settled and what it cost there.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AutoReport {
    /// The rung of the ladder it ended on, the ladder's rungs (0 is the floor) and the budget it
    /// held to: 8% of the frame at the machine's target rate.
    pub rung: usize,
    pub rungs: usize,
    pub budget_ms: f64,
    /// Seconds of wall time from the top of the ladder to the last change of rung.
    pub settled_after_s: f64,
    pub tier: TierReport,
    /// The timed frames after it settled.
    pub clouds_pass: Stats,
    pub frame_p99_ms: Option<f64>,
    pub frame_p99_status: Status,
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
    /// The density cache's levels (0: none), and the two extras of the ceiling.
    pub cache_levels: u32,
    pub ground_bounce: bool,
    pub step_transmittance: bool,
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

impl TierReport {
    /// What `tier` is, with the shadow plan it ran (the frames a generation takes follow the measured
    /// fill) if a run saw one.
    fn of(tier: &CloudTier, plan: Option<render::cloud_shadow::ShadowPlan>) -> Self {
        Self {
            block: tier.block,
            octaves: tier.octaves,
            cache_levels: tier.cache_levels,
            ground_bounce: tier.extras.ground_bounce,
            step_transmittance: tier.extras.step_transmittance,
            shadow: plan.as_ref().map(ShadowReport::of),
            near_steps: tier.near_steps,
            light_steps: tier.light_steps,
        }
    }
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

/// What a case's frames at one tier measured.
struct Timed {
    wall: Vec<f64>,
    /// `passes[clouds]`: the passes' sum, frame by frame.
    pass: Vec<f64>,
    march: Vec<f64>,
    fill: Vec<f64>,
    sky: Vec<f64>,
    cache: Vec<f64>,
    total: Vec<f64>,
}

impl Timed {
    fn p99(&self) -> Option<f64> {
        p99(&self.wall)
    }
}

/// Draws `frames` timed frames of a case from the camera of `path`, after `warmup` to settle the
/// history, the cache and the clocks, at whatever tier `gpu` is at.
fn time_case(gpu: &mut Offscreen, path: &CameraPath, frames: u32, warmup: u32) -> Timed {
    let first = path.camera_at(0, frames);
    // A new view starts a new history: draw the settle frames at the first camera.
    for _ in 0..warmup {
        gpu.draw_upscaled(&first);
        gpu.sample_memory();
    }
    let mut wall = Vec::with_capacity(frames as usize);
    for frame in 0..frames {
        let camera = path.camera_at(frame, frames);
        let began = Instant::now();
        gpu.draw_upscaled(&camera);
        wall.push(began.elapsed().as_secs_f64() * 1e3);
        gpu.sample_memory();
    }
    let n = frames as usize;
    let total = gpu.timings().total().history();
    Timed {
        wall,
        pass: summed_tail(gpu, &CLOUD_PASSES, n),
        march: pass_tail(gpu, "clouds", n),
        fill: pass_tail(gpu, "cloud_shadow", n),
        sky: pass_tail(gpu, "cloud_sky", n),
        cache: pass_tail(gpu, "cloud_cache", n),
        total: total[total.len().saturating_sub(n)..].to_vec(),
    }
}

/// The case at `tier`, pinned, as a variant of the ceiling's run.
fn variant(
    gpu: &mut Offscreen,
    path: &CameraPath,
    tier: CloudTier,
    frames: u32,
    warmup: u32,
) -> VariantReport {
    gpu.set_cloud_tier(tier);
    let timed = time_case(gpu, path, frames, warmup);
    let plan = gpu.cloud_shadow_stats().map(|s| s.plan).or(tier.shadow);
    VariantReport {
        tier: TierReport::of(&tier, plan),
        clouds_pass: Stats::of(&timed.pass),
        frame_p99_ms: timed.p99(),
    }
}

/// The case under the controller, from the top of the ladder: drawn until its rung has held for
/// [`AUTO_HELD_S`] of wall time (at most [`AUTO_SETTLE_MAX_S`]; `--short` draws only `warmup` frames
/// and means nothing), then timed.
fn under_the_controller(
    gpu: &mut Offscreen,
    path: &CameraPath,
    frames: u32,
    warmup: u32,
    short: bool,
    frame_limit: f64,
) -> AutoReport {
    // The controller starts again from the top of the machine's ladder, and the pin is lifted.
    gpu.set_cloud_profile(None);
    gpu.unpin_cloud_tier();
    let first = path.camera_at(0, frames);
    let began = Instant::now();
    let mut rung = gpu.cloud_status().rung;
    let mut changed_at = 0.0;
    if short {
        for _ in 0..warmup {
            gpu.draw_upscaled(&first);
            gpu.sample_memory();
        }
    } else {
        loop {
            gpu.draw_upscaled(&first);
            let now = began.elapsed().as_secs_f64();
            gpu.sample_memory();
            let at = gpu.cloud_status().rung;
            if at != rung {
                rung = at;
                changed_at = now;
            }
            if now - changed_at >= AUTO_HELD_S || now >= AUTO_SETTLE_MAX_S {
                break;
            }
        }
    }
    let timed = time_case(gpu, path, frames, warmup.min(8));
    let status = gpu.cloud_status();
    let tier = gpu.cloud_tier();
    let plan = gpu.cloud_shadow_stats().map(|s| s.plan).or(tier.shadow);
    let p99 = timed.p99();
    AutoReport {
        rung: status.rung,
        rungs: status.rungs,
        budget_ms: status.budget_ms,
        settled_after_s: changed_at,
        tier: TierReport::of(&tier, plan),
        clouds_pass: Stats::of(&timed.pass),
        frame_p99_ms: p99,
        frame_p99_status: status_of(frame_limit, p99),
    }
}

/// How much less `with` costs than `without`, as a share of `without` (the cache's gain): none if either
/// is missing or `without` is nothing.
fn gain(without: Option<f64>, with: Option<f64>) -> Option<f64> {
    match (without, with) {
        (Some(without), Some(with)) if without > 0.0 => Some((without - with) / without),
        _ => None,
    }
}

/// `numerator` over `denominator` (half against quarter resolution): none if either is missing or the
/// denominator is nothing.
fn ratio(numerator: Option<f64>, denominator: Option<f64>) -> Option<f64> {
    match (numerator, denominator) {
        (Some(n), Some(d)) if d > 0.0 => Some(n / d),
        _ => None,
    }
}

fn status_of(limit: f64, value: Option<f64>) -> Status {
    status(Some(limit), value)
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
    // The machine's ceiling, where the controller starts: the gated numbers are of it, pinned.
    gpu.unpin_cloud_tier();
    let ceiling = gpu.cloud_ceiling();
    let has_ladder = gpu.cloud_status().rungs > 1;
    eprintln!(
        "clouds: {} cases, {frames} frames each (limit {mean_limit} ms of pass, {} ms frame p99, {}; \
         the ceiling is {} octaves, {} cache levels, block {}{})",
        CASES.len(),
        budgets.frame_p99_ms,
        if low_end {
            "low-end profile"
        } else {
            "default profile"
        },
        ceiling.octaves,
        ceiling.cache_levels,
        ceiling.block,
        if has_ladder {
            ""
        } else {
            ", the floor: no ladder"
        },
    );
    gpu.set_cloud_counters(false);
    let mut cases = Vec::new();
    let mut over = Vec::new();
    for case in CASES {
        let weather = weather_of(&case);
        gpu.set_weather(weather);
        let path = path_of(&case, sea_level);
        gpu.set_cloud_tier(ceiling);
        let timed = time_case(gpu, &path, frames, warmup);
        // The diagnostic frames, after the timed ones: atomics are not in a timed frame.
        gpu.set_cloud_counters(true);
        let last = path.camera_at(frames - 1, frames);
        gpu.draw_upscaled(&last);
        gpu.draw_upscaled(&last);
        gpu.sample_memory();
        let counters = gpu.read_cloud_counters().map(|c| CountersReport::of(&c));
        gpu.set_cloud_counters(false);

        let clouds_pass = Stats::of(&timed.pass);
        let shadow_fill = Stats::of(&timed.fill);
        let clouds_status = status(Some(mean_limit), clouds_pass.mean_ms);
        let frame_p99 = timed.p99();
        let frame_p99_status = status(Some(budgets.frame_p99_ms), frame_p99);
        let cover = weather_cover(&weather);
        eprintln!(
            "  {:<15} clouds {} ms (shadow fill {} ms, worst {}; cache fill {} ms), frame p99 {} ms, steps/ray {} (worst {}), depth-rejected {}",
            case.name,
            fmt(clouds_pass.mean_ms),
            fmt(shadow_fill.mean_ms),
            fmt(shadow_fill.max_ms),
            fmt(Stats::of(&timed.cache).mean_ms),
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
        // The scaling's measures, where there is a ladder to measure.
        let scaling = has_ladder.then(|| {
            let no_cache = variant(
                gpu,
                &path,
                CloudTier {
                    cache_levels: 0,
                    ..ceiling
                },
                frames,
                warmup,
            );
            let quarter = variant(gpu, &path, CloudTier { block: 4, ..ceiling }, frames, warmup);
            let half = variant(gpu, &path, CloudTier { block: 2, ..ceiling }, frames, warmup);
            let auto = under_the_controller(gpu, &path, frames, warmup, short, budgets.frame_p99_ms);
            // Back to the ceiling for the next case.
            gpu.set_cloud_tier(ceiling);
            let cache_gain = gain(no_cache.clouds_pass.mean_ms, clouds_pass.mean_ms);
            let half_over_quarter = ratio(half.clouds_pass.mean_ms, quarter.clouds_pass.mean_ms);
            eprintln!(
                "    scaling: cache gain {}, half/quarter {}, no cache {} ms, quarter {} ms, half {} ms; \
                 auto rung {} of {} at {} ms of {} ms (frame p99 {} ms)",
                cache_gain.map_or("n/a".into(), |g| format!("{:.0}%", g * 100.0)),
                fmt(half_over_quarter),
                fmt(no_cache.clouds_pass.mean_ms),
                fmt(quarter.clouds_pass.mean_ms),
                fmt(half.clouds_pass.mean_ms),
                auto.rung,
                auto.rungs - 1,
                fmt(auto.clouds_pass.mean_ms),
                fmt(Some(auto.budget_ms)),
                fmt(auto.frame_p99_ms),
            );
            if auto.frame_p99_status.fails() {
                over.push(format!(
                    "{}: under the controller, frame p99 {} ms against {} ms",
                    case.name,
                    fmt(auto.frame_p99_ms),
                    budgets.frame_p99_ms
                ));
            }
            ScalingReport {
                no_cache,
                quarter,
                half,
                cache_gain,
                half_over_quarter,
                auto,
            }
        });
        cases.push(CaseReport {
            name: case.name.to_string(),
            regime: case.regime.name().to_string(),
            cover,
            height_m: case.height_m,
            pitch_deg: case.pitch_deg,
            frames,
            clouds_pass,
            clouds_status,
            clouds_march: Stats::of(&timed.march),
            cache_fill: Stats::of(&timed.cache),
            shadow_fill,
            sky_composite: Stats::of(&timed.sky),
            gpu_total: Stats::of(&timed.total),
            frame_ms: Stats::of(&timed.wall),
            frame_p99_ms: frame_p99,
            frame_p99_status,
            counters,
            scaling,
        });
    }
    let bytes = gpu.cloud_bytes();
    // The plan the last frame ran (the frames a generation takes follow the measured fill).
    gpu.set_cloud_tier(ceiling);
    gpu.draw_upscaled(&path_of(&CASES[0], sea_level).camera_at(0, 2));
    gpu.sample_memory();
    let plan = gpu.cloud_shadow_stats().map(|s| s.plan).or(ceiling.shadow);
    gpu.set_weather(Weather::Clear);
    gpu.unpin_cloud_tier();
    Ok(CloudsReport {
        profile: profile.describe(),
        low_end,
        tier: TierReport::of(&ceiling, plan),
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
    fn the_scalings_measures_are_a_share_and_a_ratio_and_none_where_they_are_not_measured() {
        // The cache's gain: 0.7 ms with it of 1.0 without is 30% (the spike: 23 to 41% inside a cloud).
        assert!((gain(Some(1.0), Some(0.7)).unwrap() - 0.3).abs() < 1e-12);
        // None where the cache made it worse the other way round is a negative gain, not a failure.
        assert!(gain(Some(1.0), Some(1.1)).unwrap() < 0.0);
        assert_eq!(gain(None, Some(1.0)), None);
        assert_eq!(gain(Some(1.0), None), None);
        assert_eq!(gain(Some(0.0), Some(0.0)), None);
        // Half against quarter: twice the work is 2 (the spike: 1.7 to 2.1).
        assert_eq!(ratio(Some(0.4), Some(0.2)), Some(2.0));
        assert_eq!(ratio(Some(0.4), Some(0.0)), None);
        assert_eq!(ratio(None, Some(0.2)), None);
    }

    #[test]
    fn a_tier_is_reported_with_its_scaling_knobs_and_the_plan_that_ran() {
        let ceiling = CloudTier::CEILING;
        let report = TierReport::of(&ceiling, ceiling.shadow);
        assert_eq!(
            (report.block, report.octaves, report.cache_levels),
            (1, 3, render::cloud_cache::MAX_LEVELS as u32)
        );
        assert!(report.ground_bounce && report.step_transmittance);
        assert_eq!(report.shadow.as_ref().map(|s| s.cascades), Some(3));
        let floor = TierReport::of(&CloudTier::FLOOR, CloudTier::FLOOR.shadow);
        assert_eq!((floor.block, floor.octaves, floor.cache_levels), (4, 1, 0));
        assert!(!floor.ground_bounce && !floor.step_transmittance);
        // A tier with no shadow map has none in the report.
        let none = CloudTier {
            shadow: None,
            ..CloudTier::FLOOR
        };
        assert_eq!(TierReport::of(&none, None).shadow, None);
    }

    #[test]
    fn the_clouds_passes_include_the_density_cache_and_the_gate_is_their_sum() {
        assert!(CLOUD_PASSES.contains(&"cloud_cache"));
        assert_eq!(CLOUD_PASSES.len(), 4);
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
                cache_levels: 0,
                ground_bounce: false,
                step_transmittance: false,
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
