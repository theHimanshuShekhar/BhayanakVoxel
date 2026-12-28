//! The clouds' adaptive quality (#337, slice 1c of `docs/clouds.md`, "Scaling"; ADR 0013): the
//! ladder of tiers from the floor to the machine's ceiling, the controller that steps along it by
//! the measured time of the cloud passes, and the player's cap. No GPU here: the tracer feeds the
//! controller the time of the last frames' passes and draws the tier it says.
//!
//! **The budget** is about 8% of the frame time at the machine's target rate ([`SHARE`] of a
//! frame): 1.33 ms at 60 frames a second, 0.56 ms at 144. It is the whole of `passes[clouds]`: the
//! march, the shadow map's fill, the sky table's composite and the density cache's fill.
//!
//! **The ladder** ([`ladder`]) is the order of degrading of the spec turned into a list of tiers,
//! the floor first: from the ceiling, the extras go first (the per-step transmittance, then the
//! ground bounce), then the octaves (3, 2, 1), then the resolution (full, half, quarter), then the
//! cache's levels (the fine ones first), then the shadow map's cascades and its size, until the
//! floor. The march's own steps follow the resolution (a quarter-resolution ray has more of the
//! pixel's time). The temporal history is never one of the steps: it is on at every tier.
//!
//! **The controller** ([`Controller`]) changes the rung over about a second, and with hysteresis,
//! so that it does not pump:
//!
//! - it takes the **mean of a [`WINDOW_S`] window** of the measure, with its worst tenth thrown
//!   away, so that a hitch (a frame the driver stalled in) is not a load;
//! - **down** when that is over [`DOWN_ABOVE`] of the budget, by one rung or by up to [`MAX_DOWN`] if
//!   it is far over (half a doubling over the budget for each);
//! - **up** only when it has been under [`UP_BELOW`] of the budget for [`UP_WINDOWS`] windows in a
//!   row, by one rung or, if the budget is far from used, by up to [`MAX_UP`] (the next rung is
//!   expected to cost [`RUNG_GROWTH`] times this one);
//! - between the two it holds, and a rung it has just left for being over is **not tried again**
//!   for a hold that doubles each time it fails again, from [`BACKOFF_FIRST_S`] to
//!   [`BACKOFF_MAX_S`], so that a scene whose next rung does not fit is not tried every few seconds;
//! - what it measures in the first [`SETTLE_S`] after a change is thrown away (the history and the
//!   cache fill again, and the timings trail the frames by one or two).
//!
//! **Determinism** (ADR 0003). The controller only ever steps the Primary view's cloud pass: its
//! input is a GPU time, which is not the same twice, and the world, the Weather's fields and the
//! Reference view do not see it. Tests and goldens **pin a tier** (`Offscreen::set_cloud_tier`), and
//! a pinned tier never asks the controller anything and never feeds it, so no hash is moved by the
//! machine's speed: `tests/clouds.rs` renders a pinned tier under a synthetic load that sends an
//! unpinned one to the floor, and gets the same bytes.

use crate::cloud_cache::MachineClass;
use crate::cloud_shadow::{FLOOR_SIZE, ShadowPlan};
use crate::clouds::CloudTier;

/// The share of a frame's time that the clouds may take: 8% of it at the machine's target rate.
pub const SHARE: f64 = 0.08;

/// The rate the budget is of when the machine's is not known.
pub const DEFAULT_TARGET_HZ: f64 = 60.0;
/// The target rates the budget is held between: a display below 24 Hz is not a target and one over
/// 360 Hz would leave a budget of 0.2 ms.
pub const MIN_TARGET_HZ: f64 = 24.0;
pub const MAX_TARGET_HZ: f64 = 360.0;

/// The window of the measure that a decision is taken from, in seconds of frame time: "about a
/// second" (`docs/clouds.md`).
pub const WINDOW_S: f64 = 1.0;
/// What is thrown away after a change, in seconds.
pub const SETTLE_S: f64 = 0.25;
/// The longest frame time that counts: a hitch of a second is not a second of the window.
pub const MAX_DT_S: f64 = 0.25;
/// The share of the budget over which a window steps the rung down, and under which it may step it
/// up: the band between is where it holds.
pub const DOWN_ABOVE: f64 = 1.05;
pub const UP_BELOW: f64 = 0.65;
/// Windows in a row under [`UP_BELOW`] before a step up.
pub const UP_WINDOWS: u32 = 2;
/// The most rungs one decision moves down, and up.
pub const MAX_DOWN: usize = 4;
pub const MAX_UP: usize = 3;
/// How much more the next rung is expected to cost within a resolution, and the share of the budget
/// a climb is expected to fit in. A rung that changes the resolution costs by its pixels (the ratio
/// of the blocks squared: 4 times for each of quarter to half and half to full), see [`growth`].
pub const RUNG_GROWTH: f64 = 1.3;
pub const UP_FIT: f64 = 0.85;
/// The share of a window's samples, the worst ones, that its mean leaves out.
pub const TRIM: f64 = 0.1;
/// How long a rung that was left for being over is not tried again, first and at most (seconds of
/// frame time).
pub const BACKOFF_FIRST_S: f64 = 8.0;
pub const BACKOFF_MAX_S: f64 = 120.0;
/// The most samples a window keeps (a window of a second at 360 Hz is 360).
const MAX_SAMPLES: usize = 1024;

/// The timed passes that are the clouds' cost, `passes[clouds]` in the bench: the march (with its
/// history, composite and copy), the shadow map's fill, the sky table's composite and the density
/// cache's fill (#337: the amortised refresh counts, as it did in the spike's sum).
pub const PASSES: [&str; 4] = ["clouds", "cloud_shadow", "cloud_sky", "cloud_cache"];

/// What the clouds cost the frame that the profiler last reported, in milliseconds: the sum of the
/// [`PASSES`] that frame ran, or none if it ran none (the clouds were off, or nothing is timed).
pub fn measure(timings: &crate::timing::Timings) -> Option<f64> {
    let mut sum = None;
    for name in PASSES {
        if let Some(pass) = timings.pass(name)
            && pass.active
            && let Some(ms) = pass.times.last()
        {
            *sum.get_or_insert(0.0) += ms;
        }
    }
    sum
}

/// The budget in milliseconds for a machine whose target rate is `hz`.
pub fn budget_ms(hz: f64) -> f64 {
    budget_of(SHARE, hz)
}

/// `share` of a frame at `hz` frames a second, in milliseconds.
pub fn budget_of(share: f64, hz: f64) -> f64 {
    let hz = if hz.is_finite() {
        hz
    } else {
        DEFAULT_TARGET_HZ
    };
    share * 1000.0 / hz.clamp(MIN_TARGET_HZ, MAX_TARGET_HZ)
}

/// The player's cap on the clouds' quality (`settings.toml`'s `cloud_quality`): Auto, the default,
/// has none; the others hold the controller's top rung down. Low is the floor, Medium is half
/// resolution and one octave with the machine's cache and shadows, High is full resolution with two
/// octaves and no extras, and Auto is the machine's ceiling (three octaves and the extras).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloudQuality {
    #[default]
    Auto,
    Low,
    Medium,
    High,
}

impl CloudQuality {
    pub const ALL: [CloudQuality; 4] = [Self::Auto, Self::Low, Self::Medium, Self::High];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|q| q.name() == name)
    }

    /// The next setting in [`CloudQuality::ALL`], round to the first: the debug key's step.
    pub fn next(self) -> Self {
        let at = Self::ALL.iter().position(|&q| q == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }

    /// The highest rung of `ladder` (floor first) the cap allows. The rungs never come out of order
    /// (Low, Medium, High, Auto), and a ladder that is only the floor has the floor for all of them.
    pub fn top(self, ladder: &[CloudTier]) -> usize {
        let last = |keep: &dyn Fn(&CloudTier) -> bool| ladder.iter().rposition(keep).unwrap_or(0);
        match self {
            Self::Low => 0,
            Self::Medium => last(&|t| t.block >= 2 && t.octaves <= 1),
            Self::High => last(&|t| !t.extras.any() && t.octaves <= 2),
            Self::Auto => ladder.len().saturating_sub(1),
        }
    }
}

/// The march's steps for a resolution: a ray of a quarter-resolution pixel marches further.
pub(crate) fn steps_for(block: u32) -> (u32, u32) {
    if block >= 4 { (40, 4) } else { (64, 6) }
}

/// How far along a ray a lit sample's optical depth towards the light is reused by the samples after it, in
/// metres (0: none): only the floor's light (quarter resolution, one octave, no cache or extras, and no
/// shadow map or the floor's own: [`CloudTier::FLOOR`]'s, with the shadow map off for a test, still the
/// floor's light) lights a run of close samples of a puff's surface (the fine strides there) once;
/// every rung above it, even one degraded to quarter resolution, lights each sample.
pub(crate) fn light_reuse_for(tier: &CloudTier) -> f32 {
    let floor = tier.march_block() >= 4
        && tier.octaves <= 1
        && tier.cache_levels == 0
        && !tier.extras.any()
        && tier.shadow.is_none_or(|plan| plan == ShadowPlan::FLOOR);
    if floor { LIGHT_REUSE_M } else { 0.0 }
}

/// The floor's reach of a lit sample (see [`light_reuse_for`]).
pub(crate) const LIGHT_REUSE_M: f32 = 120.0;

/// The tier one step of the order of degrading below `tier`, or none at the floor.
pub fn degrade(tier: CloudTier) -> Option<CloudTier> {
    let mut t = tier;
    if t.extras.step_transmittance {
        t.extras.step_transmittance = false;
    } else if t.extras.ground_bounce {
        t.extras.ground_bounce = false;
    } else if t.octaves > 1 {
        t.octaves -= 1;
    } else if t.block < 4 {
        t.block = if t.block < 2 { 2 } else { 4 };
        (t.near_steps, t.light_steps) = steps_for(t.block);
    } else if t.cache_levels > 0 {
        t.cache_levels -= 1;
    } else if let Some(plan) = t.shadow
        && plan != ShadowPlan::FLOOR
    {
        t.shadow = Some(if plan.cascades > 1 {
            ShadowPlan {
                cascades: plan.cascades - 1,
                ..plan
            }
        } else if plan.size > FLOOR_SIZE {
            ShadowPlan::FLOOR
        } else {
            return None;
        });
    } else {
        return None;
    }
    Some(t)
}

/// The tiers from the floor (first) to `ceiling` (last), one step of the order of degrading apart.
pub fn ladder(ceiling: CloudTier) -> Vec<CloudTier> {
    let mut rungs = vec![ceiling];
    while let Some(next) = rungs.last().copied().and_then(degrade) {
        rungs.push(next);
    }
    rungs.reverse();
    rungs
}

/// The ladder of a machine: the floor alone on the low end, and the whole of it above.
pub fn ladder_for_machine(profile: &machine::Profile, adapter_ray_queries: bool) -> Vec<CloudTier> {
    ladder(CloudTier::for_machine(profile, adapter_ray_queries))
}

/// Whether a machine of this class has any ladder to climb: the floor's is a single rung.
pub fn has_ladder(profile: &machine::Profile, adapter_ray_queries: bool) -> bool {
    MachineClass::of(profile, adapter_ray_queries) != MachineClass::Floor
}

/// How much more `to` is expected to cost than `from`, a rung above it: [`RUNG_GROWTH`] for the
/// octaves, the extras and the cache, and for a change of the resolution the pixels it marches (the
/// resolution rungs cost 2 to 4 times, not 1.3).
pub fn growth(from: &CloudTier, to: &CloudTier) -> f64 {
    if from.march_block() == to.march_block() {
        RUNG_GROWTH
    } else {
        let ratio = f64::from(from.march_block()) / f64::from(to.march_block());
        (ratio * ratio).max(RUNG_GROWTH)
    }
}

/// The rung a controller starts at under a cap of `top`: the Medium rung's (half resolution, one
/// octave, the machine's cache and shadows), or `top` if that is lower. It climbs from there when the
/// measured time says there is room, and does not start at the ceiling, where a slow machine would
/// draw its first seconds over the budget (and allocate the full resolution's images for them).
pub fn start_rung(ladder: &[CloudTier], top: usize) -> usize {
    CloudQuality::Medium.top(ladder).min(top)
}

/// The mean of `samples` without the worst [`TRIM`] of them.
fn trimmed_mean(samples: &mut [f64]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.sort_by(f64::total_cmp);
    let keep = (samples.len() as f64 * (1.0 - TRIM)).ceil().max(1.0) as usize;
    samples[..keep].iter().sum::<f64>() / keep as f64
}

/// What the controller did with a window of the measure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    pub from: usize,
    pub to: usize,
    /// The window's measure, in milliseconds.
    pub measured_ms: f64,
}

/// Where the controller is, for the log and the report.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Status {
    pub rung: usize,
    pub rungs: usize,
    /// The highest rung the cap and the machine allow.
    pub top: usize,
    pub budget_ms: f64,
    /// The last window's measure, if there has been one.
    pub measured_ms: Option<f64>,
}

/// A rung of a ladder that a [`Controller`] climbs: a cloud tier, or the bounce's rays
/// ([`crate::GiRays`]).
pub trait Rung: Copy {
    /// How much more `next`, the rung above, is expected to cost than this one.
    fn growth(&self, next: &Self) -> f64;
    /// A climb of several rungs stops short of a rung of another kind (a change of the clouds'
    /// resolution is a step of its own).
    fn kind(&self) -> u32;
}

impl Rung for CloudTier {
    fn growth(&self, next: &Self) -> f64 {
        growth(self, next)
    }

    fn kind(&self) -> u32 {
        self.march_block()
    }
}

/// Steps along a ladder by the measured time of its passes.
#[derive(Clone, Debug)]
pub struct Controller<R = CloudTier> {
    ladder: Vec<R>,
    /// The share of a frame at the target rate that the passes may take.
    share: f64,
    top: usize,
    rung: usize,
    budget_ms: f64,
    /// Seconds of frame time that have gone by, and what is left to throw away after a change.
    clock: f64,
    settle_left: f64,
    window_s: f64,
    samples: Vec<f64>,
    up_streak: u32,
    /// For each rung, the time before which it is not climbed into, and the next hold it gets.
    hold_until: Vec<f64>,
    backoff: Vec<f64>,
    last_ms: Option<f64>,
}

impl Controller {
    /// A controller on `ladder` (floor first) that starts at `top` and may not go over it, for a
    /// machine whose target rate is `hz`.
    pub fn new(ladder: Vec<CloudTier>, top: usize, hz: f64) -> Self {
        let rung = start_rung(&ladder, top.min(ladder.len().saturating_sub(1)));
        Self::from_rung(ladder, top, rung, SHARE, hz)
    }
}

impl<R: Rung> Controller<R> {
    /// A controller on `ladder` (floor first) that starts at `rung`, may not go over `top`, and holds
    /// its passes to `share` of a frame at `hz` frames a second.
    pub fn from_rung(ladder: Vec<R>, top: usize, rung: usize, share: f64, hz: f64) -> Self {
        assert!(!ladder.is_empty(), "a ladder has at least the floor");
        let top = top.min(ladder.len() - 1);
        let rungs = ladder.len();
        Self {
            ladder,
            share,
            top,
            rung: rung.min(top),
            budget_ms: budget_of(share, hz),
            clock: 0.0,
            settle_left: 0.0,
            window_s: 0.0,
            samples: Vec::new(),
            up_streak: 0,
            hold_until: vec![0.0; rungs],
            backoff: vec![BACKOFF_FIRST_S; rungs],
            last_ms: None,
        }
    }

    /// The tier to draw now.
    pub fn tier(&self) -> R {
        self.ladder[self.rung]
    }

    pub fn rung(&self) -> usize {
        self.rung
    }

    pub fn ladder(&self) -> &[R] {
        &self.ladder
    }

    pub fn status(&self) -> Status {
        Status {
            rung: self.rung,
            rungs: self.ladder.len(),
            top: self.top,
            budget_ms: self.budget_ms,
            measured_ms: self.last_ms,
        }
    }

    /// The same machine at another target rate (a new display): the budget follows it.
    pub fn set_target_hz(&mut self, hz: f64) {
        self.budget_ms = budget_of(self.share, hz);
    }

    /// The highest rung allowed: a lower cap takes the rung down at once, a higher one lets it climb.
    pub fn set_top(&mut self, top: usize) {
        self.top = top.min(self.ladder.len() - 1);
        if self.rung > self.top {
            self.move_to(self.rung, self.top);
        }
    }

    /// Holds the rung at `rung` or below, for a machine that has no timer: nothing can be measured,
    /// so it does not start from the top.
    pub fn hold_at_most(&mut self, rung: usize) {
        self.top = self.top.min(rung);
        self.set_top(self.top);
    }

    fn move_to(&mut self, from: usize, to: usize) {
        self.rung = to;
        self.up_streak = 0;
        self.settle_left = SETTLE_S;
        self.samples.clear();
        self.window_s = 0.0;
        debug_assert_ne!(from, to);
    }

    /// Takes in the time `pass_ms` that the cloud passes took on the GPU in a frame that took
    /// `dt_s` seconds. Returns the change if this frame ended a window that moved the rung.
    pub fn observe(&mut self, pass_ms: f64, dt_s: f64) -> Option<Change> {
        if !pass_ms.is_finite() || pass_ms < 0.0 {
            return None;
        }
        let dt = if dt_s.is_finite() {
            dt_s.clamp(0.0, MAX_DT_S)
        } else {
            0.0
        };
        self.clock += dt;
        if self.settle_left > 0.0 {
            self.settle_left -= dt;
            return None;
        }
        self.window_s += dt;
        if self.samples.len() < MAX_SAMPLES {
            self.samples.push(pass_ms);
        }
        if self.window_s < WINDOW_S {
            return None;
        }
        let measured = trimmed_mean(&mut self.samples);
        self.samples.clear();
        self.window_s = 0.0;
        self.last_ms = Some(measured);
        self.decide(measured)
    }

    fn decide(&mut self, measured: f64) -> Option<Change> {
        let from = self.rung;
        let over = measured / self.budget_ms;
        if over > DOWN_ABOVE && from > 0 {
            // Far over is more than one rung: half a doubling of the budget for each.
            let n = ((2.0 * over.log2()).ceil() as usize)
                .clamp(1, MAX_DOWN)
                .min(from);
            // This rung does not fit now: it is not climbed into again for a while, longer each time.
            self.hold_until[from] = self.clock + self.backoff[from];
            self.backoff[from] = (self.backoff[from] * 2.0).min(BACKOFF_MAX_S);
            self.move_to(from, from - n);
            return Some(Change {
                from,
                to: self.rung,
                measured_ms: measured,
            });
        }
        if over <= 1.0 {
            // A rung that holds the budget is forgiven what it failed before.
            self.backoff[from] = BACKOFF_FIRST_S;
        }
        if over < UP_BELOW && from < self.top {
            self.up_streak += 1;
            if self.up_streak >= UP_WINDOWS {
                // How far the room goes: each rung is expected to cost its `growth` of the one below
                // (a resolution rung by its pixels), and a climb of several rungs stops short of
                // the first change of resolution, which is one step of its own.
                let mut k = 0;
                let mut cost = measured;
                while k < MAX_UP && from + k < self.top {
                    let (here, next) = (&self.ladder[from + k], &self.ladder[from + k + 1]);
                    if k > 0 && next.kind() != self.ladder[from].kind() {
                        break;
                    }
                    let expected = cost * here.growth(next);
                    if expected > UP_FIT * self.budget_ms {
                        break;
                    }
                    cost = expected;
                    k += 1;
                }
                // Stopping short of a rung that is being held out of.
                let reach = (1..=k)
                    .take_while(|&j| self.hold_until[from + j] <= self.clock)
                    .last();
                if let Some(j) = reach {
                    self.move_to(from, from + j);
                    return Some(Change {
                        from,
                        to: self.rung,
                        measured_ms: measured,
                    });
                }
            }
        } else {
            self.up_streak = 0;
        }
        None
    }
}

/// The player's setting and the machine's own, and the controller they make: what the tracer holds.
#[derive(Clone, Debug)]
pub struct CloudControl {
    quality: CloudQuality,
    target_hz: f64,
    controller: Controller,
    /// Whether the cloud passes are timed on this device. If not, nothing is measured and the
    /// controller stays where [`CloudControl::unmeasured`] put it.
    measured: bool,
}

impl CloudControl {
    /// The control of a machine whose ladder is `ladder`, under `quality`'s cap, at `target_hz`.
    pub fn new(ladder: Vec<CloudTier>, quality: CloudQuality, target_hz: f64) -> Self {
        let top = quality.top(&ladder);
        Self {
            quality,
            target_hz,
            controller: Controller::new(ladder, top, target_hz),
            measured: true,
        }
    }

    pub fn controller(&self) -> &Controller {
        &self.controller
    }

    pub fn quality(&self) -> CloudQuality {
        self.quality
    }

    pub fn target_hz(&self) -> f64 {
        self.target_hz
    }

    pub fn tier(&self) -> CloudTier {
        self.controller.tier()
    }

    pub fn set_quality(&mut self, quality: CloudQuality) {
        self.quality = quality;
        let top = quality.top(self.controller.ladder());
        self.controller.set_top(top);
        if !self.measured {
            self.controller
                .hold_at_most(CloudQuality::Medium.top(self.controller.ladder()));
        }
    }

    pub fn set_target_hz(&mut self, hz: f64) {
        self.target_hz = hz;
        self.controller.set_target_hz(hz);
    }

    /// Says that the passes are not timed on this device: the rung is held at the Medium cap's or
    /// lower, since it cannot be told to come down.
    pub fn unmeasured(&mut self) {
        if self.measured {
            self.measured = false;
            self.controller
                .hold_at_most(CloudQuality::Medium.top(self.controller.ladder()));
        }
    }

    /// Feeds a frame's measure to the controller (see [`Controller::observe`]); ignored on a device
    /// that is not timed.
    pub fn observe(&mut self, pass_ms: f64, dt_s: f64) -> Option<Change> {
        if self.measured {
            self.controller.observe(pass_ms, dt_s)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud_cache::MAX_LEVELS;

    fn big() -> machine::Profile {
        machine::Profile {
            threads: 16,
            memory: 32 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        }
    }

    fn mid() -> machine::Profile {
        machine::Profile {
            threads: 8,
            memory: 16 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        }
    }

    fn big_ladder() -> Vec<CloudTier> {
        ladder_for_machine(&big(), true)
    }

    /// Which knob a step changed, and in which direction (+1 up).
    fn knob(from: &CloudTier, to: &CloudTier) -> &'static str {
        let mut changed = Vec::new();
        if from.extras.step_transmittance != to.extras.step_transmittance {
            changed.push("per-step transmittance");
        }
        if from.extras.ground_bounce != to.extras.ground_bounce {
            changed.push("ground bounce");
        }
        if from.octaves != to.octaves {
            changed.push("octaves");
        }
        if from.block != to.block {
            changed.push("resolution");
        }
        if from.cache_levels != to.cache_levels {
            changed.push("cache levels");
        }
        if from.shadow != to.shadow {
            changed.push("shadow");
        }
        assert_eq!(changed.len(), 1, "{from:?} to {to:?}: {changed:?}");
        changed[0]
    }

    #[test]
    fn the_budget_is_eight_percent_of_the_frame_at_the_target_rate() {
        assert!(
            (budget_ms(60.0) - 1.3333).abs() < 1e-3,
            "about 1.3 ms at 60 fps"
        );
        assert!((budget_ms(144.0) - 0.5556).abs() < 1e-3);
        assert!((budget_ms(30.0) - 2.6667).abs() < 1e-3);
        // A rate that is not a rate is the default's, and the extremes are held.
        assert_eq!(budget_ms(f64::NAN), budget_ms(DEFAULT_TARGET_HZ));
        assert_eq!(budget_ms(0.0), budget_ms(MIN_TARGET_HZ));
        assert_eq!(budget_ms(1.0e6), budget_ms(MAX_TARGET_HZ));
        assert!(budget_ms(MAX_TARGET_HZ) > 0.2);
    }

    #[test]
    fn the_ladder_runs_from_the_floor_to_the_ceiling_one_step_at_a_time() {
        let rungs = big_ladder();
        assert_eq!(rungs.first(), Some(&CloudTier::FLOOR));
        assert_eq!(rungs.last(), Some(&CloudTier::CEILING));
        // Two extras, two octaves, two resolutions, three cache levels, two cascades and the size.
        assert_eq!(rungs.len(), 1 + 2 + 2 + 2 + MAX_LEVELS + 2 + 1);
        for pair in rungs.windows(2) {
            knob(&pair[0], &pair[1]);
            assert_ne!(pair[0], pair[1]);
        }
    }

    #[test]
    fn only_the_floor_tier_reuses_a_lit_sample_and_the_rungs_above_it_light_every_one() {
        assert_eq!(light_reuse_for(&CloudTier::FLOOR), LIGHT_REUSE_M);
        // The shadow map is not a difference of light: a floor tier with it off for a test still has
        // the floor's light, or the ground lit without a map would not be the floor's.
        assert_eq!(
            light_reuse_for(&CloudTier {
                shadow: None,
                ..CloudTier::FLOOR
            }),
            LIGHT_REUSE_M
        );
        // A quarter-resolution rung above the floor is not the low end, even with its cache spent.
        assert_eq!(
            light_reuse_for(&CloudTier {
                block: 4,
                octaves: 1,
                cache_levels: 0,
                extras: CloudTier::FLOOR.extras,
                shadow: Some(ShadowPlan::CEILING),
                near_steps: CloudTier::FLOOR.near_steps,
                light_steps: CloudTier::FLOOR.light_steps,
            }),
            0.0
        );
        for tier in big_ladder().into_iter().skip(1) {
            // Quarter-resolution rungs above the floor are not the low end and keep every light sample.
            assert_eq!(light_reuse_for(&tier), 0.0, "{tier:?}");
        }
    }

    #[test]
    fn they_degrade_in_the_order_of_the_spec() {
        // From the ceiling down: the extras, the octaves, the resolution, the cache's levels, the
        // shadow map's cascades and size.
        let rungs = big_ladder();
        let order: Vec<&str> = rungs
            .windows(2)
            .rev()
            .map(|pair| knob(&pair[1], &pair[0]))
            .collect();
        assert_eq!(
            order,
            [
                "per-step transmittance",
                "ground bounce",
                "octaves",
                "octaves",
                "resolution",
                "resolution",
                "cache levels",
                "cache levels",
                "cache levels",
                "shadow",
                "shadow",
                "shadow",
            ]
        );
        // Resolution goes full, half, quarter; octaves 3, 2, 1; the cache's fine levels go first.
        let blocks: Vec<u32> = rungs.iter().rev().map(|t| t.block).collect();
        assert!(blocks.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!(blocks.first(), Some(&1));
        assert_eq!(blocks.last(), Some(&4));
        assert!(blocks.iter().all(|b| [1, 2, 4].contains(b)));
        // The shadow map keeps its size while it loses cascades, then falls to the floor's 256².
        let sizes: Vec<(u32, u32)> = rungs
            .iter()
            .rev()
            .filter_map(|t| t.shadow.map(|p| (p.size, p.cascades)))
            .collect();
        assert_eq!(sizes.first(), Some(&(512, 3)));
        assert_eq!(sizes.last(), Some(&(256, 1)));
        assert!(sizes.contains(&(512, 1)));
        // The history is not a step: it has no knob in a tier at all, and every rung has the
        // quality fields that the pass reads.
        assert!(rungs.iter().all(|t| t.octaves >= 1 && t.block >= 1));
    }

    #[test]
    fn every_machine_has_a_ladder_that_starts_at_the_floor_and_ends_at_its_own_ceiling() {
        for (profile, rq, rungs) in [
            (machine::Profile::LOW_END, true, 1),
            (big().limited_to(machine::Profile::LOW_END), true, 1),
            (big(), false, 1),
            (
                machine::Profile {
                    ray_queries: false,
                    ..big()
                },
                true,
                1,
            ),
            (mid(), true, 1 + 2 + 2 + 2 + 3 + 1 + 1),
            (big(), true, 1 + 2 + 2 + 2 + 3 + 2 + 1),
        ] {
            let ladder = ladder_for_machine(&profile, rq);
            assert_eq!(ladder.len(), rungs, "{profile:?}, ray queries {rq}");
            assert_eq!(ladder[0], CloudTier::FLOOR);
            assert_eq!(
                ladder.last().copied(),
                Some(CloudTier::for_machine(&profile, rq))
            );
            assert_eq!(has_ladder(&profile, rq), rungs > 1);
        }
        // The middle machine's ceiling has what it can carry: the same cache and fewer cascades than
        // the big one's, and the same everything else.
        let (mid_top, big_top) = (
            *ladder_for_machine(&mid(), true).last().unwrap(),
            *ladder_for_machine(&big(), true).last().unwrap(),
        );
        assert_eq!(mid_top.cache_levels, big_top.cache_levels);
        assert!(mid_top.cache_levels > 0);
        assert!(mid_top.shadow.unwrap().cascades < big_top.shadow.unwrap().cascades);
    }

    #[test]
    fn the_players_cap_holds_the_top_rung_and_the_names_are_ordered() {
        let rungs = big_ladder();
        let top = |q: CloudQuality| q.top(&rungs);
        assert_eq!(top(CloudQuality::Low), 0);
        assert_eq!(top(CloudQuality::Auto), rungs.len() - 1);
        assert!(top(CloudQuality::Low) < top(CloudQuality::Medium));
        assert!(top(CloudQuality::Medium) < top(CloudQuality::High));
        assert!(top(CloudQuality::High) < top(CloudQuality::Auto));
        // Medium: half resolution, one octave, the machine's cache and shadows. High: full
        // resolution, two octaves, no extras. Auto: the ceiling.
        let medium = rungs[top(CloudQuality::Medium)];
        assert_eq!((medium.block, medium.octaves), (2, 1));
        assert_eq!(medium.cache_levels, MAX_LEVELS as u32);
        let high = rungs[top(CloudQuality::High)];
        assert_eq!((high.block, high.octaves, high.extras.any()), (1, 2, false));
        // A machine that is only the floor has the floor for all of them.
        let floor = ladder_for_machine(&machine::Profile::LOW_END, true);
        for q in CloudQuality::ALL {
            assert_eq!(q.top(&floor), 0, "{q:?}");
        }
        // The names round trip, and the key's step comes round.
        for q in CloudQuality::ALL {
            assert_eq!(CloudQuality::from_name(q.name()), Some(q));
        }
        assert_eq!(CloudQuality::from_name("ultra"), None);
        assert_eq!(CloudQuality::default(), CloudQuality::Auto);
        assert_eq!(CloudQuality::High.next(), CloudQuality::Auto);
    }

    // ---- The controller, on a synthetic machine whose cost is a function of the rung.

    const DT: f64 = 1.0 / 60.0;

    /// Runs `controller` for `seconds` at 60 frames a second, each frame measuring `cost(rung)`.
    /// Returns the rung after every frame.
    fn run(
        controller: &mut Controller,
        seconds: f64,
        mut cost: impl FnMut(usize) -> f64,
    ) -> Vec<usize> {
        let frames = (seconds / DT).round() as usize;
        (0..frames)
            .map(|_| {
                controller.observe(cost(controller.rung()), DT);
                controller.rung()
            })
            .collect()
    }

    /// A cost that is 1.3 times a rung within a resolution and 4 times at each change of it (the
    /// pixels), `at_floor` milliseconds at the floor.
    fn modelled(ladder: &[CloudTier], at_floor: f64) -> impl Fn(usize) -> f64 + use<> {
        let mut costs = vec![at_floor];
        for pair in ladder.windows(2) {
            // Written out, not `growth`: the controller's guess is what is tried against it.
            let step = if pair[0].march_block() == pair[1].march_block() {
                1.3
            } else {
                4.0
            };
            costs.push(costs.last().unwrap() * step);
        }
        move |rung| costs[rung]
    }

    fn controller() -> Controller {
        let rungs = big_ladder();
        let top = rungs.len() - 1;
        Controller::new(rungs, top, 60.0)
    }

    #[test]
    fn it_starts_at_the_medium_rung_and_a_load_in_the_band_changes_nothing() {
        let mut c = controller();
        let medium = CloudQuality::Medium.top(c.ladder());
        assert!(
            medium < c.status().top,
            "the machine has rungs above Medium"
        );
        assert_eq!(c.rung(), medium, "not at the ceiling");
        // Under a cap below Medium it starts at the cap.
        let mut low = Controller::new(big_ladder(), 2, 60.0);
        assert_eq!(low.rung(), 2);
        low.set_top(0);
        assert_eq!(low.rung(), 0);
        let start = c.rung();
        // 0.7 to 1.0 of the budget: not over, not enough room to climb.
        let budget = c.status().budget_ms;
        let rungs = run(&mut c, 60.0, |_| budget * 0.85);
        assert!(rungs.iter().all(|&r| r == start), "held for a minute");
    }

    #[test]
    fn a_heavy_synthetic_load_takes_it_to_the_floor_and_it_stays_there_however_long_it_lasts() {
        let mut c = controller();
        let budget = c.status().budget_ms;
        // Every rung costs five times the budget: even the floor is over.
        let rungs = run(&mut c, 20.0, |_| budget * 5.0);
        assert_eq!(*rungs.last().unwrap(), 0, "the floor");
        let reached = rungs.iter().position(|&r| r == 0).unwrap();
        assert!(
            (reached as f64) * DT <= 6.0,
            "{} s to the floor from {} rungs up",
            reached as f64 * DT,
            c.ladder().len() - 1
        );
        // A long load (ten minutes) never takes it below it, panics or moves it.
        let long = run(&mut c, 600.0, |_| budget * 50.0);
        assert!(long.iter().all(|&r| r == 0));
        assert_eq!(c.tier(), CloudTier::FLOOR);
    }

    #[test]
    fn a_light_load_takes_it_to_the_ceiling_and_it_stays_there() {
        let mut c = controller();
        let budget = c.status().budget_ms;
        run(&mut c, 20.0, |_| budget * 10.0);
        assert_eq!(c.rung(), 0);
        // The load goes: it climbs to the top, a few rungs at a time while the room is wide.
        let rungs = run(&mut c, 40.0, |_| budget * 0.02);
        assert_eq!(*rungs.last().unwrap(), c.status().top);
        assert_eq!(c.tier(), CloudTier::CEILING);
        let at = rungs.iter().position(|&r| r == c.status().top).unwrap();
        assert!(
            at as f64 * DT <= 20.0,
            "{} s to the ceiling from the floor",
            at as f64 * DT
        );
        // A long light load: it stays at the top.
        let long = run(&mut c, 600.0, |_| budget * 0.02);
        assert!(long.iter().all(|&r| r == c.status().top));
    }

    #[test]
    fn it_settles_where_the_cost_meets_the_budget_and_stays() {
        // 0.1 ms at the floor, 30% more a rung and four times at a change of resolution: the rung that
        // fits 1.33 ms is where the cost passes it.
        let mut c = controller();
        let cost = modelled(c.ladder(), 0.1);
        let budget = c.status().budget_ms;
        let fits = (0..c.ladder().len())
            .rev()
            .find(|&r| cost(r) <= budget)
            .unwrap();
        let rungs = run(&mut c, 120.0, &cost);
        let settled = &rungs[rungs.len() - 600..];
        assert!(
            settled.iter().all(|&r| r == settled[0]),
            "still moving after two minutes"
        );
        // It settles at the rung that fits or the one above it (the one above is within the band's
        // slack), never well past it.
        assert!(
            (fits..=fits + 1).contains(&settled[0]),
            "settled at {}, the budget fits {fits}",
            settled[0]
        );
        assert!(cost(settled[0]) <= budget * DOWN_ABOVE);
    }

    #[test]
    fn a_cost_that_wobbles_across_the_budget_does_not_pump_inside_a_second() {
        // Alternating 0.8 and 1.2 of the budget every frame, and 3 frames at 0.9 to 1 at 1.3: the
        // window's mean is the budget, and no frame of the first second moves the rung.
        for pattern in [[0.8, 1.2, 0.8, 1.2], [0.9, 0.9, 0.9, 1.3]] {
            let mut c = controller();
            let budget = c.status().budget_ms;
            let start = c.rung();
            let mut i = 0;
            let first_second = run(&mut c, 1.0, |_| {
                i += 1;
                budget * pattern[i % 4]
            });
            assert!(first_second.iter().all(|&r| r == start), "{pattern:?}");
            // And it does not move afterwards: a mean on the budget is in the band.
            let after = run(&mut c, 60.0, |_| {
                i += 1;
                budget * pattern[i % 4]
            });
            assert!(after.iter().all(|&r| r == start), "{pattern:?} after");
        }
    }

    #[test]
    fn a_hitch_is_not_a_load() {
        let mut c = controller();
        let budget = c.status().budget_ms;
        let start = c.rung();
        // A frame in thirty in which the passes took twenty times the budget, for a minute: the
        // worst tenth of a window is thrown away.
        let mut i = 0;
        let rungs = run(&mut c, 60.0, |_| {
            i += 1;
            if i % 30 == 0 {
                budget * 20.0
            } else {
                budget * 0.8
            }
        });
        assert!(rungs.iter().all(|&r| r == start));
    }

    #[test]
    fn a_change_is_over_about_a_second_and_is_one_step_at_a_time_unless_far_over() {
        let mut c = controller();
        let budget = c.status().budget_ms;
        let top = c.rung();
        // A load 1.2 times the budget: a rung down after the first window, not before.
        let frames_in_a_window = (WINDOW_S / DT).round() as usize;
        let mut changes = Vec::new();
        for n in 0..4 * frames_in_a_window {
            if let Some(change) = c.observe(budget * 1.2, DT) {
                changes.push((n, change));
            }
        }
        let (first_at, first) = changes[0];
        assert!(
            first_at + 1 >= frames_in_a_window,
            "not before the window is full"
        );
        assert_eq!(
            (first.from, first.to),
            (top, top - 1),
            "one rung for a mild overload"
        );
        // Far over (8 times): up to the most rungs at once.
        let mut c = controller();
        let mut far = None;
        for _ in 0..2 * frames_in_a_window {
            far = far.or(c.observe(budget * 8.0, DT));
        }
        let far = far.expect("a change");
        assert_eq!(far.from - far.to, MAX_DOWN);
    }

    #[test]
    fn a_rung_that_did_not_fit_is_not_tried_again_at_once_and_less_often_each_time() {
        // The rungs up to 10 fit (0.6 of the budget, the full resolution's 4 times the half's) and the
        // two above do not (1.5): the climb is tried, fails, and is held off for longer each time.
        let mut c = controller();
        let budget = c.status().budget_ms;
        let wall = 11;
        assert!(c.status().top >= wall);
        let cost = move |r: usize| match r {
            0..=7 => budget * 0.15,
            8..=10 => budget * 0.6,
            _ => budget * 1.5,
        };
        let rungs = run(&mut c, 300.0, cost);
        let arrived = rungs
            .iter()
            .position(|&r| r == wall - 1)
            .expect("it climbs");
        let rungs = &rungs[arrived..];
        let tries = rungs
            .windows(2)
            .filter(|w| w[0] < w[1] && w[1] >= wall)
            .count();
        assert!(
            tries <= 6,
            "{tries} tries at the rung that does not fit in 5 minutes"
        );
        // It spends nearly all the time below it, and never goes under that.
        let at_wall = rungs.iter().filter(|&&r| r >= wall).count();
        assert!(
            at_wall * 10 < rungs.len(),
            "{at_wall} frames of {} at the wall",
            rungs.len()
        );
        assert!(rungs.iter().all(|&r| r + 3 >= wall));
        // Between the tries is at least the first hold.
        let climbs: Vec<usize> = rungs
            .windows(2)
            .enumerate()
            .filter(|(_, w)| w[0] < w[1] && w[1] >= wall)
            .map(|(i, _)| i)
            .collect();
        for pair in climbs.windows(2) {
            assert!((pair[1] - pair[0]) as f64 * DT >= BACKOFF_FIRST_S);
        }
        if climbs.len() >= 3 {
            assert!(
                climbs[2] - climbs[1] > climbs[1] - climbs[0],
                "the hold grows"
            );
        }
    }

    #[test]
    fn a_resolution_rung_that_costs_four_times_is_not_climbed_into_over_the_budget() {
        // The cost is 4 times at every change of resolution (the pixels), and the machine has room for
        // the half resolution and not for the full: a climb that assumed 1.3 a rung would take the
        // full resolution's rung over the budget, and again at each retry. It predicts the 4 and never
        // goes: not one window over the budget in five minutes.
        let mut c = controller();
        let budget = c.status().budget_ms;
        let medium = CloudQuality::Medium.top(c.ladder());
        // Medium costs 0.4 of the budget, the full resolution's rung 1.6: it fits one and not the other.
        let at_medium = modelled(c.ladder(), 1.0)(medium);
        let slow = modelled(c.ladder(), 0.4 * budget / at_medium);
        let mut over = 0;
        let mut at = Vec::new();
        for _ in 0..(300.0 / DT) as usize {
            let ms = slow(c.rung());
            if ms > budget * DOWN_ABOVE {
                over += 1;
            }
            c.observe(ms, DT);
            at.push(c.rung());
        }
        assert!(
            (over as f64 * DT) <= WINDOW_S,
            "{:.1} s over the budget",
            over as f64 * DT
        );
        let last = *at.last().unwrap();
        assert!(
            slow(last) <= budget * DOWN_ABOVE,
            "it ended over the budget at {last}"
        );
        // And the same machine, with room for it, does climb into the full resolution and on.
        let mut c = controller();
        let roomy = modelled(c.ladder(), 0.004);
        run(&mut c, 120.0, &roomy);
        assert!(c.rung() > medium, "no room used: rung {}", c.rung());
    }

    #[test]
    fn a_new_cap_takes_the_rung_down_at_once_and_a_higher_one_lets_it_climb() {
        let rungs = big_ladder();
        let medium = CloudQuality::Medium.top(&rungs);
        let mut c = controller();
        c.set_top(medium);
        assert_eq!(c.rung(), medium, "a lower cap is taken at once");
        // A light load does not take it past the cap.
        let budget = c.status().budget_ms;
        let held = run(&mut c, 60.0, |_| budget * 0.01);
        assert!(held.iter().all(|&r| r == medium));
        // Raised, it climbs.
        c.set_top(rungs.len() - 1);
        let climbed = run(&mut c, 40.0, |_| budget * 0.01);
        assert_eq!(*climbed.last().unwrap(), rungs.len() - 1);
    }

    #[test]
    fn the_floor_alone_is_a_ladder_with_nowhere_to_go() {
        let mut c = Controller::new(vec![CloudTier::FLOOR], 5, 60.0);
        assert_eq!((c.rung(), c.status().top, c.status().rungs), (0, 0, 1));
        let budget = c.status().budget_ms;
        for load in [100.0, 0.0, 1.0, 1000.0] {
            let rungs = run(&mut c, 30.0, |_| budget * load);
            assert!(rungs.iter().all(|&r| r == 0));
        }
        assert_eq!(c.tier(), CloudTier::FLOOR);
    }

    #[test]
    fn a_measure_that_is_not_a_number_and_a_stall_of_a_frame_are_not_a_load() {
        let mut c = controller();
        let start = c.rung();
        for ms in [f64::NAN, f64::INFINITY, -1.0] {
            assert_eq!(c.observe(ms, DT), None);
        }
        // A frame that took ten seconds counts as a quarter of one, not as ten windows.
        let budget = c.status().budget_ms;
        for _ in 0..3 {
            c.observe(budget * 0.8, 10.0);
        }
        assert_eq!(c.rung(), start);
        assert_eq!(c.observe(budget * 0.8, f64::NAN), None);
    }

    #[test]
    fn the_budget_follows_the_target_rate() {
        let mut c = controller();
        let at_60 = c.status().budget_ms;
        c.set_target_hz(144.0);
        assert!(c.status().budget_ms < at_60 * 0.5);
        // A cost that fits at 60 Hz is over at 144.
        let cost = at_60 * 0.9;
        let start = c.rung();
        let rungs = run(&mut c, 10.0, |_| cost);
        assert!(*rungs.last().unwrap() < start);
    }

    #[test]
    fn a_device_that_is_not_timed_is_held_at_the_medium_cap_at_most() {
        let rungs = big_ladder();
        let mut control = CloudControl::new(rungs.clone(), CloudQuality::Auto, 60.0);
        let medium = CloudQuality::Medium.top(&rungs);
        assert_eq!(control.tier(), rungs[medium], "it starts at Medium");
        control.unmeasured();
        assert_eq!(control.controller().rung(), medium);
        // Nothing it is told moves it, and a higher cap is held to the same.
        for _ in 0..600 {
            assert_eq!(control.observe(0.0, DT), None);
        }
        control.set_quality(CloudQuality::Auto);
        assert_eq!(control.controller().rung(), medium);
        control.set_quality(CloudQuality::Low);
        assert_eq!(control.tier(), CloudTier::FLOOR);
    }

    #[test]
    fn the_control_applies_the_players_cap_to_the_ladder() {
        let rungs = big_ladder();
        for q in CloudQuality::ALL {
            let control = CloudControl::new(rungs.clone(), q, 60.0);
            assert_eq!(control.quality(), q);
            assert_eq!(
                control.controller().rung(),
                start_rung(&rungs, q.top(&rungs))
            );
            assert_eq!(control.tier(), rungs[start_rung(&rungs, q.top(&rungs))]);
        }
    }
}
