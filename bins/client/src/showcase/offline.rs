//! The offline mode of `client flythrough`: numbered PNG frames at a fixed rate and size, each frame
//! settled, with no regard for real time.
//!
//! The world is the real one, with the real loader workers and scene thread
//! ([`crate::bench::realtime::build_full`]), and the camera is told where it is every frame as the
//! game does (with its velocity, which is what the loader looks ahead along). What differs from the
//! window is the clock: before a frame is drawn, the run **waits for the streaming to catch up** to
//! the camera (the real-time bench's rule: the scene has reached the camera, no brick waits for the
//! ones under it, and a count of the soft misses made now, for this camera, is 0), up to
//! [`Run::stall_cap`], and says so in the log if it did not. Then the frame is drawn from a fresh
//! history over [`Render::settle`] frames of a still camera, as the look-dev tour settles its Primary
//! image.
//!
//! **What a frame depends on.** The camera, the sky and the Weather of a frame are a pure function of
//! its time on the path. What is drawn is the scene the streaming had made when the frame was settled:
//! the bands' depth for the camera's speed is the speed's own at each frame, with no memory of the
//! frames before ([`World::speed_settles`]) and the exposure of a frame is its own
//! ([`Offscreen::render_upscaled_first`]), so `--from`, `--stride` and `--warm` change a frame by no more
//! than the radiance cache's own history, which the renderer does not clear (a few values of 255).
//! What the run cannot promise is the last of it: the order in which bricks arrive, and so which of two
//! bricks of an equal claim to the budget is kept, is the machine's, so two runs on a machine are as
//! equal as the scene they settled to, which is what the frame-for-frame test of the short flight checks.
//!
//! **Holes.** At every frame (`--hole-every 1`, the default) the scene thread looks at every split
//! brick for a hole (a pass over the scene: 0.3 s at full size, so 5 400 frames add about 27 minutes),
//! and the holes it found since the frame before are the frame's. `--hole-every N` looks at every Nth
//! frame and at the last: the log says that holes were sampled. A hole, a camera in the ground, or a
//! frame drawn before the streaming settled makes the run's exit status 2 and is listed in
//! `flythrough.txt`.

use std::error::Error;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use planet_gen::planet::Planet;
use render::daylight::{PINNED_DATE, SkyFit, latitude_degrees};
use render::{Camera, DaySky, Offscreen, Resolution, Weather, WeatherOverride};

use super::flight::{Flight, V3};
use super::places::PlanetPlaces;
use super::script::{Render, Script};
use crate::bench::lookdev::tour::World as TourWorld;
use crate::bench::realtime::{Built, GenHooks, build_full, build_test};
use crate::bench::write_png;
use crate::world::World;
use render::lod::LEVELS;

/// What an offline run does.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub script: PathBuf,
    pub out: PathBuf,
    /// Seconds into the flight to start and stop at (all of it if not given).
    pub from: Option<f64>,
    pub to: Option<f64>,
    /// Every this many frames is drawn (1: all); for a quick look at a path.
    pub stride: u32,
    /// A pass along the path first that wakes the streaming and says where it is slow.
    pub warm: bool,
    /// The longest the run waits for the streaming to catch up to a frame's camera (and to the
    /// start of the flight).
    pub stall_cap: Duration,
    /// The longest the warm pass waits at a point.
    pub warm_cap: Duration,
    /// Frames in a row that are drawn before the streaming caught up, after which the run (or the
    /// warm pass) stops: a streaming that is stuck would otherwise spend the cap on every frame.
    pub max_unsettled: u32,
    /// Frames between looks for holes: 1 is every frame (the default), more is a sample.
    pub hole_every: u32,
    /// A smoke test: the test Planet, a tiny frame, three frames.
    pub short: bool,
    pub size: Option<(u32, u32)>,
    pub fps: Option<u32>,
    /// Throwaway (#786): a frame is settled when what is **in view** is full, whatever is still
    /// loading behind the camera.
    pub view_only: bool,
    /// Throwaway (#786): the most time the whole run waits for the streaming. Once it is used, the
    /// frames are drawn as they are (and marked as not full).
    pub wait_budget: Option<Duration>,
}

/// The default of [`Run::warm_cap`], in seconds: a point of the warm pass that takes longer is a slow
/// point of the path and is said so; the run goes on.
pub const WARM_CAP_S: f64 = 30.0;

/// The default of [`Run::max_unsettled`].
pub const MAX_UNSETTLED: u32 = 8;

/// The frames to draw: every `stride`th of the `total` frames from `from` seconds to `to` seconds at
/// `fps`. A short run draws three, evenly over the span.
pub fn select(
    total: u32,
    fps: u32,
    from: Option<f64>,
    to: Option<f64>,
    stride: u32,
    short: bool,
) -> Vec<u32> {
    let last = total.saturating_sub(1);
    let first = from.map_or(0, |s| {
        ((s * f64::from(fps)).ceil().max(0.0) as u32).min(last)
    });
    let end = to.map_or(last, |s| {
        ((s * f64::from(fps)).floor().max(0.0) as u32).min(last)
    });
    if end < first {
        return Vec::new();
    }
    if short {
        let span = end - first;
        return (0..3)
            .map(|n| first + span * n / 2)
            .collect::<Vec<_>>()
            .into_iter()
            .fold(Vec::new(), |mut all, f| {
                if all.last() != Some(&f) {
                    all.push(f);
                }
                all
            });
    }
    (first..=end).step_by(stride.max(1) as usize).collect()
}

/// The file of frame `n`: its index in the whole flight, so that a part of it lines up with the rest.
pub fn frame_name(n: u32) -> String {
    format!("frame_{n:06}.png")
}

/// What the streaming did for a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Streamed {
    pub(super) took: Duration,
    settled: bool,
    lag_voxels: f64,
    pending: usize,
    waiting: usize,
    soft_misses: usize,
    /// Nothing in view is coarser than the bands ask, and no Plant pass in view is pending (#786).
    pub(super) view_full: bool,
    /// The same all round: nothing waits, nothing is queued, nothing is coarser than asked (#786).
    all_full: bool,
}

/// A stepped world's frame, on its clock: what each look at the camera moves it on by.
const STEP: Duration = Duration::from_micros(16_667);

/// Tells the world where the camera is and gives what it made to the GPU.
fn follow(
    world: &mut World,
    gpu: &mut Offscreen,
    position: V3,
    velocity: V3,
    view: V3,
) -> Result<(), Box<dyn Error>> {
    // The loader makes what is in view first, as in the window (#786).
    world.look(view);
    if let Some(update) = world.recentre_moving(position, velocity)? {
        gpu.update_scene(world.scene(), &update)?;
    }
    Ok(())
}

/// Follows the camera until the streaming has caught up to it, or `cap` has passed. The rule is the
/// real-time bench's (`realtime.rs`, the catch-up after a flight): the scene is at the camera, no brick
/// waits for the ones under it, and the soft misses, **counted now** for this camera and not as of
/// the scene thread's last publish, are none.
pub(super) fn stream_to(
    world: &mut World,
    gpu: &mut Offscreen,
    position: V3,
    velocity: V3,
    view: V3,
    view_only: bool,
    cap: Duration,
) -> Result<Streamed, Box<dyn Error>> {
    let began = Instant::now();
    let mut said = began;
    loop {
        follow(world, gpu, position, velocity, view)?;
        let waiting = |world: &World| world.waiting() + world.rebanding();
        let view_full = |world: &World| {
            let stats = world.stats();
            world.caught_up(position)
                && world.rebanding() == 0
                && stats.view_misses == 0
                && stats.view_plants == 0
                && world.loader().unwrap_or_default().guard_pending == 0
        };
        let mut settled = false;
        if (view_only && view_full(world)) || (world.caught_up(position) && waiting(world) == 0) {
            // The counts the world has are of the last publish, which may be of a camera before
            // this one: look again, for this one, before they are trusted.
            if let Some(update) = world.look_now(false)? {
                gpu.update_scene(world.scene(), &update)?;
            }
            settled = if view_only {
                view_full(world)
            } else {
                world.caught_up(position) && waiting(world) == 0 && world.stats().soft_misses == 0
            };
        }
        let pending = world.loader().unwrap_or_default().pending;
        let streamed = Streamed {
            took: began.elapsed(),
            settled,
            lag_voxels: world.lag(position),
            pending,
            waiting: waiting(world),
            soft_misses: world.stats().soft_misses,
            view_full: view_full(world),
            all_full: world.caught_up(position)
                && waiting(world) == 0
                && world.stats().soft_misses == 0
                && pending == 0,
        };
        if said.elapsed() >= Duration::from_secs(30) {
            said = Instant::now();
            let stats = world.stats();
            eprintln!(
                "  {:.0} s: in view {} bricks coarse and {} tree passes pending; all round {} coarse, {} queued; memory cap steps {}",
                streamed.took.as_secs_f64(),
                stats.view_misses,
                stats.view_plants,
                stats.soft_misses,
                streamed.pending,
                stats.coarsening
            );
        }
        if settled || began.elapsed() >= cap {
            return Ok(streamed);
        }
        if world.is_stepped() {
            // No sleeping: the world's clock is the test's, and a look at the camera is a step.
            world.advance(STEP);
        } else {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// Throwaway (#786): one line of `stats.csv`, written and flushed as soon as it is known, so that
/// a run that is stopped keeps what it has.
fn record(
    csv: &mut std::fs::File,
    label: &str,
    t: f64,
    run_s: f64,
    streamed: &Streamed,
    world: &World,
) -> std::io::Result<()> {
    let stats = world.stats();
    let ram = crate::bench::process::resident().map_or(0, |r| r.peak_since_start);
    let mib = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
    let mut line = format!(
        "{label},{t:.2},{run_s:.1},{:.1},{},{},{},{},{},{},{},{},{},{:.1},{:.0}",
        streamed.took.as_secs_f64(),
        u8::from(streamed.view_full),
        u8::from(streamed.all_full),
        stats.view_misses,
        stats.view_plants,
        streamed.soft_misses,
        streamed.waiting,
        streamed.pending,
        stats.coarsening,
        stats.level_bricks.iter().sum::<usize>(),
        mib(world.scene().used_bytes()),
        mib(ram),
    );
    for bricks in stats.level_bricks {
        let _ = write!(line, ",{bricks}");
    }
    writeln!(csv, "{line}")?;
    csv.flush()
}

/// The header of `stats.csv` (see [`record`]).
fn record_header() -> String {
    let mut header = String::from(
        "frame,t_s,run_s,wait_s,view_full,all_full,view_coarse,view_tree_passes,all_coarse,waiting,queued,cap_steps,bricks,scene_mib,ram_peak_mib",
    );
    for level in 0..LEVELS {
        let _ = write!(header, ",bricks_l{level}");
    }
    header
}

/// The velocity of the path at `t`, in Voxels a second (what the loader looks ahead along).
fn velocity(flight: &Flight, t: f64, ground: &dyn Fn(V3) -> f64) -> V3 {
    let step = 1.0 / 30.0;
    let (a, b) = (
        flight.pose_at(t, Some(ground)).position,
        flight.pose_at(t + step, Some(ground)).position,
    );
    std::array::from_fn(|i| (b[i] - a[i]) / step)
}

fn weather(render: &Render, cover: Option<f32>, t: f64) -> Weather {
    match cover {
        None => Weather::Clear,
        Some(cover) => Weather::Override(
            WeatherOverride::new(render.regime)
                .with_cover(cover)
                .at_time(t),
        ),
    }
}

/// What the run found, for `flythrough.txt` and the exit status.
#[derive(Debug, Default)]
struct Log {
    lines: Vec<String>,
    unsettled: Vec<u32>,
    holes: Vec<(u32, u64)>,
    /// Frames whose camera was in the ground, with how many metres.
    underground: Vec<(u32, f64)>,
}

impl Log {
    fn say(&mut self, line: String) {
        eprintln!("{line}");
        self.lines.push(line);
    }
}

/// Where in a frame a test may reach into the world (see [`fly`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    /// Before the run waits for the streaming to catch up to the frame's camera.
    BeforeStreaming,
    /// After it has, before the look for holes.
    BeforeLook,
}

/// Runs the flight, writes the frames and `flythrough.txt`, and returns the exit status: 0, or 2 if a
/// frame was drawn before the streaming had caught up to it, with a hole in it, or with the camera in
/// the ground.
pub fn run(run: &Run) -> Result<u8, Box<dyn Error>> {
    let hooks = GenHooks::default();
    let built = if run.short {
        build_test(&hooks)?
    } else {
        build_full(&hooks)?
    };
    fly(run, built, &mut |_, _, _| {})
}

/// [`run`] on a world that is made: `reach` is called at the stages of each frame drawn, with the
/// frame's number and the world, which is for a test to take a brick from, or hold the loading.
fn fly(
    run: &Run,
    built: Built,
    reach: &mut dyn FnMut(Stage, u32, &mut World),
) -> Result<u8, Box<dyn Error>> {
    let began = Instant::now();
    let text = std::fs::read_to_string(&run.script)
        .map_err(|e| format!("{}: {e}", run.script.display()))?;
    let script = Script::parse(&text).map_err(|e| format!("{}: {e}", run.script.display()))?;
    let mut render = script.render()?;
    if run.short {
        render.size = (64, 36);
        render.settle = 2;
    }
    render.size = run.size.unwrap_or(render.size);
    render.fps = run.fps.unwrap_or(render.fps);
    std::fs::create_dir_all(&run.out)?;

    let Built {
        mut world, setup, ..
    } = built;
    // The counts that the stopping rule and the log read are off until the world is told to make
    // them: the soft misses and the holes (as the real-time bench turns them on), and a frame's
    // depth for the speed it is at, whatever the frames before it were.
    world.count_soft_misses();
    world.count_holes();
    world.speed_settles();
    let planet = Planet::from_shared_map(setup.map.clone());
    let tour_world = TourWorld::new(&planet, machine::bulk_threads());
    let places = PlanetPlaces::new(&tour_world, !script.tour_names().is_empty());
    let keys = script.resolve(&places)?;
    let flight = Flight::new(&keys, script.settings(&places))?;
    let ground = places.ground();
    let ground: &dyn Fn(V3) -> f64 = &ground;

    let (w, h) = render.size;
    let mut gpu =
        Offscreen::with_resolution(Resolution::scaled((w, h), render.scale), world.scene())?;
    gpu.set_flat_ambient(false);
    gpu.set_denoise(render::Denoise::Full);
    gpu.set_sharpening(render::SHARPENING);
    gpu.set_planet_radius(f64::from(planet.radius()));
    // A kept frame is of the machine's ceiling, not of what the controller made of this run's timings (#337).
    gpu.pin_cloud_tier_to_machine();
    gpu.pin_gi_rays_to_machine();
    gpu.pin_water_tier(crate::bench_tier());
    world.set_scene_paging(gpu.scene_paging());
    gpu.take_hardware_updates();
    let fit = SkyFit::at_spawn(latitude_degrees(setup.spawn.position));
    let date = render.date.unwrap_or(PINNED_DATE);

    let frames = select(
        flight.frames(render.fps),
        render.fps,
        run.from,
        run.to,
        run.stride,
        run.short,
    );
    let mut log = Log::default();
    let info = gpu.gpu_info();
    log.say(format!("GPU: {} ({})", info.name, info.device_type));
    log.say(format!(
        "flythrough {}: {} keys, {:.1} s, {} frames of {} at {w}x{h} (traced at {:.0}%), {} fps, {} settle frames",
        run.script.display(),
        keys.len(),
        flight.duration(),
        frames.len(),
        flight.frames(render.fps),
        render.scale * 100.0,
        render.fps,
        render.settle
    ));
    log.say(if run.hole_every <= 1 {
        "holes: looked for at every frame".to_string()
    } else {
        format!(
            "holes: SAMPLED, looked for at every {}th frame and the last (--hole-every); a frame between can have one the log does not say",
            run.hole_every
        )
    });
    if frames.is_empty() {
        return Err("no frame is in the span asked for".into());
    }

    // The world was made at the Spawn; the first wait is for the Guard and everything under the
    // camera at the start, which can take minutes on a cold run.
    let start = flight.pose_at(0.0, Some(ground)).camera();
    let mut csv = std::fs::File::create(run.out.join("stats.csv"))?;
    writeln!(csv, "{}", record_header())?;
    // What is left of `--wait-budget`, as a cap on the next wait.
    let mut waited = Duration::ZERO;
    let cap = |waited: Duration| {
        run.wait_budget.map_or(run.stall_cap, |budget| {
            run.stall_cap.min(budget.saturating_sub(waited))
        })
    };
    let first = stream_to(
        &mut world,
        &mut gpu,
        start.position,
        [0.0; 3],
        start.forward(),
        run.view_only,
        cap(waited),
    )?;
    waited += first.took;
    record(
        &mut csv,
        "start",
        0.0,
        began.elapsed().as_secs_f64(),
        &first,
        &world,
    )?;
    log.say(format!(
        "at the start of the flight: streaming {} after {:.1} s",
        if first.settled {
            "caught up"
        } else {
            "NOT caught up"
        },
        first.took.as_secs_f64()
    ));

    if run.warm {
        warm(&flight, ground, &mut world, &mut gpu, run, &mut log)?;
    }

    let mut slowest = Duration::ZERO;
    let mut drawn = 0u32;
    let mut in_a_row = 0u32;
    let mut stopped = false;
    // The holes the scene thread has found so far: a frame's are those found since the last look.
    let mut seen_holes = world.stats().work.holes_found;
    let total = frames.len();
    for (n, &frame) in frames.iter().enumerate() {
        let t = flight.frame_time(frame, render.fps);
        let pose = flight.pose_at(t, Some(ground));
        let camera = pose.camera();
        reach(Stage::BeforeStreaming, frame, &mut world);
        let streamed = stream_to(
            &mut world,
            &mut gpu,
            camera.position,
            velocity(&flight, t, ground),
            camera.forward(),
            run.view_only,
            cap(waited),
        )?;
        waited += streamed.took;
        slowest = slowest.max(streamed.took);
        if streamed.settled {
            in_a_row = 0;
        } else {
            in_a_row += 1;
            log.unsettled.push(frame);
            log.say(format!(
                "frame {frame} (t {t:.2} s): STREAMING DID NOT CATCH UP in {:.0} s: the camera is {:.1} m ahead of the scene, {} bricks wait for others, {} are queued, {} soft misses",
                streamed.took.as_secs_f64(),
                streamed.lag_voxels / brick_store::VOXELS_PER_METRE,
                streamed.waiting,
                streamed.pending,
                streamed.soft_misses
            ));
        }
        reach(Stage::BeforeLook, frame, &mut world);
        // A look for holes, at every `hole_every`th frame and at the last.
        let last = n + 1 == total;
        if last || frame % run.hole_every.max(1) == 0 {
            if let Some(update) = world.look_now(true)? {
                gpu.update_scene(world.scene(), &update)?;
            }
            let found = world.stats().work.holes_found;
            if found > seen_holes {
                let holes = found - seen_holes;
                log.holes.push((frame, holes));
                log.say(format!(
                    "frame {frame} (t {t:.2} s): {holes} HOLES in the scene"
                ));
            }
            seen_holes = found;
        }
        let over = places.over_ground(camera.position);
        if over < 0.0 {
            log.underground.push((frame, -over));
            log.say(format!(
                "frame {frame} (t {t:.2} s): THE CAMERA IS {:.1} m UNDER THE GROUND",
                -over
            ));
        }
        let falls = brick_store::nearest_fall_feet(
            camera.position,
            planet.map().mist_falls(),
            &machine::profile(),
        );
        gpu.set_falls(&falls);
        let image = draw(&mut gpu, &camera, &pose, &render, &fit, date, t);
        write_png(&run.out.join(frame_name(frame)), &image)?;
        record(
            &mut csv,
            &frame.to_string(),
            t,
            began.elapsed().as_secs_f64(),
            &streamed,
            &world,
        )?;
        drawn += 1;
        if n % 30 == 0 || last {
            eprintln!(
                "frame {frame} ({}/{total}) t {t:.2} s, streaming {:.2} s, {:.0} s elapsed",
                n + 1,
                streamed.took.as_secs_f64(),
                began.elapsed().as_secs_f64()
            );
        }
        if in_a_row >= run.max_unsettled.max(1) {
            log.say(format!(
                "STOPPED at frame {frame}: {in_a_row} frames in a row were drawn before the streaming caught up (--stall-cap {:.0} s each); the {} frames after it are not drawn",
                run.stall_cap.as_secs_f64(),
                total - n - 1
            ));
            stopped = true;
            break;
        }
    }

    log.say(format!(
        "{drawn} frames in {:.0} s; the longest wait for the streaming was {:.1} s; {} frames drawn before it caught up, {} with holes, {} with the camera in the ground",
        began.elapsed().as_secs_f64(),
        slowest.as_secs_f64(),
        log.unsettled.len(),
        log.holes.len(),
        log.underground.len()
    ));
    let mut report = log.lines.join("\n");
    let _ = write!(
        report,
        "\nunsettled frames: {:?}\nframes with holes (and how many): {:?}\nframes with the camera in the ground (and how many m): {:?}\n",
        log.unsettled, log.holes, log.underground
    );
    std::fs::write(run.out.join("flythrough.txt"), report)?;
    Ok(
        if log.unsettled.is_empty()
            && log.holes.is_empty()
            && log.underground.is_empty()
            && !stopped
        {
            0
        } else {
            2
        },
    )
}

/// One frame, settled: the sky, the Weather and the water at the pose's time, a fresh history, and
/// `render.settle` frames of a still camera.
pub(super) fn draw(
    gpu: &mut Offscreen,
    camera: &Camera,
    pose: &super::flight::Pose,
    render: &Render,
    fit: &SkyFit,
    date: u32,
    t: f64,
) -> render::Image {
    let sky = DaySky::on(
        fit,
        pose.time_of_day,
        date,
        latitude_degrees(camera.position),
    );
    gpu.set_day_sky(sky, true);
    gpu.set_weather(weather(render, pose.cover, t));
    gpu.set_water_time(t);
    gpu.reset_accumulation();
    gpu.settle_hardware();
    // The exposure of the first frame is its own, not a step from the frame drawn before it.
    let mut image = gpu.render_upscaled_first(camera);
    for _ in 1..render.settle {
        image = gpu.render_upscaled(camera);
    }
    image
}

/// The pre-pass: the camera at every half second of the path and at its end, waiting for the
/// streaming each time (at most [`Run::warm_cap`]), with a line for each stretch that took long.
/// Nothing is drawn; it wakes the generator and the loader's caches, and says where the real-time run
/// will lag. It stops after [`Run::max_unsettled`] points in a row that the streaming did not catch
/// up to.
fn warm(
    flight: &Flight,
    ground: &dyn Fn(V3) -> f64,
    world: &mut World,
    gpu: &mut Offscreen,
    run: &Run,
    log: &mut Log,
) -> Result<(), Box<dyn Error>> {
    const POINT_STEP: f64 = 0.5;
    let began = Instant::now();
    let steps = (flight.duration() / POINT_STEP).ceil() as u32;
    let (mut slow, mut in_a_row, mut visited) = (0, 0, 0);
    for s in 0..=steps {
        let t = (f64::from(s) * POINT_STEP).min(flight.duration());
        let camera = flight.pose_at(t, Some(ground)).camera();
        let streamed = stream_to(
            world,
            gpu,
            camera.position,
            velocity(flight, t, ground),
            camera.forward(),
            run.view_only,
            run.warm_cap,
        )?;
        visited += 1;
        if streamed.took > Duration::from_secs(2) || !streamed.settled {
            slow += 1;
            log.say(format!(
                "warm: t {t:.1} s took {:.1} s to stream{}",
                streamed.took.as_secs_f64(),
                if streamed.settled {
                    ""
                } else {
                    " and did not catch up"
                }
            ));
        }
        in_a_row = if streamed.settled { 0 } else { in_a_row + 1 };
        if in_a_row >= run.max_unsettled.max(1) {
            log.say(format!(
                "warm pass STOPPED at t {t:.1} s: {in_a_row} points in a row did not catch up (--warm-cap {:.0} s each)",
                run.warm_cap.as_secs_f64()
            ));
            break;
        }
    }
    log.say(format!(
        "warm pass: {visited} points of {} in {:.0} s, {slow} slow",
        steps + 1,
        began.elapsed().as_secs_f64()
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::realtime::UntouchedTestPlanet;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    #[test]
    fn frames_are_every_one_of_the_flight_unless_a_span_or_stride_is_asked_for() {
        assert_eq!(select(601, 60, None, None, 1, false).len(), 601);
        assert_eq!(
            select(601, 60, Some(1.0), Some(2.0), 1, false),
            (60..=120).collect::<Vec<_>>()
        );
        assert_eq!(
            select(601, 60, None, None, 100, false),
            [0, 100, 200, 300, 400, 500, 600]
        );
        // A span past the end is held to it, and one before the start to the start.
        assert_eq!(
            select(61, 60, Some(0.5), Some(99.0), 1, false).last(),
            Some(&60)
        );
        assert!(select(61, 60, Some(0.9), Some(0.2), 1, false).is_empty());
    }

    #[test]
    fn a_short_run_draws_three_frames_spread_over_the_span() {
        assert_eq!(select(601, 60, None, None, 1, true), [0, 300, 600]);
        assert_eq!(select(1, 60, None, None, 1, true), [0]);
    }

    #[test]
    fn a_frame_is_named_by_its_place_in_the_whole_flight_so_that_parts_line_up() {
        assert_eq!(frame_name(0), "frame_000000.png");
        assert_eq!(frame_name(3600), "frame_003600.png");
    }

    /// A flight of a second at 10 frames a second on the test Planet (11 frames), at 64x36 over two
    /// frames each: the script and the run that flies it into `dir`.
    fn short_flight(dir: &std::path::Path, name: &str) -> Run {
        std::fs::create_dir_all(dir).unwrap();
        let script = dir.join("path.toml");
        std::fs::write(
            &script,
            "[flight]\nfps = 10\nsize = [64, 36]\nsettle = 2\n\
             [[key]]\nat = { lat = 0, lon = 0, height = 40 }\nlook = { bearing = 90, pitch = -20 }\ntime = 0.3\n\
             [[key]]\nat = { lat = 0.005, lon = 0.01, height = 25 }\nlook = { bearing = 90, pitch = -20 }\ntime = 0.6\ncover = 0.5\nduration = 1\n",
        )
        .unwrap();
        Run {
            script,
            out: dir.join(name),
            from: None,
            to: None,
            stride: 1,
            warm: false,
            stall_cap: Duration::from_secs(60),
            warm_cap: Duration::from_secs(30),
            max_unsettled: MAX_UNSETTLED,
            hole_every: 1,
            short: false,
            size: None,
            fps: None,
            view_only: false,
            wait_budget: None,
        }
    }

    fn dir_for(what: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flythrough-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// `run` flown over a copy of `planet`'s own, with the loader and the scene thread stepped.
    fn fly_stepped(
        planet: &UntouchedTestPlanet,
        run: &Run,
        reach: &mut dyn FnMut(Stage, u32, &mut World),
    ) -> Result<u8, Box<dyn Error>> {
        fly(run, planet.build_stepped()?, reach)
    }

    fn log_of(run: &Run) -> String {
        std::fs::read_to_string(run.out.join("flythrough.txt")).unwrap()
    }

    /// The flights share one test Planet, because building it is most of what a flight costs
    /// (#714). nextest runs every test in a process of its own, so the cases are one test. Each
    /// flight runs on a copy of its own ([`UntouchedTestPlanet`]), but the `again` flight of
    /// `a_frame_is_the_same_whole_from_the_middle_with_a_stride_and_after_a_warm_pass`, which
    /// builds a fresh test Planet of its own so that two builds are compared. A case that fails
    /// does not stop the ones after it. It needs a GPU (lavapipe in CI): `windows-tests` skips it
    /// by name.
    #[test]
    fn the_flights_over_one_test_planet() {
        macro_rules! cases {
            ($($case:ident),+ $(,)?) => {
                [$((stringify!($case), $case as fn(&UntouchedTestPlanet))),+]
            };
        }
        let planet = UntouchedTestPlanet::new();
        let untouched = planet.content_hash();
        let mut failed = Vec::new();
        for (name, case) in cases![
            a_short_flythrough_writes_numbered_frames_and_a_log_and_a_clean_run_is_status_0,
            a_hole_in_a_frame_is_found_named_in_the_log_and_makes_the_status_2,
            a_frame_drawn_before_the_streaming_caught_up_is_named_and_makes_the_status_2,
            a_run_whose_streaming_is_stuck_stops_after_so_many_frames_in_a_row,
            a_frame_is_the_same_whole_from_the_middle_with_a_stride_and_after_a_warm_pass,
        ] {
            eprintln!("case {name}");
            if catch_unwind(AssertUnwindSafe(|| case(&planet))).is_err() {
                eprintln!("case {name} FAILED");
                failed.push(name.to_owned());
            }
            if planet.content_hash() != untouched {
                failed.push(format!("{name} changed the shared test Planet"));
                break;
            }
        }
        assert!(failed.is_empty(), "failed cases: {failed:#?}");
    }

    /// A short flight on the test Planet with the loader and the scene thread stepped (no threads,
    /// no sleeps): every frame is drawn settled, with no hole and the camera over the ground, so the
    /// status is 0.
    fn a_short_flythrough_writes_numbered_frames_and_a_log_and_a_clean_run_is_status_0(
        planet: &UntouchedTestPlanet,
    ) {
        let dir = dir_for("clean");
        let mut run = short_flight(&dir, "frames");
        run.warm = true;
        run.short = true;
        let status = fly_stepped(planet, &run, &mut |_, _, _| {}).unwrap();
        // 11 frames at 10 fps over a second; the smoke test draws the first, the middle and the last.
        for n in [0, 5, 10] {
            let path = run.out.join(frame_name(n));
            let image =
                png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()))
                    .read_info()
                    .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert_eq!((image.info().width, image.info().height), (64, 36));
        }
        let log = log_of(&run);
        assert!(
            log.contains("3 frames of 11")
                && log.contains("warm pass")
                && log.contains("holes: looked for at every frame")
                && log.contains("0 frames drawn before it caught up, 0 with holes, 0 with the camera in the ground"),
            "{log}"
        );
        assert_eq!(status, 0, "{log}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A split brick whose children are gone from the store is a hole: the scene thread's look finds
    /// it, the frame it was found at is in the log, and the status is 2.
    fn a_hole_in_a_frame_is_found_named_in_the_log_and_makes_the_status_2(
        planet: &UntouchedTestPlanet,
    ) {
        let dir = dir_for("hole");
        let run = short_flight(&dir, "frames");
        let mut taken = false;
        let status = fly_stepped(planet, &run, &mut |stage, frame, world| {
            if stage == Stage::BeforeLook && frame == 5 {
                let shared = world.shared_store();
                let mut store = shared.write().unwrap();
                // A brick that is drawn is under a brick that is split: take the children of that
                // one, so that the drawn brick is gone from the store. (What is under the drawn
                // brick, held for the margin, goes first: the store takes a unit's children from the
                // bottom up.)
                'levels: for level in 1..store.level_count() - 1 {
                    for coord in store.level(level).unwrap().sorted_coords() {
                        let voxel = coord.0.map(|v| v << (level + 3));
                        if world.scene().level_at(voxel) != Some(level) {
                            continue;
                        }
                        let _ = store.evict_children(level, coord, |_, _| false);
                        if store
                            .evict_children(level + 1, coord.parent(), |_, _| false)
                            .is_some()
                        {
                            taken = true;
                            break 'levels;
                        }
                    }
                }
            }
        })
        .unwrap();
        assert!(taken, "the test found no brick to take the children of");
        let log = log_of(&run);
        assert_eq!(status, 2, "{log}");
        assert!(
            log.contains("frame 5 (t 0.50 s):") && log.contains("HOLES in the scene"),
            "{log}"
        );
        assert!(
            log.contains("frames with holes (and how many): [(5,"),
            "{log}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Streaming held (the scene is not moved to the camera) cannot catch up: the frame is drawn
    /// anyway, named as drawn before it, and the status is 2.
    fn a_frame_drawn_before_the_streaming_caught_up_is_named_and_makes_the_status_2(
        planet: &UntouchedTestPlanet,
    ) {
        let dir = dir_for("unsettled");
        let mut run = short_flight(&dir, "frames");
        run.stall_cap = Duration::from_secs(3);
        let status = fly_stepped(planet, &run, &mut |stage, frame, world| {
            if stage == Stage::BeforeStreaming && frame == 5 {
                world.pause_loading(true);
            }
        })
        .unwrap();
        let log = log_of(&run);
        assert_eq!(status, 2, "{log}");
        assert!(
            log.contains("frame 5 (t 0.50 s): STREAMING DID NOT CATCH UP"),
            "{log}"
        );
        assert!(
            !log.contains("frame 4 (t 0.40 s): STREAMING DID NOT"),
            "{log}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A streaming that is stuck stops the run after `max_unsettled` frames in a row, not after every
    /// frame of the flight has used its cap.
    fn a_run_whose_streaming_is_stuck_stops_after_so_many_frames_in_a_row(
        planet: &UntouchedTestPlanet,
    ) {
        let dir = dir_for("stuck");
        let mut run = short_flight(&dir, "frames");
        run.stall_cap = Duration::from_secs(3);
        run.max_unsettled = 2;
        let status = fly_stepped(planet, &run, &mut |stage, frame, world| {
            if stage == Stage::BeforeStreaming && frame == 3 {
                world.pause_loading(true);
            }
        })
        .unwrap();
        let log = log_of(&run);
        assert_eq!(status, 2, "{log}");
        assert!(
            log.contains("STOPPED at frame 4: 2 frames in a row"),
            "{log}"
        );
        assert!(run.out.join(frame_name(4)).exists() && !run.out.join(frame_name(5)).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The most that a frame may differ, in values of 0 to 255, when it is drawn after other frames and
    /// when it is drawn first. What is left of the history is the radiance cache (the GI's cache of
    /// light, the world's and not the image's, which no call of the renderer clears), a few values.
    /// With the 40 km test Planet's air scaled to its radius (#397) the history reaches 9 on
    /// ubuntu-24.04's lavapipe; 12 leaves room for other drivers.
    const MOST_HISTORY_LSB: u8 = 12;
    /// How many pixels of a frame may differ by more: one in a thousand. The upscaler drops a pixel's
    /// history past a hard distance to its neighbours, so a pixel right at that distance (one on the
    /// horizon, for a step of 1 in 255 next to it) can keep it in one run and lose it in the other
    /// (#486: one pixel of 2304, by 21, on ubuntu-24.04's lavapipe).
    const MOST_OVER: f32 = 0.001;
    /// The same on a software renderer, which CI draws with: 4 pixels. On its lavapipe two frames
    /// of a part of the flight differ from the whole flight's in 4 pixels of 2304, by more than
    /// [`MOST_HISTORY_LSB`] (#673). A graphics card keeps [`MOST_OVER`], which is 2 pixels here.
    const MOST_OVER_IN_SOFTWARE: usize = 4;

    /// A frame is a function of its place on the path, as near as the renderer's own history lets it
    /// be: the frames of the whole flight and the frames of a part of it (`--from`), a sample of it
    /// (`--stride`) and of one with a warm pass first are within [`MOST_HISTORY_LSB`] of each other,
    /// but for [`MOST_OVER`] of the pixels ([`MOST_OVER_IN_SOFTWARE`] on a software renderer)
    /// (the bands' depth for the speed and the exposure have no memory of the frames before; the
    /// radiance cache has), and the same flight twice is the same files, byte for byte.
    ///
    /// The `again` flight builds a fresh test Planet of its own (whose content hash is compared
    /// with the shared one's) so that the same flight twice is also two builds of the world; every
    /// other flight runs on a copy of the shared Planet.
    fn a_frame_is_the_same_whole_from_the_middle_with_a_stride_and_after_a_warm_pass(
        planet: &UntouchedTestPlanet,
    ) {
        let dir = dir_for("same");
        let whole = short_flight(&dir, "whole");
        assert_eq!(fly_stepped(planet, &whole, &mut |_, _, _| {}).unwrap(), 0);
        // `gpu.gpu_info()`'s device type, as the run's log names it.
        let software = log_of(&whole)
            .lines()
            .any(|l| l.starts_with("GPU: ") && l.ends_with("(Cpu)"));
        let read = |run: &Run, n: u32| std::fs::read(run.out.join(frame_name(n))).unwrap();
        let again = short_flight(&dir, "again");
        let fresh = UntouchedTestPlanet::new();
        assert_eq!(
            fresh.content_hash(),
            planet.content_hash(),
            "two builds of the test Planet differ"
        );
        assert_eq!(fly_stepped(&fresh, &again, &mut |_, _, _| {}).unwrap(), 0);
        drop(fresh);
        for n in 0..=10 {
            assert!(
                read(&again, n) == read(&whole, n),
                "TWICE: frame {n} differs"
            );
        }
        let mut part = short_flight(&dir, "part");
        part.from = Some(0.5);
        assert_eq!(fly_stepped(planet, &part, &mut |_, _, _| {}).unwrap(), 0);
        let mut strided = short_flight(&dir, "stride");
        strided.stride = 3;
        assert_eq!(fly_stepped(planet, &strided, &mut |_, _, _| {}).unwrap(), 0);
        let mut warmed = short_flight(&dir, "warm");
        warmed.warm = true;
        warmed.from = Some(0.7);
        assert_eq!(fly_stepped(planet, &warmed, &mut |_, _, _| {}).unwrap(), 0);
        let mut differ = Vec::new();
        for (run, frames) in [
            (&part, vec![5, 6, 7, 8, 9, 10]),
            (&strided, vec![0, 3, 6, 9]),
            (&warmed, vec![7, 8, 9, 10]),
        ] {
            for n in frames {
                let (a, b) = (read(run, n), read(&whole, n));
                let decode = |bytes: &[u8]| {
                    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
                        .read_info()
                        .unwrap();
                    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
                    reader.next_frame(&mut pixels).unwrap();
                    pixels
                };
                let (pa, pb) = (decode(&a), decode(&b));
                let differing = pa.iter().zip(&pb).filter(|(x, y)| x != y).count();
                let worst = pa
                    .iter()
                    .zip(&pb)
                    .map(|(x, y)| u8::abs_diff(*x, *y))
                    .max()
                    .unwrap_or(0);
                // RGBA, a byte each.
                let over = pa
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(pb.as_chunks::<4>().0)
                    .filter(|(x, y)| {
                        x.iter()
                            .zip(*y)
                            .any(|(x, y)| u8::abs_diff(*x, *y) > MOST_HISTORY_LSB)
                    })
                    .count();
                let most_over = if software {
                    MOST_OVER_IN_SOFTWARE
                } else {
                    (MOST_OVER * (pa.len() / 4) as f32) as usize
                };
                if over > most_over {
                    differ.push(format!(
                        "frame {n} of {}: {differing} of {} values differ, by {worst} at most, and \
                         {over} pixels by more than {MOST_HISTORY_LSB}",
                        run.out.file_name().unwrap().to_string_lossy(),
                        pa.len()
                    ));
                }
            }
        }
        assert!(differ.is_empty(), "not the whole flight's: {differ:#?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
