//! Throwaway (#785; #786, #790 to #793): the far-view picture session. `client far-view run` draws
//! one **run**: one place (and one brick variant), one process, one load. It goes through the
//! settings from **coarse to fine** by changing the bands of the loaded world, which loads the same
//! ground in all as loading the finest first, and has the two-part pictures after minutes.
//!
//! Only what the picture shows is loaded in full ([`render::lod::keep_in_picture`]), and the picture
//! is a narrower strip of the 2560 x 1440 frame: the same 1440 rows, field of view and pixel size,
//! fewer columns. Every setting that is compared uses the same strip.
//!
//! **Step 1 (#790).** The runs `<view>-today` and `<view>-step1` compare today's ground with the far
//! Voxels from 500 m, on the whole 2560 x 1440 frame. They differ in the bricks too (far bushes and
//! leaf trunks), which a process reads once, so each is a run of its own. Both keep their pictures
//! in the view's folder, side by side. The forest and mountains runs also fly at a hill ([`Approach`]).

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use brick_store::VOXELS_PER_METRE;
use planet_gen::planet::Planet;
use render::daylight::{DaySky, PINNED_DATE, SkyFit, latitude_degrees};
use render::far_look::{self, FarLook};
use render::lod::{Bands, InPicture, LEVELS};
use render::{Camera, Offscreen, Resolution};

use super::flight::{Flight, Pose, V3};
use super::offline::{draw, stream_to};
use super::places::PlanetPlaces;
use super::script::Script;
use crate::bench::lookdev::tour::World as TourWorld;
use crate::bench::realtime::{Built, GenHooks, build_full};
use crate::bench::write_png;
use crate::world::World;

/// Planned end of a session, and its hard end, in seconds from its start. Long enough that no
/// step-1 run is cut when each takes [`RUN_SLACK`] times its guess.
pub const PLANNED_S: f64 = 570.0 * 60.0;
pub const HARD_S: f64 = 600.0 * 60.0;

/// The columns of the strip of an old run, of the 2560 that the whole frame has.
pub const WIDTH: u32 = 960;
const FULL_WIDTH: u32 = 2560;
const HEIGHT: u32 = 1440;
/// The camera's vertical field of view.
const VFOV: f64 = 70.0 * std::f64::consts::PI / 180.0;
/// Kept in full around the picture: degrees past each edge of it, and metres about the camera.
const MARGIN_DEG: f64 = 8.0;
const NEAR_M: f64 = 30.0;
/// The camera of the picture region stands this far behind the real one, in metres.
const APEX_BACK_M: f64 = 10.0;

/// Process start and the Planet's map, in seconds (a guess).
const START_S: f64 = 60.0;
/// One look's two stills and measures, and one look's clips, in seconds (guesses).
const LOOK_S: f64 = 15.0;
const CLIP_S: f64 = 30.0;
/// A run may take this many times its guessed time before its finer settings are cut.
const RUN_SLACK: f64 = 3.0;

/// One band setting: the near bias and the far one. An old setting is far past 100 m at once; the
/// step-1 setting is what the game draws (`client_bands`: far past 500 m, on a ramp).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Setting {
    pub name: &'static str,
    near: f32,
    far: f32,
    step_1: bool,
}

const fn setting(name: &'static str, near: f32, far: f32) -> Setting {
    Setting {
        name,
        near,
        far,
        step_1: false,
    }
}

const TWO_3: Setting = setting("two-3", 0.8, 3.0);
const TWO_2: Setting = setting("two-2", 0.8, 2.0);
const TWO_1: Setting = setting("two-1", 0.8, 1.0);
const TODAY: Setting = setting("today", 0.8, 0.8);
const PLAIN_3: Setting = setting("plain-3", 3.0, 3.0);
const PLAIN_2: Setting = setting("plain-2", 2.0, 2.0);
const STEP_1: Setting = Setting {
    step_1: true,
    ..setting("step-1", 0.8, 2.0)
};

impl Setting {
    /// `coarser` multiplies both biases: 1 but for a proof run on a machine with little memory.
    fn bands(self, coarser: f32) -> Bands {
        if self.step_1 {
            return crate::client_bands(self.near * coarser);
        }
        Bands::standard(f64::from(self.near * coarser)).coarser_past_at_once(
            100.0 * VOXELS_PER_METRE,
            f64::from(self.far) / f64::from(self.near),
        )
    }
}

/// A shader-only variant of a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub name: &'static str,
    noise_fade: bool,
    haze: u8,
}

const fn look(name: &'static str, noise_fade: bool, haze: u8) -> Look {
    Look {
        name,
        noise_fade,
        haze,
    }
}

const BASE: Look = look("base", false, 0);
const FADE: Look = look("fade", true, 0);
const HAZE_1: Look = look("haze1", false, 1);
const HAZE_2: Look = look("haze2", false, 2);
const HAZE_3: Look = look("haze3", false, 3);

/// One setting of a run: what is drawn of it, and the guessed seconds to fill the view.
#[derive(Clone, Debug)]
pub struct Step {
    pub setting: Setting,
    pub looks: &'static [Look],
    /// The looks that also get moving clips.
    pub clips: &'static [Look],
    pub fill_s: f64,
    /// The guessed seconds of one look's clips.
    clip_s: f64,
}

impl Step {
    pub fn guess_s(&self) -> f64 {
        self.fill_s + self.shots_s()
    }

    fn shots_s(&self) -> f64 {
        LOOK_S * self.looks.len() as f64 + self.clip_s * self.clips.len() as f64
    }
}

/// One process: a place, a brick variant and its settings, coarse to fine.
#[derive(Clone, Debug)]
pub struct Plan {
    pub id: &'static str,
    pub place: &'static str,
    /// What `BHAYANAK_FAR_BRICKS` must be ("" is today's bricks).
    pub bricks: &'static str,
    /// The folder of its pictures: the runs of one folder are shown side by side.
    folder: &'static str,
    /// The columns of the picture.
    width: u32,
    /// Its clip flies at a hill ([`Approach`]), not sideways and then ahead from the still camera.
    approach: bool,
    pub steps: Vec<Step>,
}

impl Plan {
    pub fn guess_s(&self) -> f64 {
        START_S + self.steps.iter().map(Step::guess_s).sum::<f64>()
    }

    /// The plan with only the steps that `keep` picks, as a resumed run has them. A step's fill
    /// time takes over that of the steps left out before it: their ground has to be loaded too.
    fn only(&self, keep: impl Fn(&Step) -> bool) -> Plan {
        let mut left_out = 0.0;
        let mut steps: Vec<Step> = Vec::new();
        for step in &self.steps {
            // The plain settings are coarser than what is loaded before them: they add nothing.
            let plain = step.setting.name.starts_with("plain");
            if !keep(step) {
                left_out += if plain { 0.0 } else { step.fill_s };
                continue;
            }
            let mut step = step.clone();
            if !plain {
                step.fill_s += left_out;
                left_out = 0.0;
            } else if steps.is_empty() {
                // A cold load of a coarse setting: about what the first one takes.
                step.fill_s = self.steps[0].fill_s;
            }
            steps.push(step);
        }
        Plan {
            steps,
            ..self.clone()
        }
    }
}

fn step(setting: Setting, looks: &'static [Look], clips: &'static [Look], fill_s: f64) -> Step {
    Step {
        setting,
        looks,
        clips,
        fill_s,
        clip_s: CLIP_S,
    }
}

/// The steps of a place with today's bricks. `scale` is the guessed fill time next to a ground
/// place's, and `today` says whether the run goes on to today's full detail, which takes most of
/// the time of a run.
fn place_steps(two_2: &'static [Look], today: bool, scale: f64) -> Vec<Step> {
    let mut steps = vec![
        step(TWO_3, &[BASE, FADE], &[BASE], 150.0 * scale),
        step(TWO_2, two_2, &[BASE, FADE], 120.0 * scale),
    ];
    if today {
        steps.push(step(TWO_1, &[BASE], &[], 630.0 * scale));
        steps.push(step(TODAY, &[BASE, FADE], &[BASE], 500.0 * scale));
    }
    // Coarser than what is loaded by now: nearly free.
    steps.push(step(PLAIN_3, &[BASE], &[], 5.0));
    steps.push(step(PLAIN_2, &[BASE], &[], 5.0));
    steps
}

/// The step-1 runs (#790): each view at today's setting and bricks, and at step 1 with its bricks.
/// The guesses are for the 4090, from the fills of its first two far-view sessions at 960 columns,
/// times 1.8 for the wider picture. No 4090 time of the step-1 setting was measured.
fn step_1_runs() -> Vec<Plan> {
    const ONE: &[Look] = &[BASE];
    const NONE: &[Look] = &[];
    let view = |id, place, folder, bricks, setting, fill_s, clip_s: Option<f64>| Plan {
        id,
        place,
        bricks,
        folder,
        width: FULL_WIDTH,
        approach: true,
        steps: vec![Step {
            clip_s: clip_s.unwrap_or(0.0),
            ..step(
                setting,
                ONE,
                if clip_s.is_some() { ONE } else { NONE },
                fill_s,
            )
        }],
    };
    const NEW: &str = "cover,trunk-leaf";
    let today = |id, place, folder, fill, clip| view(id, place, folder, "", TODAY, fill, clip);
    let far = |id, place, folder, fill, clip| view(id, place, folder, NEW, STEP_1, fill, clip);
    vec![
        today(
            "forest-today",
            "forest",
            "step1-forest",
            2500.0,
            Some(600.0),
        ),
        far(
            "forest-step1",
            "forest",
            "step1-forest",
            1500.0,
            Some(450.0),
        ),
        today(
            "mountains-today",
            "mountains",
            "step1-mountains",
            900.0,
            Some(600.0),
        ),
        far(
            "mountains-step1",
            "mountains",
            "step1-mountains",
            500.0,
            Some(450.0),
        ),
        today("grove-today", "grove", "step1-grove", 700.0, None),
        far("grove-step1", "grove", "step1-grove", 450.0, None),
        today("coast-today", "coast", "step1-coast", 900.0, None),
        far("coast-step1", "coast", "step1-coast", 500.0, None),
        today("high-today", "high", "step1-high", 150.0, None),
        far("high-step1", "high", "step1-high", 100.0, None),
    ]
}

/// Every run: the step-1 runs, then the old ones.
pub fn queue() -> Vec<Plan> {
    let mut runs = step_1_runs();
    runs.extend(old_runs());
    runs
}

/// The runs of the first two sessions, in order of value: first the two places that show the far Voxel size
/// against today's (the grove shows the 100 m line), which fit in one hour; then the other places,
/// without today's full detail; then the brick variants. What does not fit is left out from the end.
fn old_runs() -> Vec<Plan> {
    const HAZES: &[Look] = &[BASE, FADE, HAZE_1, HAZE_2, HAZE_3];
    // The grove is there for the far Voxel size: few looks, so that it ends within the hour.
    let mut grove = place_steps(&[BASE, FADE], true, 1.0);
    grove[1].clips = &[BASE];
    let plan = |id, place, bricks, steps| Plan {
        id,
        place,
        bricks,
        folder: id,
        width: WIDTH,
        approach: false,
        steps,
    };
    let mix = |id, place| {
        plan(
            id,
            place,
            "mix",
            vec![step(TWO_2, &[BASE, FADE], &[], 270.0)],
        )
    };
    let canopy = |id, place| {
        plan(
            id,
            place,
            "canopy",
            vec![
                step(TWO_3, &[BASE], &[], 150.0),
                step(TWO_2, &[BASE], &[], 120.0),
            ],
        )
    };
    // Two pixels with the bushes kept past the line where they end today, and the far trunks that
    // are drawn too wide in the colour of their leaves: what the owner chose (#790).
    let cover = plan(
        "forest-cover",
        "forest",
        "cover,trunk-leaf",
        vec![step(TWO_2, &[BASE], &[BASE], 270.0)],
    );
    vec![
        plan("forest", "forest", "", place_steps(HAZES, true, 1.0)),
        plan("grove", "grove", "", grove),
        plan("mountains", "mountains", "", place_steps(HAZES, false, 1.0)),
        plan("coast", "coast", "", place_steps(HAZES, false, 1.0)),
        cover,
        canopy("forest-canopy", "forest"),
        canopy("coast-canopy", "coast"),
        plan("high", "high", "", place_steps(HAZES, false, 0.5)),
        // Last: the proof pictures of the mixes showed next to no gain (2027-01-01).
        mix("mountains-mix", "mountains"),
        mix("coast-mix", "coast"),
    ]
}

/// Whether a run is worth starting: its first setting fits before the planned end.
fn may_start(now: f64, plan: &Plan, soft_end: f64) -> bool {
    plan.steps
        .first()
        .is_some_and(|s| now + START_S + s.guess_s() <= soft_end)
}

/// By when a run that starts at `now` is to be done, so that it cannot take the time of the next.
fn run_end(now: f64, plan: &Plan, soft_end: f64) -> f64 {
    soft_end.min(now + RUN_SLACK * plan.guess_s())
}

// ---- The command line.

const USAGE: &str = "usage: client far-view plan\n       \
    client far-view run --run ID --shots DIR --out DIR --soft-end UNIX --hard-end UNIX\n           \
    [--width N] [--settings a,b] [--coarser N] [--no-clips] [--clips-only] [--at-hill] [--fill-cap S] [--quick]\n       \
    client far-view index --out DIR";

#[derive(Debug)]
struct Args {
    run: String,
    shots: PathBuf,
    out: PathBuf,
    soft_end: f64,
    hard_end: f64,
    /// The run's own width if not given.
    width: Option<u32>,
    /// Only these settings, if not empty (for a proof run on a small machine).
    settings: Vec<String>,
    clips: bool,
    /// The approach clip alone, with no stills first: only what it shows is loaded.
    clips_only: bool,
    /// The still camera over a hill ([`Approach`]) instead of the place's own, with coarse ground
    /// nearer and farther than what is compared, and a short clip from it.
    at_hill: bool,
    /// The most seconds to wait for the view of a still.
    fill_cap: Option<f64>,
    /// With `--at-hill`: how far the limit is, in place of [`HILL_LIMIT_M`].
    limit_km: Option<f64>,
    /// Every bias times this (for a proof run).
    coarser: f32,
    /// Few clip, timing and shimmer frames (for a proof run).
    quick: bool,
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn parse(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let now = unix_now();
    let mut parsed = Args {
        run: String::new(),
        shots: PathBuf::from("far-view"),
        out: PathBuf::from("far-view-out"),
        soft_end: now + PLANNED_S,
        hard_end: now + HARD_S,
        width: None,
        settings: Vec::new(),
        clips: true,
        clips_only: false,
        at_hill: false,
        fill_cap: None,
        limit_km: None,
        coarser: 1.0,
        quick: false,
    };
    let mut args = args;
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or(format!("{flag} takes a value"));
        match flag.as_str() {
            "--run" => parsed.run = value()?,
            "--shots" => parsed.shots = value()?.into(),
            "--out" => parsed.out = value()?.into(),
            "--soft-end" => parsed.soft_end = value()?.parse().map_err(|e| format!("{e}"))?,
            "--hard-end" => parsed.hard_end = value()?.parse().map_err(|e| format!("{e}"))?,
            "--width" => parsed.width = Some(value()?.parse().map_err(|e| format!("{e}"))?),
            "--settings" => parsed.settings = value()?.split(',').map(str::to_string).collect(),
            "--no-clips" => parsed.clips = false,
            "--clips-only" => parsed.clips_only = true,
            "--at-hill" => parsed.at_hill = true,
            "--fill-cap" => parsed.fill_cap = Some(value()?.parse().map_err(|e| format!("{e}"))?),
            "--limit-km" => parsed.limit_km = Some(value()?.parse().map_err(|e| format!("{e}"))?),
            "--coarser" => parsed.coarser = value()?.parse().map_err(|e| format!("{e}"))?,
            "--quick" => parsed.quick = true,
            other => return Err(format!("unknown option {other}")),
        }
    }
    if let Some(width) = parsed.width.filter(|w| !(64..=FULL_WIDTH).contains(w)) {
        return Err(format!("--width is {width}, not 64 to {FULL_WIDTH}"));
    }
    if !(1.0..=8.0).contains(&parsed.coarser) {
        return Err(format!("--coarser is {}, not 1 to 8", parsed.coarser));
    }
    Ok(parsed)
}

/// `client far-view ...`. The exit status is 0 (done or nothing to do), 1 (an error) or 2 (a view
/// that did not fill in time).
pub fn main(mut args: impl Iterator<Item = String>) -> ExitCode {
    let command = args.next().unwrap_or_default();
    let result = match command.as_str() {
        "plan" => {
            print_plan();
            Ok(0)
        }
        "run" => parse(args).map_err(Into::into).and_then(|args| run(&args)),
        "index" => parse(args)
            .map_err(Box::<dyn Error>::from)
            .and_then(|args| {
                write_index(&args.out)?;
                Ok(0)
            }),
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(status) => ExitCode::from(status),
        Err(e) => {
            eprintln!("far-view: {e}");
            ExitCode::FAILURE
        }
    }
}

fn print_plan() {
    let mut at = 0.0;
    let session = step_1_runs().len();
    println!("run             bricks   guess  ends at  settings (guessed fill s)");
    for (n, plan) in queue().into_iter().enumerate() {
        at += plan.guess_s();
        let steps: Vec<String> = plan
            .steps
            .iter()
            .map(|s| format!("{} ({:.0})", s.setting.name, s.fill_s))
            .collect();
        println!(
            "{:<15} {:<7} {:>5.0}m {:>6.0}m  {}{}",
            plan.id,
            if plan.bricks.is_empty() {
                "today"
            } else {
                plan.bricks
            },
            plan.guess_s() / 60.0,
            at / 60.0,
            steps.join(", "),
            // The script leaves these out unless they are named.
            if n >= session { "  [old]" } else { "" }
        );
    }
    println!(
        "planned end {:.0} min, hard end {:.0} min; all times are guesses; the old runs are extra",
        PLANNED_S / 60.0,
        HARD_S / 60.0
    );
}

/// The part of the world a camera's strip `width` columns wide shows.
fn picture(camera: &Camera, width: u32) -> InPicture {
    let (tan_h, tan_v) = tans(width, MARGIN_DEG);
    let forward = camera.forward();
    let right = camera.right();
    let up = [
        right[1] * forward[2] - right[2] * forward[1],
        right[2] * forward[0] - right[0] * forward[2],
        right[0] * forward[1] - right[1] * forward[0],
    ];
    InPicture {
        apex: std::array::from_fn(|a| {
            camera.position[a] - forward[a] * APEX_BACK_M * VOXELS_PER_METRE
        }),
        forward,
        right,
        up,
        tan_h,
        tan_v,
        near: NEAR_M * VOXELS_PER_METRE,
        floor: 0.0,
        judged_from: 0.0,
        limit: f64::MAX,
    }
}

/// [`Args::at_hill`]: what is compared is from 400 m out. The limit lies past all that is seen: nearer, it draws flat blocks on the horizon. Nearer than 350 m, where the looks
/// are the same, nothing is loaded finer than at 350 m.
const HILL_FLOOR_M: f64 = 350.0;
const HILL_JUDGED_FROM_M: f64 = 400.0;
const HILL_LIMIT_M: f64 = 12_000.0;

/// The tangents of the half angles of the strip, `margin` degrees past its edges. The strip keeps
/// the frame's vertical field of view and pixel size, so its half width in tangents is the frame's
/// times `width / 2560`, which is `tan(vfov / 2) * width / 1440`.
fn tans(width: u32, margin: f64) -> (f64, f64) {
    let v = (VFOV / 2.0).tan();
    let h = v * f64::from(width) / f64::from(HEIGHT);
    let widen = |t: f64| (t.atan() + margin.to_radians()).tan();
    (widen(h), widen(v))
}

// ---- The approach clip.

const FPS: f64 = 30.0;
/// The walk and then the faster flight of the approach: seconds and metres a second.
const WALK_S: f64 = 3.0;
const WALK_MPS: f64 = 1.5;
const FLIGHT_S: f64 = 12.0;
const FLIGHT_MPS: f64 = 58.0;
/// Metres from the camera to the hill at the start: the ground of the hill then crosses the bands'
/// 1014 m, 717 m and 507 m on the way, which ends about 450 m from it.
const HILL_FROM_M: f64 = 1150.0;
/// The least height over the ground on the way, in metres: over the trees.
const CLEARANCE_M: f64 = 40.0;

/// How an [`Approach`] goes.
#[derive(Clone, Copy, Debug)]
struct Way {
    /// Metres from the camera to the hill at the start, and the least height over it.
    from_m: f64,
    least_climb_m: f64,
    walk_s: f64,
    walk_mps: f64,
    flight_s: f64,
    flight_mps: f64,
}

impl Way {
    /// The metres flown after `t` seconds.
    fn flown_m(&self, t: f64) -> f64 {
        self.walk_mps * t.min(self.walk_s) + self.flight_mps * (t - self.walk_s).max(0.0)
    }

    fn seconds(&self) -> f64 {
        self.walk_s + self.flight_s
    }
}

const LONG_WAY: Way = Way {
    from_m: HILL_FROM_M,
    least_climb_m: 100.0,
    walk_s: WALK_S,
    walk_mps: WALK_MPS,
    flight_s: FLIGHT_S,
    flight_mps: FLIGHT_MPS,
};

/// From 220 m over a hill 930 m ahead, 150 m forward in 10 s: ground crosses the 500 m line.
const SHORT_WAY: Way = Way {
    from_m: 930.0,
    least_climb_m: 220.0,
    walk_s: 0.0,
    walk_mps: 0.0,
    flight_s: 10.0,
    flight_mps: 15.0,
};

/// A straight flight at the ground in the middle of the place's still picture, or the first below it. It comes from the
/// Planet's ground alone, so that every setting and brick variant flies the same path.
#[derive(Clone, Copy, Debug)]
struct Approach {
    start: V3,
    /// A unit vector, from the start to the hill.
    forward: V3,
    /// The hill's height over the camera's start, and the least height over the ground on the way,
    /// in metres.
    above_hill_m: f64,
    lowest_m: f64,
    way: Way,
}

impl Approach {
    /// `position` and `forward` are the still camera's; `over_ground` gives the metres that a
    /// position is over the ground.
    fn new(
        position: V3,
        forward: V3,
        over_ground: &dyn Fn(V3) -> f64,
        way: Way,
    ) -> Result<Self, String> {
        let v = VOXELS_PER_METRE;
        let add = |a: V3, b: V3, k: f64| -> V3 { std::array::from_fn(|i| a[i] + b[i] * k) };
        let dot = |a: V3, b: V3| a.iter().zip(&b).map(|(a, b)| a * b).sum::<f64>();
        let unit = |a: V3| {
            let n = dot(a, a).sqrt();
            a.map(|c| c / n)
        };
        // Looking level or up over a valley there is no ground there: then a degree lower each
        // try.
        let down = unit(position);
        let hill = (0..=30)
            .find_map(|degrees| {
                let ray = match degrees {
                    0 => forward,
                    _ => unit(add(forward, down, -f64::from(degrees).to_radians().tan())),
                };
                (1..=5_000)
                    .map(|n| add(position, ray, f64::from(n) * 2.0 * v))
                    .find(|&p| over_ground(p) <= 0.0)
            })
            .ok_or("no ground ahead within 10 km")?;
        let up = unit(hill);
        let back = add(position, hill, -1.0);
        let level = unit(add(back, up, -dot(back, up)));
        let travel = way.flown_m(way.seconds());
        // Climb until the way is clear and the hill is in sight all along it.
        for climb in (0..=50).map(|n| way.least_climb_m + f64::from(n) * 10.0) {
            let along = (way.from_m * way.from_m - climb * climb).sqrt();
            let start = add(add(hill, level, along * v), up, climb * v);
            let forward = unit(add(hill, start, -1.0));
            let at = |m: f64| over_ground(add(start, forward, m * v));
            let lowest_m = (0..=travel as u32)
                .step_by(2)
                .map(|m| at(f64::from(m)))
                .fold(f64::MAX, f64::min);
            let seen = (travel as u32..(way.from_m - 20.0) as u32)
                .step_by(2)
                .all(|m| at(f64::from(m)) > 0.0);
            if lowest_m >= CLEARANCE_M && seen {
                return Ok(Self {
                    start,
                    forward,
                    above_hill_m: climb,
                    lowest_m,
                    way,
                });
            }
        }
        Err("no clear way at the hill from under 500 m over the least height".into())
    }

    /// The still camera's pose moved to where the flight is after `t` seconds.
    fn pose(&self, still: Pose, t: f64) -> Pose {
        let m = self.way.flown_m(t) * VOXELS_PER_METRE;
        Pose {
            position: std::array::from_fn(|a| self.start[a] + self.forward[a] * m),
            forward: self.forward,
            ..still
        }
    }
}

// ---- A run.

struct Session<'a> {
    args: &'a Args,
    plan: &'a Plan,
    dir: PathBuf,
    world: World,
    gpu: Offscreen,
    fit: SkyFit,
    render: super::script::Render,
    date: u32,
    /// The noon pose and the low-sun pose of the place's shot file, at one spot.
    noon: Pose,
    low: Pose,
    ground_up: V3,
    approach: Option<Approach>,
}

/// The height of the sun in a low-sun still. Morning, because in the one place tried, an evening
/// sun under about 30 degrees gave no sunlight on any ground in view (cause not found).
const LOW_SUN_DEGREES: f64 = 24.0;

/// The morning time of day with the sun `degrees` up, or three quarters of its noon height if that
/// is less (a winter noon can be lower than `degrees`); none if the sun does not rise.
fn morning_at(fit: &SkyFit, date: u32, latitude: f64, degrees: f64) -> Option<f64> {
    let up = |t: f64| f64::from(DaySky::on(fit, t, date, latitude).sun_elevation_degrees());
    let noon = up(0.5);
    if noon <= 0.0 {
        return None;
    }
    let degrees = degrees.min(0.75 * noon);
    // The sun only climbs from midnight to noon.
    let (mut before, mut after) = (0.0, 0.5);
    for _ in 0..40 {
        let mid = 0.5 * (before + after);
        if up(mid) < degrees {
            before = mid;
        } else {
            after = mid;
        }
    }
    Some(after)
}

fn run(args: &Args) -> Result<u8, Box<dyn Error>> {
    let plan = queue()
        .into_iter()
        .find(|p| p.id == args.run)
        .ok_or_else(|| format!("no run is called {:?}", args.run))?;
    let bricks = std::env::var("BHAYANAK_FAR_BRICKS").unwrap_or_default();
    if bricks != plan.bricks {
        return Err(format!(
            "run {} needs BHAYANAK_FAR_BRICKS={:?}, it is {bricks:?}",
            plan.id, plan.bricks
        )
        .into());
    }
    let dir = args.out.join(plan.folder);
    let width = args.width.unwrap_or(plan.width);
    let wanted =
        |s: &Step| args.settings.is_empty() || args.settings.iter().any(|n| n == s.setting.name);
    let done = |s: &Step| dir.join(s.setting.name).join("done.txt").exists();
    let todo = plan.only(|s| wanted(s) && !done(s));
    if todo.steps.is_empty() {
        eprintln!("{}: every setting is done", plan.id);
        return Ok(0);
    }
    let began = unix_now();
    if !may_start(began, &todo, args.soft_end) {
        eprintln!("{}: not started, no time left for it", plan.id);
        return Ok(0);
    }
    let end = run_end(began, &todo, args.soft_end);
    std::fs::create_dir_all(&dir)?;

    let script_path = args.shots.join(format!("{}.toml", plan.place));
    let text = std::fs::read_to_string(&script_path)
        .map_err(|e| format!("{}: {e}", script_path.display()))?;
    let script = Script::parse(&text).map_err(|e| format!("{}: {e}", script_path.display()))?;
    let mut render = script.render()?;
    render.size = (width, HEIGHT);

    let loading = Instant::now();
    let Built {
        mut world, setup, ..
    } = build_full(&GenHooks::default())?;
    world.count_soft_misses();
    world.speed_settles();
    let planet = Planet::from_shared_map(setup.map.clone());
    let tour_world = TourWorld::new(&planet, machine::bulk_threads());
    let places = PlanetPlaces::new(&tour_world, !script.tour_names().is_empty());
    let keys = script.resolve(&places)?;
    let flight = Flight::new(&keys, script.settings(&places))?;
    let ground = places.ground();
    let ground: &dyn Fn(V3) -> f64 = &ground;
    let noon = flight.pose_at(0.0, Some(ground));
    let low = flight.pose_at(flight.duration(), Some(ground));
    let clips = args.clips && todo.steps.iter().any(|s| !s.clips.is_empty());
    let approach = if args.at_hill || (plan.approach && clips) {
        let over_ground = |p: V3| places.over_ground(p);
        let camera = noon.camera();
        let way = if args.at_hill { SHORT_WAY } else { LONG_WAY };
        let approach = Approach::new(noon.position, camera.forward(), &over_ground, way)?;
        eprintln!(
            "{}: clip flies at a hill from {:.0} m to {:.0} m of it, {:.0} m over it at the start, \
             at least {:.0} m over the ground",
            plan.id,
            way.from_m,
            way.from_m - way.flown_m(way.seconds()),
            approach.above_hill_m,
            approach.lowest_m
        );
        Some(approach)
    } else {
        None
    };
    // Over the hill: both stills from where the clip starts.
    let (noon, low) = match approach {
        Some(path) if args.at_hill => {
            let over = path.pose(noon, 0.0);
            let low = Pose {
                time_of_day: low.time_of_day,
                ..over
            };
            (over, low)
        }
        _ => (noon, low),
    };
    // The clip's later cameras look the same way from farther on: what they see is within what
    // its first one sees.
    let kept = match (args.clips_only, approach) {
        (false, _) => noon,
        (true, Some(path)) => path.pose(noon, 0.0),
        (true, None) => return Err(format!("run {} has no clip to fly at a hill", plan.id).into()),
    };
    // Before the first change of bands, which builds the scene again with it.
    let mut in_picture = picture(&kept.camera(), width);
    if args.at_hill {
        in_picture.floor = HILL_FLOOR_M * VOXELS_PER_METRE;
        in_picture.judged_from = HILL_JUDGED_FROM_M * VOXELS_PER_METRE;
        let limit_m = args.limit_km.map_or(HILL_LIMIT_M, |km| km * 1000.0);
        in_picture.limit = limit_m * VOXELS_PER_METRE;
    }
    render::lod::keep_in_picture(in_picture);
    world.set_bands(todo.steps[0].setting.bands(args.coarser))?;

    let mut gpu =
        Offscreen::with_resolution(Resolution::scaled(render.size, render.scale), world.scene())?;
    gpu.set_flat_ambient(false);
    gpu.set_denoise(render::Denoise::Full);
    gpu.set_sharpening(render::SHARPENING);
    gpu.set_planet_radius(f64::from(planet.radius()));
    gpu.pin_cloud_tier_to_machine();
    gpu.pin_gi_rays_to_machine();
    gpu.pin_water_tier(crate::bench_tier());
    world.set_scene_paging(gpu.scene_paging());
    gpu.take_hardware_updates();
    let ground_up = noon.camera().horizon_up;
    let fit = SkyFit::at_spawn(latitude_degrees(setup.spawn.position));
    let date = render.date.unwrap_or(PINNED_DATE);
    // A low sun is a height, not a clock time: the sun's path differs from camera to camera. The
    // shot file's time where the sun never gets that high.
    let latitude = latitude_degrees(noon.position);
    let mut low = low;
    low.time_of_day = morning_at(&fit, date, latitude, LOW_SUN_DEGREES).unwrap_or(low.time_of_day);
    let sun = |t: f64| DaySky::on(&fit, t, date, latitude).sun_elevation_degrees();
    eprintln!(
        "{}: sun {:.0} degrees up at noon, {:.0} degrees in the low-sun still",
        plan.id,
        sun(noon.time_of_day),
        sun(low.time_of_day)
    );
    let mut session = Session {
        args,
        plan: &plan,
        dir,
        world,
        gpu,
        fit,
        date,
        render,
        noon,
        low,
        ground_up,
        approach,
    };
    eprintln!(
        "{}: world made in {:.0} s; {} settings to do",
        plan.id,
        loading.elapsed().as_secs_f64(),
        todo.steps.len()
    );

    let mut status = 0;
    for (n, step) in todo.steps.iter().enumerate() {
        if n > 0 && unix_now() + step.guess_s() > end {
            eprintln!(
                "{}: no time left for {} and finer",
                plan.id, step.setting.name
            );
            break;
        }
        // The wait is cut at the run's end, and in any case early enough to take the pictures
        // before the session's hard end.
        let cap = (end.min(args.hard_end - step.shots_s()) - unix_now()).max(30.0);
        let cap = args.fill_cap.map_or(cap, |c| cap.min(c));
        // By when the waits of an approach clip are to be over.
        let left = (end.min(args.hard_end - 60.0) - unix_now()).max(30.0);
        let clips_end = Instant::now() + Duration::from_secs_f64(left);
        let full = session.step(step, Duration::from_secs_f64(cap), clips_end)?;
        if !full {
            // What is finer than this cannot fill either.
            status = 2;
            if step.setting.far <= step.setting.near {
                continue;
            }
            break;
        }
    }
    Ok(status)
}

impl Session<'_> {
    fn update(&mut self, camera: &Camera, cap: Duration) -> Result<(bool, f64), Box<dyn Error>> {
        let streamed = stream_to(
            &mut self.world,
            &mut self.gpu,
            camera.position,
            [0.0; 3],
            camera.forward(),
            true,
            cap,
        )?;
        Ok((streamed.view_full, streamed.took.as_secs_f64()))
    }

    fn still(&mut self, pose: &Pose, camera: &Camera) -> render::Image {
        draw(
            &mut self.gpu,
            camera,
            pose,
            &self.render,
            &self.fit,
            self.date,
            0.0,
        )
    }

    /// One setting: fill the view, then every look's stills, measures and clips. Whether the view
    /// was full.
    fn step(
        &mut self,
        step: &Step,
        cap: Duration,
        clips_end: Instant,
    ) -> Result<bool, Box<dyn Error>> {
        let name = step.setting.name;
        let began = Instant::now();
        if let Some(update) = self
            .world
            .set_bands(step.setting.bands(self.args.coarser))?
        {
            self.gpu.update_scene(self.world.scene(), &update)?;
        }
        if self.args.clips_only {
            let dir = self.dir.join(name);
            std::fs::create_dir_all(&dir)?;
            let mut whole = true;
            for &look in step.clips {
                set_look(look);
                if let Some(path) = self.approach {
                    whole &= self.fly(&dir, look, path, clips_end)?;
                }
            }
            set_look(BASE);
            if whole {
                std::fs::write(dir.join("done.txt"), "clip\n")?;
            }
            return Ok(whole);
        }
        let camera = self.noon.camera();
        let (full, _) = self.update(&camera, cap)?;
        // The memory cap makes the bands coarser than the setting, and "view full" is judged
        // against those: such a picture does not show the setting.
        let full = full && self.world.stats().coarsening == 0;
        let fill_s = began.elapsed().as_secs_f64();
        eprintln!(
            "{} {name}: view {} after {fill_s:.0} s; coarse bricks it is judged by: {}, tree \
             passes pending: {}",
            self.plan.id,
            if full { "full" } else { "NOT FULL" },
            self.world.stats().view_misses,
            self.world.stats().view_plants
        );
        let dir = self.dir.join(if full {
            name.to_string()
        } else {
            format!("{name}-NOT-FULL")
        });
        std::fs::create_dir_all(&dir)?;
        for &look in step.looks {
            set_look(look);
            let (noon, low) = (self.noon, self.low);
            for (light, pose) in [("low", low), ("noon", noon)] {
                let image = self.still(&pose, &pose.camera());
                write_png(&dir.join(format!("{}-{light}.png", look.name)), &image)?;
            }
            // The noon still was drawn last: how far its pixels are, and the measures, come from
            // it.
            write_png(
                &dir.join("noon-distance.png"),
                &distance_map(&self.gpu.gbuffer()),
            )?;
            self.measure(step.setting, look, full, fill_s)?;
        }
        let mut whole = true;
        if self.args.clips {
            for &look in step.clips {
                set_look(look);
                match self.approach {
                    Some(path) => whole &= self.fly(&dir, look, path, clips_end)?,
                    None => self.clips(&dir, look)?,
                }
            }
        }
        set_look(BASE);
        if full && whole {
            std::fs::write(dir.join("done.txt"), format!("{fill_s:.0}\n"))?;
        }
        write_index(&self.args.out)?;
        Ok(full)
    }

    /// GPU times over a still camera, and how much the far pixels change from one settled frame to
    /// the next: one row of `measures.csv`.
    fn measure(
        &mut self,
        setting: Setting,
        look: Look,
        full: bool,
        fill_s: f64,
    ) -> Result<(), Box<dyn Error>> {
        let (timed, settled) = if self.args.quick { (8, 4) } else { (120, 32) };
        let camera = self.noon.camera();
        let (mut frame, mut primary) = (Vec::new(), Vec::new());
        for _ in 0..timed {
            self.gpu.draw_upscaled(&camera);
            let timings = self.gpu.timings();
            frame.extend(timings.total().last());
            primary.extend(timings.pass("primary").and_then(|p| p.times.last()));
        }
        let mut last = self.gpu.render_upscaled(&camera);
        let gbuffer = self.gpu.gbuffer();
        let far = far_mask(&gbuffer, last.width, last.height);
        let mut change = 0.0;
        for _ in 1..settled {
            let next = self.gpu.render_upscaled(&camera);
            change += mean_change(&last, &next, &far);
            last = next;
        }
        let shimmer = change / f64::from(settled - 1);

        let stats = self.world.stats();
        let mib = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
        let ram = crate::bench::process::resident().map_or(0, |r| r.peak_since_start);
        let path = self.dir.join("measures.csv");
        let new = !path.exists();
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        if new {
            let mut header = String::from(
                "run,setting,look,full,fill_s,bricks,scene_mib,ram_peak_mib,cap_steps,gpu_primary_ms,gpu_frame_ms,shimmer_far,far_pixels",
            );
            for level in 0..LEVELS {
                let _ = write!(header, ",bricks_l{level}");
            }
            writeln!(file, "{header}")?;
        }
        let mut line = format!(
            "{},{},{},{},{fill_s:.1},{},{:.1},{:.0},{},{:.3},{:.3},{shimmer:.4},{}",
            self.plan.id,
            setting.name,
            look.name,
            u8::from(full),
            stats.level_bricks.iter().sum::<usize>(),
            mib(self.world.scene().used_bytes()),
            mib(ram),
            stats.coarsening,
            median(&mut primary),
            median(&mut frame),
            far.iter().filter(|&&f| f).count(),
        );
        for bricks in stats.level_bricks {
            let _ = write!(line, ",{bricks}");
        }
        writeln!(file, "{line}")?;
        Ok(())
    }

    /// The approach clip of one look. Every frame waits for its view to be full, as long as the
    /// run's time lasts. Whether every frame was full: if not, the folder says so.
    fn fly(
        &mut self,
        dir: &Path,
        look: Look,
        path: Approach,
        until: Instant,
    ) -> Result<bool, Box<dyn Error>> {
        let name = format!("{}-approach", look.name);
        let to = dir.join(&name);
        std::fs::create_dir_all(&to)?;
        let seconds = path.way.seconds();
        // A proof run takes a few frames, spread over the whole way.
        let frames = if self.args.quick {
            6
        } else {
            (seconds * FPS) as u32
        };
        let apart = seconds / f64::from(frames - 1);
        let wait = || {
            until
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(20))
        };
        let began = Instant::now();
        let first = path.pose(self.noon, 0.0);
        let (full, _) = self.update(&first.camera(), wait())?;
        eprintln!(
            "{}: clip's first view {} after {:.0} s",
            self.plan.id,
            if full { "full" } else { "NOT FULL" },
            began.elapsed().as_secs_f64()
        );
        self.still(&first, &first.camera());
        let mut not_full = 0;
        for n in 0..frames {
            let t = f64::from(n) * apart;
            let (full, _) = self.update(&path.pose(self.noon, t).camera(), wait())?;
            not_full += u32::from(!full || self.world.stats().coarsening != 0);
            // Two drawn frames a picture, as a game at 60 has them, with the history kept.
            self.gpu.set_water_time(t);
            let between = path.pose(self.noon, (t - 0.5 / FPS).max(0.0)).camera();
            self.gpu.draw_upscaled(&between);
            let image = self.gpu.render_upscaled(&path.pose(self.noon, t).camera());
            write_png(&to.join(format!("{n:04}.png")), &image)?;
            if n % 15 == 0 {
                let map = dir.join(format!("{name}-distance"));
                std::fs::create_dir_all(&map)?;
                let path = map.join(format!("{n:04}.png"));
                write_png(&path, &distance_map(&self.gpu.gbuffer()))?;
            }
        }
        eprintln!(
            "{}: clip of {frames} frames in {:.0} s, {not_full} not full",
            self.plan.id,
            began.elapsed().as_secs_f64()
        );
        if not_full > 0 {
            let marked = dir.join(format!("{name}-NOT-FULL"));
            if marked.exists() {
                std::fs::remove_dir_all(&marked)?;
            }
            std::fs::rename(&to, marked)?;
        }
        Ok(not_full == 0)
    }

    /// The moving clips of one look: a walk sideways and a flight, or the flight alone high up.
    fn clips(&mut self, dir: &Path, look: Look) -> Result<(), Box<dyn Error>> {
        let frames = if self.args.quick { 6 } else { 90 };
        let start = self.noon.camera();
        let (right, forward, up) = (start.right(), start.forward(), self.ground_up);
        // Metres a second along right, forward and up.
        let moves: &[(&str, [f64; 3])] = if self.plan.place == "high" {
            &[("flight", [0.0, 600.0, 0.0])]
        } else {
            &[("walk", [1.5, 0.0, 0.0]), ("flight", [0.0, 20.0, 5.0])]
        };
        for &(name, speed) in moves {
            let to = dir.join(format!("{}-{name}", look.name));
            std::fs::create_dir_all(&to)?;
            let at = |t: f64| {
                let mut camera = start;
                camera.position = std::array::from_fn(|a| {
                    start.position[a]
                        + (right[a] * speed[0] + forward[a] * speed[1] + up[a] * speed[2])
                            * VOXELS_PER_METRE
                            * t
                });
                camera
            };
            let pose = self.noon;
            self.update(&start, Duration::from_secs(20))?;
            self.still(&pose, &start);
            // All waits of a clip together: a move that loads slowly must not take the session.
            let until = Instant::now() + Duration::from_secs(45);
            for n in 0..frames {
                // Two drawn frames a picture, as a game at 60 has them, with the history kept.
                let t = f64::from(n) / FPS;
                let wait = until.saturating_duration_since(Instant::now());
                self.update(
                    &at(t),
                    wait.clamp(Duration::from_millis(20), Duration::from_secs(10)),
                )?;
                self.gpu.set_water_time(t);
                self.gpu.draw_upscaled(&at(t - 0.5 / FPS));
                let image = self.gpu.render_upscaled(&at(t));
                write_png(&to.join(format!("{n:04}.png")), &image)?;
            }
        }
        // Back for the next look.
        self.update(&start, Duration::from_secs(60))?;
        Ok(())
    }
}

fn set_look(look: Look) {
    far_look::set(FarLook {
        noise_fade: look.noise_fade,
        haze: look.haze,
    });
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(f64::NAN)
}

/// The pixels of a `width` x `height` image whose ground is farther than 100 m, sky left out.
fn far_mask(gbuffer: &render::GBuffer, width: u32, height: u32) -> Vec<bool> {
    let far = (100.0 * VOXELS_PER_METRE) as f32;
    let at = |x: u32, of: u32, to: u32| (u64::from(x) * u64::from(to) / u64::from(of)) as usize;
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| {
            let i = at(y, height, gbuffer.height) * gbuffer.width as usize
                + at(x, width, gbuffer.width);
            gbuffer.depth[i] > far
        })
        .collect()
}

/// How far each traced pixel of a frame is, as a grey picture: one step for each 20 m along the
/// ray, 254 for 5080 m and over, 255 for sky.
fn distance_map(gbuffer: &render::GBuffer) -> render::Image {
    let step = (20.0 * VOXELS_PER_METRE) as f32;
    let rgba = gbuffer
        .depth
        .iter()
        .flat_map(|&d| {
            let grey = if d < 0.0 {
                255
            } else {
                (d / step).min(254.0) as u8
            };
            [grey, grey, grey, 255]
        })
        .collect();
    render::Image {
        width: gbuffer.width,
        height: gbuffer.height,
        rgba,
    }
}

/// The mean absolute change of luma (0 to 255) from `a` to `b` over the pixels of `mask`.
fn mean_change(a: &render::Image, b: &render::Image, mask: &[bool]) -> f64 {
    let luma =
        |p: &[u8]| 0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]);
    let (mut sum, mut count) = (0.0, 0u64);
    let pixels = a.rgba.as_chunks::<4>().0;
    let others = b.rgba.as_chunks::<4>().0;
    for ((p, q), _) in pixels.iter().zip(others).zip(mask).filter(|(_, far)| **far) {
        sum += (luma(p) - luma(q)).abs();
        count += 1;
    }
    sum / count.max(1) as f64
}

// ---- The contact sheet.

/// Writes `index.html` in `out` from what the runs have kept so far: for each run a table of
/// numbers, the stills with the settings side by side, and the clips (a click plays one).
pub fn write_index(out: &Path) -> Result<(), Box<dyn Error>> {
    let mut html = String::from(
        "<!doctype html><meta charset=utf-8><title>far view</title><style>\
         body{font:14px sans-serif;background:#181818;color:#ddd}img{width:320px;display:block}\
         figure{margin:4px}figcaption{font-size:12px}.row{display:flex;gap:4px;overflow-x:auto}\
         table{border-collapse:collapse}td,th{border:1px solid #555;padding:2px 6px}</style>\n\
         <p>Click a picture to open it at full size. Click a clip to play or stop it.</p>\n",
    );
    let mut folders_of_runs: Vec<&str> = queue().iter().map(|p| p.folder).collect();
    folders_of_runs.dedup();
    for run in folders_of_runs {
        let dir = out.join(run);
        if !dir.is_dir() {
            continue;
        }
        let _ = writeln!(html, "<h2>{run}</h2>");
        // The last row of a setting and look wins (a run that was resumed).
        let csv = std::fs::read_to_string(dir.join("measures.csv")).unwrap_or_default();
        let mut rows = BTreeMap::new();
        for line in csv.lines().skip(1) {
            let cells: Vec<&str> = line.split(',').take(13).collect();
            if cells.len() == 13 {
                rows.insert((cells[1].to_string(), cells[2].to_string()), cells);
            }
        }
        html.push_str(
            "<table><tr><th>setting<th>look<th>full<th>fill s<th>bricks<th>scene MiB<th>RAM MiB\
             <th>cap steps<th>primary ms<th>frame ms<th>shimmer<th>far px</tr>\n",
        );
        for cells in rows.values() {
            html.push_str("<tr>");
            for cell in &cells[1..] {
                let _ = write!(html, "<td>{cell}");
            }
            html.push_str("</tr>\n");
        }
        html.push_str("</table>\n");

        // Setting folders in the order they are compared: finest first.
        let folders: Vec<String> = [TODAY, STEP_1, TWO_1, TWO_2, TWO_3, PLAIN_2, PLAIN_3]
            .iter()
            .flat_map(|s| [s.name.to_string(), format!("{}-NOT-FULL", s.name)])
            .filter(|f| dir.join(f).is_dir())
            .collect();
        // What there is to show, by look and light (or clip), then by setting.
        let mut shown: BTreeMap<String, Vec<(String, PathBuf)>> = BTreeMap::new();
        for folder in &folders {
            for entry in std::fs::read_dir(dir.join(folder))? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().into_owned();
                if name != "done.txt" {
                    shown
                        .entry(name)
                        .or_default()
                        .push((folder.clone(), entry.path()));
                }
            }
        }
        for (name, items) in shown {
            let _ = writeln!(html, "<h3>{name}</h3><div class=row>");
            for (folder, path) in items {
                let src = format!("{run}/{folder}/{name}");
                if path.is_dir() {
                    let count = std::fs::read_dir(&path)?.count();
                    let _ = writeln!(
                        html,
                        "<figure><img class=clip data-dir=\"{src}\" data-n={count} \
                         src=\"{src}/0000.png\" loading=lazy><figcaption>{folder}</figcaption></figure>"
                    );
                } else {
                    let _ = writeln!(
                        html,
                        "<figure><a href=\"{src}\"><img src=\"{src}\" loading=lazy></a>\
                         <figcaption>{folder}</figcaption></figure>"
                    );
                }
            }
            html.push_str("</div>\n");
        }
    }
    html.push_str(
        "<script>for(const c of document.querySelectorAll('.clip')){let t=0,i=0;\
         c.onclick=()=>{if(t){clearInterval(t);t=0;return}t=setInterval(()=>{\
         i=(i+1)%+c.dataset.n;c.src=c.dataset.dir+'/'+String(i).padStart(4,'0')+'.png'},33)}}\
         </script>\n",
    );
    let part = out.join("index.html.part");
    std::fs::write(&part, html)?;
    std::fs::rename(part, out.join("index.html"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// When each run of the queue gets to, if every fill takes `factor` times its guess: the end
    /// of the session, and how many settings each run did in full.
    fn simulate(
        runs: Vec<Plan>,
        factor: f64,
        planned: f64,
        hard: f64,
    ) -> (f64, BTreeMap<&'static str, usize>) {
        let (mut now, mut done) = (0.0, BTreeMap::new());
        for plan in runs {
            if !may_start(now, &plan, planned) {
                continue;
            }
            let end = run_end(now, &plan, planned);
            now += START_S * factor;
            for (n, step) in plan.steps.iter().enumerate() {
                if n > 0 && now + step.guess_s() > end {
                    break;
                }
                let cap = (end.min(hard - step.shots_s()) - now).max(30.0);
                let full = step.fill_s * factor <= cap;
                now += (step.fill_s * factor).min(cap) + step.shots_s();
                if full {
                    *done.entry(plan.id).or_insert(0) += 1;
                } else {
                    break;
                }
            }
        }
        (now, done)
    }

    /// The planned and hard end of the first two sessions.
    const OLD_PLANNED_S: f64 = 90.0 * 60.0;
    const OLD_HARD_S: f64 = 110.0 * 60.0;

    #[test]
    fn the_old_queue_under_its_guesses_has_every_look_within_its_90_minutes() {
        let (end, done) = simulate(old_runs(), 1.0, OLD_PLANNED_S, OLD_HARD_S);
        assert!(end <= OLD_PLANNED_S, "{end}");
        for plan in &old_runs()[..5] {
            assert_eq!(done.get(plan.id), Some(&plan.steps.len()), "{}", plan.id);
        }
        // The two places for the far Voxel size within an hour.
        let first_two: f64 = old_runs()[..2].iter().map(Plan::guess_s).sum();
        assert!(first_two <= 58.0 * 60.0, "{first_two}");
    }

    #[test]
    fn slow_fills_never_take_a_session_past_its_hard_end_and_keep_the_two_part_pictures() {
        assert!(simulate(old_runs(), 10.0, OLD_PLANNED_S, OLD_HARD_S).0 <= OLD_HARD_S);
        assert!(simulate(queue(), 10.0, PLANNED_S, HARD_S).0 <= HARD_S);
        for factor in [1.5, 2.0, 3.0] {
            let (end, done) = simulate(old_runs(), factor, OLD_PLANNED_S, OLD_HARD_S);
            assert!(end <= OLD_HARD_S, "{factor}: {end}");
            assert!(done.get("forest") >= Some(&2), "{factor}: {done:?}");
        }
    }

    #[test]
    fn no_step_1_run_is_cut_when_every_one_takes_three_times_its_guess() {
        let (mut now, runs) = (0.0, step_1_runs());
        for plan in &runs {
            assert!(may_start(now, plan, PLANNED_S), "{}", plan.id);
            let end = run_end(now, plan, PLANNED_S);
            now += 3.0 * plan.guess_s();
            assert!(now <= end, "{}: {now} over {end}", plan.id);
        }
        assert!(now <= HARD_S, "{now}");
        let (_, done) = simulate(queue(), 3.0, PLANNED_S, HARD_S);
        assert!(runs.iter().all(|p| done.get(p.id) == Some(&1)), "{done:?}");
    }

    #[test]
    fn each_step_1_view_compares_today_with_step_1_on_the_whole_frame() {
        let runs = step_1_runs();
        assert_eq!(runs.len(), 10);
        for pair in runs.chunks(2) {
            let (today, far) = (&pair[0], &pair[1]);
            assert_eq!(
                (today.place, today.folder, today.width, today.approach),
                (far.place, far.folder, far.width, far.approach)
            );
            assert_eq!(today.width, 2560);
            assert_eq!((today.bricks, far.bricks), ("", "cover,trunk-leaf"));
            assert_eq!(today.steps[0].setting, TODAY);
            assert_eq!(far.steps[0].setting, STEP_1);
            assert_eq!(today.steps[0].clips, far.steps[0].clips);
            assert_eq!(
                !today.steps[0].clips.is_empty(),
                matches!(today.place, "forest" | "mountains")
            );
        }
        assert!(old_runs().iter().all(|p| p.width == WIDTH && !p.approach));
    }

    #[test]
    fn the_old_settings_are_far_past_100_m_at_once_and_step_1_is_the_games() {
        let at_once = Bands::standard(f64::from(0.8f32))
            .coarser_past_at_once(100.0 * VOXELS_PER_METRE, 2.0 / f64::from(0.8f32));
        assert_eq!(TWO_2.bands(1.0), at_once);
        assert_eq!(TODAY.bands(1.0), Bands::standard(f64::from(0.8f32)));
        assert_eq!(STEP_1.bands(1.0), crate::client_bands(0.8));
        assert_ne!(STEP_1.bands(1.0), at_once);
    }

    #[test]
    fn the_approach_flies_at_the_ground_in_the_middle_of_the_picture() {
        // A smooth ball, and a camera 100 m over it looking a little down.
        let v = VOXELS_PER_METRE;
        let radius = 320_000.0 * v;
        let over = move |p: V3| (p.iter().map(|c| c * c).sum::<f64>().sqrt() - radius) / v;
        let position = [0.0, radius + 100.0 * v, 0.0];
        let (sin, cos) = 0.05f64.sin_cos();
        let path = Approach::new(position, [0.0, -sin, -cos], &over, LONG_WAY).unwrap();
        let still = Pose {
            position,
            forward: [0.0, 0.0, -1.0],
            time_of_day: 0.5,
            cover: None,
        };
        let away = |a: V3, b: V3| {
            a.iter()
                .zip(&b)
                .map(|(a, b)| (a - b) * (a - b))
                .sum::<f64>()
        };
        let (start, end) = (path.pose(still, 0.0), path.pose(still, LONG_WAY.seconds()));
        assert!((away(end.position, start.position).sqrt() / v - 700.5).abs() < 0.1);
        // The hill is where the flight's line meets the ground.
        let hill: V3 = std::array::from_fn(|a| path.start[a] + path.forward[a] * HILL_FROM_M * v);
        assert!(over(hill).abs() < 0.5, "{}", over(hill));
        assert!(path.lowest_m >= CLEARANCE_M && over(end.position) >= CLEARANCE_M);
        assert_eq!(start.forward, end.forward);
        assert!(Approach::new(position, [0.0, 1.0, 0.0], &over, LONG_WAY).is_err());
        let short = Approach::new(position, [0.0, -sin, -cos], &over, SHORT_WAY).unwrap();
        let moved = away(short.pose(still, 10.0).position, short.start).sqrt() / v;
        assert!((moved - 150.0).abs() < 0.1, "{moved}");
        assert!(short.above_hill_m >= 220.0, "{}", short.above_hill_m);
    }

    #[test]
    fn a_resumed_run_counts_the_ground_of_the_settings_it_leaves_out() {
        let forest = old_runs().remove(0);
        let today = forest.only(|s| s.setting == TODAY);
        assert_eq!(today.steps[0].fill_s, 150.0 + 120.0 + 630.0 + 500.0);
        let plain = forest.only(|s| s.setting == PLAIN_2);
        assert_eq!(plain.steps[0].fill_s, 150.0);
        assert_eq!(forest.only(|_| true).guess_s(), forest.guess_s());
    }

    #[test]
    fn the_low_sun_is_a_morning_sun_in_summer_and_in_winter() {
        // A southern Spawn, so a northern camera has winter.
        let fit = SkyFit::at_spawn(-40.0);
        for latitude in [45.0, 0.0, -30.0, -60.0] {
            let up = |t: f64| {
                f64::from(DaySky::on(&fit, t, PINNED_DATE, latitude).sun_elevation_degrees())
            };
            let t = morning_at(&fit, PINNED_DATE, latitude, LOW_SUN_DEGREES).unwrap();
            let want = LOW_SUN_DEGREES.min(0.75 * up(0.5));
            assert!(t < 0.5, "{t}");
            assert!(
                (up(t) - want).abs() < 0.2,
                "{latitude}: {} not {want}",
                up(t)
            );
        }
        // The polar night.
        assert_eq!(morning_at(&fit, PINNED_DATE, 85.0, LOW_SUN_DEGREES), None);
    }

    #[test]
    fn the_strip_has_the_pixel_size_of_the_whole_frame() {
        let pixel = |width: u32| 2.0 * tans(width, 0.0).0 / f64::from(width);
        for width in [640, 960, 1280] {
            assert!((pixel(width) - pixel(2560)).abs() < 1e-12, "{width}");
            assert_eq!(tans(width, 0.0).1, tans(2560, 0.0).1);
        }
    }

    #[test]
    fn a_step_never_counts_as_coarser_than_the_one_after_it_but_for_the_plain_ones() {
        for plan in queue() {
            let d0_far: Vec<f32> = plan
                .steps
                .iter()
                .filter(|s| !s.setting.name.starts_with("plain"))
                .map(|s| s.setting.far)
                .collect();
            assert!(d0_far.windows(2).all(|w| w[0] > w[1]), "{}", plan.id);
        }
    }
}
