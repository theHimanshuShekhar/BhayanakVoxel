//! Throwaway (#785; #786, #790 to #793): the far-view picture session. `client far-view run` draws
//! one **run**: one place (and one brick variant), one process, one load. It goes through the
//! settings from **coarse to fine** by changing the bands of the loaded world, which loads the same
//! ground in all as loading the finest first, and has the two-part pictures after minutes.
//!
//! Only what the picture shows is loaded in full ([`render::lod::keep_in_picture`]), and the picture
//! is a narrower strip of the 2560 x 1440 frame: the same 1440 rows, field of view and pixel size,
//! fewer columns. Every setting that is compared uses the same strip.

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

/// Planned end of a session, and its hard end, in seconds from its start.
pub const PLANNED_S: f64 = 90.0 * 60.0;
pub const HARD_S: f64 = 110.0 * 60.0;

/// The columns of the strip by default, of the 2560 that the whole frame has.
pub const WIDTH: u32 = 960;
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
const RUN_SLACK: f64 = 1.5;

/// One band setting: the bias up to 100 m, and past it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Setting {
    pub name: &'static str,
    near: f32,
    far: f32,
}

const fn setting(name: &'static str, near: f32, far: f32) -> Setting {
    Setting { name, near, far }
}

const TWO_3: Setting = setting("two-3", 0.8, 3.0);
const TWO_2: Setting = setting("two-2", 0.8, 2.0);
const TWO_1: Setting = setting("two-1", 0.8, 1.0);
const TODAY: Setting = setting("today", 0.8, 0.8);
const PLAIN_3: Setting = setting("plain-3", 3.0, 3.0);
const PLAIN_2: Setting = setting("plain-2", 2.0, 2.0);

impl Setting {
    /// `coarser` multiplies both biases: 1 but for a proof run on a machine with little memory.
    fn bands(self, coarser: f32) -> Bands {
        Bands::standard(f64::from(self.near * coarser)).coarser_past(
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
}

impl Step {
    pub fn guess_s(&self) -> f64 {
        self.fill_s + self.shots_s()
    }

    fn shots_s(&self) -> f64 {
        LOOK_S * self.looks.len() as f64 + CLIP_S * self.clips.len() as f64
    }
}

/// One process: a place, a brick variant and its settings, coarse to fine.
#[derive(Clone, Debug)]
pub struct Plan {
    pub id: &'static str,
    pub place: &'static str,
    /// What `BHAYANAK_FAR_BRICKS` must be ("" is today's bricks).
    pub bricks: &'static str,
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

/// The session's runs, in order of value: first the two places that show the far Voxel size
/// against today's (the grove shows the 100 m line), which fit in one hour; then the other places,
/// without today's full detail; then the brick variants. What does not fit is left out from the end.
pub fn queue() -> Vec<Plan> {
    const HAZES: &[Look] = &[BASE, FADE, HAZE_1, HAZE_2, HAZE_3];
    // The grove is there for the far Voxel size: few looks, so that it ends within the hour.
    let mut grove = place_steps(&[BASE, FADE], true, 1.0);
    grove[1].clips = &[BASE];
    let plan = |id, place, bricks, steps| Plan {
        id,
        place,
        bricks,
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
        // The line between single trees (level 6) and the canopy (level 7), #793: the same
        // path twice, and a clip of the shot file's own flight. Picked with `-Runs`.
        plan(
            "line-trees",
            "line",
            "",
            vec![step(TWO_2, &[BASE], &[BASE], 560.0)],
        ),
        plan(
            "line-canopy",
            "line",
            "canopy",
            vec![step(TWO_2, &[BASE], &[BASE], 200.0)],
        ),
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
    [--width N] [--settings a,b] [--coarser N] [--no-clips] [--quick]\n       \
    client far-view index --out DIR";

#[derive(Debug)]
struct Args {
    run: String,
    shots: PathBuf,
    out: PathBuf,
    soft_end: f64,
    hard_end: f64,
    width: u32,
    /// Only these settings, if not empty (for a proof run on a small machine).
    settings: Vec<String>,
    clips: bool,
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
        width: WIDTH,
        settings: Vec::new(),
        clips: true,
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
            "--width" => parsed.width = value()?.parse().map_err(|e| format!("{e}"))?,
            "--settings" => parsed.settings = value()?.split(',').map(str::to_string).collect(),
            "--no-clips" => parsed.clips = false,
            "--coarser" => parsed.coarser = value()?.parse().map_err(|e| format!("{e}"))?,
            "--quick" => parsed.quick = true,
            other => return Err(format!("unknown option {other}")),
        }
    }
    if !(64..=2560).contains(&parsed.width) {
        return Err(format!("--width is {}, not 64 to 2560", parsed.width));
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
    println!("run             bricks   guess  ends at  settings (guessed fill s)");
    for plan in queue() {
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
            if at > PLANNED_S {
                "  [does not fit the planned time]"
            } else {
                ""
            }
        );
    }
    println!(
        "planned end {:.0} min, hard end {:.0} min; all times are guesses",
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
    }
}

/// The tangents of the half angles of the strip, `margin` degrees past its edges. The strip keeps
/// the frame's vertical field of view and pixel size, so its half width in tangents is the frame's
/// times `width / 2560`, which is `tan(vfov / 2) * width / 1440`.
fn tans(width: u32, margin: f64) -> (f64, f64) {
    let v = (VFOV / 2.0).tan();
    let h = v * f64::from(width) / f64::from(HEIGHT);
    let widen = |t: f64| (t.atan() + margin.to_radians()).tan();
    (widen(h), widen(v))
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
    /// The shot file's flight at twice [`PATH_FPS`], for the runs that film it; else empty.
    path: Vec<Pose>,
}

/// The pictures a second of a path clip.
const PATH_FPS: f64 = 30.0;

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
    let dir = args.out.join(plan.id);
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
    render.size = (args.width, HEIGHT);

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
    // Before the first change of bands, which builds the scene again with it.
    render::lod::keep_in_picture(picture(&noon.camera(), args.width));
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
    let path = if plan.place == "line" {
        let halves = (flight.duration() * PATH_FPS * 2.0).round() as u32;
        (0..halves)
            .map(|n| flight.pose_at(f64::from(n) / (2.0 * PATH_FPS), Some(ground)))
            .collect()
    } else {
        Vec::new()
    };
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
        path,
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
        let full = session.step(step, Duration::from_secs_f64(cap))?;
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
    fn step(&mut self, step: &Step, cap: Duration) -> Result<bool, Box<dyn Error>> {
        let name = step.setting.name;
        let began = Instant::now();
        if let Some(update) = self
            .world
            .set_bands(step.setting.bands(self.args.coarser))?
        {
            self.gpu.update_scene(self.world.scene(), &update)?;
        }
        let camera = self.noon.camera();
        let (full, _) = self.update(&camera, cap)?;
        // The memory cap makes the bands coarser than the setting, and "view full" is judged
        // against those: such a picture does not show the setting.
        let full = full && self.world.stats().coarsening == 0;
        let fill_s = began.elapsed().as_secs_f64();
        eprintln!(
            "{} {name}: view {} after {fill_s:.0} s",
            self.plan.id,
            if full { "full" } else { "NOT FULL" }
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
            // The noon still was drawn last: the measures carry on from it.
            self.measure(step.setting, look, full, fill_s)?;
        }
        if self.args.clips {
            for &look in step.clips {
                set_look(look);
                self.clips(&dir, look)?;
            }
        }
        set_look(BASE);
        if full {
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

    /// The moving clips of one look: a walk sideways and a flight, or the flight alone high up.
    fn clips(&mut self, dir: &Path, look: Look) -> Result<(), Box<dyn Error>> {
        if !self.path.is_empty() {
            return self.path_clip(dir, look);
        }
        const FPS: f64 = 30.0;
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

impl Session<'_> {
    /// The flight of the shot file, each picture filled before it is drawn, so that what changes
    /// from picture to picture is the camera and the line between levels, not late loading. With
    /// `--quick`, five pictures from the start to the end.
    fn path_clip(&mut self, dir: &Path, look: Look) -> Result<(), Box<dyn Error>> {
        let to = dir.join(format!("{}-flight", look.name));
        std::fs::create_dir_all(&to)?;
        let path = self.path.clone();
        let pictures = path.len() / 2;
        let wanted: Vec<usize> = if self.args.quick {
            (0..5).map(|n| n * (pictures - 1) / 4).collect()
        } else {
            (0..pictures).collect()
        };
        let start = path[0];
        self.update(&start.camera(), Duration::from_secs(60))?;
        self.still(&start, &start.camera());
        // All waits together: a path that loads slowly must not take the session.
        let until = Instant::now() + Duration::from_secs(900);
        let mut late = 0;
        for n in wanted {
            let camera = path[2 * n].camera();
            let wait = until.saturating_duration_since(Instant::now());
            let (full, _) = self.update(
                &camera,
                wait.clamp(Duration::from_millis(20), Duration::from_secs(120)),
            )?;
            late += u32::from(!full);
            self.gpu.set_water_time(n as f64 / PATH_FPS);
            // Two drawn frames a picture, as a game at 60 has them, with the history kept. A
            // quick run jumps, so it settles the history first.
            if self.args.quick {
                for _ in 0..8 {
                    self.gpu.draw_upscaled(&camera);
                }
            } else {
                self.gpu
                    .draw_upscaled(&path[(2 * n).saturating_sub(1)].camera());
            }
            let image = self.gpu.render_upscaled(&camera);
            write_png(&to.join(format!("{n:04}.png")), &image)?;
        }
        eprintln!(
            "{}: flight drawn, {late} pictures before the view was full",
            self.plan.id
        );
        self.update(&start.camera(), Duration::from_secs(60))?;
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
    for plan in queue() {
        let dir = out.join(plan.id);
        if !dir.is_dir() {
            continue;
        }
        let _ = writeln!(html, "<h2>{}</h2>", plan.id);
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
        let folders: Vec<String> = [TODAY, TWO_1, TWO_2, TWO_3, PLAIN_2, PLAIN_3]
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
                let src = format!("{}/{folder}/{name}", plan.id);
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
    fn simulate(factor: f64) -> (f64, BTreeMap<&'static str, usize>) {
        let (mut now, mut done) = (0.0, BTreeMap::new());
        for plan in queue() {
            if !may_start(now, &plan, PLANNED_S) {
                continue;
            }
            let end = run_end(now, &plan, PLANNED_S);
            now += START_S * factor;
            for (n, step) in plan.steps.iter().enumerate() {
                if n > 0 && now + step.guess_s() > end {
                    break;
                }
                let cap = (end.min(HARD_S - step.shots_s()) - now).max(30.0);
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

    #[test]
    fn the_queue_under_its_guesses_has_every_look_within_the_planned_90_minutes() {
        let (end, done) = simulate(1.0);
        assert!(end <= PLANNED_S, "{end}");
        for plan in &queue()[..5] {
            assert_eq!(done.get(plan.id), Some(&plan.steps.len()), "{}", plan.id);
        }
        // The two places for the far Voxel size within an hour.
        let first_two: f64 = queue()[..2].iter().map(Plan::guess_s).sum();
        assert!(first_two <= 58.0 * 60.0, "{first_two}");
    }

    #[test]
    fn slow_fills_never_take_a_session_past_110_minutes_and_keep_the_two_part_pictures() {
        assert!(simulate(10.0).0 <= HARD_S);
        for factor in [1.5, 2.0, 3.0] {
            let (end, done) = simulate(factor);
            assert!(end <= HARD_S, "{factor}: {end}");
            assert!(done.get("forest") >= Some(&2), "{factor}: {done:?}");
        }
    }

    #[test]
    fn a_resumed_run_counts_the_ground_of_the_settings_it_leaves_out() {
        let forest = queue().remove(0);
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
