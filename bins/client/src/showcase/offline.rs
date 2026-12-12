//! The offline mode of `client flythrough`: numbered PNG frames at a fixed rate and size, each frame
//! settled, with no regard for real time.
//!
//! The world is the real one, with the real loader workers and scene thread
//! ([`crate::bench::realtime::build_full`]), and the camera is told where it is every frame as the
//! game does (with its velocity, which is what the loader looks ahead along). What differs from the
//! window is the clock: before a frame is drawn, the run **waits for the streaming to catch up** to
//! the camera (the scene's lag, the bricks that wait for the ones under them, and the loader's
//! queue), up to [`Run::stall_cap`], and says so in the log if it did not. Then the frame is drawn
//! from a fresh history over [`Render::settle`] frames of a still camera, as the look-dev tour
//! settles its Primary image, so a frame depends on the path, the seed and nothing else (not on
//! how fast the machine is, nor on the frame before it).
//!
//! **Holes.** The scene thread's look at every split brick for a hole is a pass over the scene (0.3 s
//! at full size), so it runs every [`Run::hole_every`] frames and at the last. A hole, or a frame drawn
//! before the streaming settled, makes the run's exit status 2 and is listed in `flythrough.txt`.

use std::error::Error;
use std::fmt::Write as _;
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
    /// The longest the run waits for the streaming to catch up to a frame's camera.
    pub stall_cap: Duration,
    /// Frames between looks for holes.
    pub hole_every: u32,
    /// A smoke test: the test Planet, a tiny frame, three frames.
    pub short: bool,
    pub size: Option<(u32, u32)>,
    pub fps: Option<u32>,
}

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
struct Streamed {
    took: Duration,
    settled: bool,
    lag_voxels: f64,
    pending: usize,
    waiting: usize,
}

/// Tells the world where the camera is and gives what it made to the GPU.
fn follow(
    world: &mut World,
    gpu: &mut Offscreen,
    position: V3,
    velocity: V3,
) -> Result<(), Box<dyn Error>> {
    if let Some(update) = world.recentre_moving(position, velocity)? {
        gpu.update_scene(world.scene(), &update)?;
    }
    Ok(())
}

/// Follows the camera until the streaming has caught up to it, or `cap` has passed.
fn stream_to(
    world: &mut World,
    gpu: &mut Offscreen,
    position: V3,
    velocity: V3,
    cap: Duration,
) -> Result<Streamed, Box<dyn Error>> {
    let began = Instant::now();
    loop {
        follow(world, gpu, position, velocity)?;
        let loader = world.loader().unwrap_or_default();
        let (waiting, pending) = (world.waiting() + world.rebanding(), loader.pending);
        let settled = world.caught_up(position) && waiting == 0 && pending == 0;
        let streamed = Streamed {
            took: began.elapsed(),
            settled,
            lag_voxels: world.lag(position),
            pending,
            waiting,
        };
        if settled || began.elapsed() >= cap {
            return Ok(streamed);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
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
    holes: Vec<(u32, usize)>,
}

impl Log {
    fn say(&mut self, line: String) {
        eprintln!("{line}");
        self.lines.push(line);
    }
}

/// Runs the flight, writes the frames and `flythrough.txt`, and returns the exit status: 0, or 2 if a
/// frame was drawn before the streaming had caught up to it or with a hole in it.
pub fn run(run: &Run) -> Result<u8, Box<dyn Error>> {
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

    let hooks = GenHooks::default();
    let built = if run.short {
        build_test(&hooks)?
    } else {
        build_full(&hooks)?
    };
    let Built {
        mut world, setup, ..
    } = built;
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
    gpu.set_ground_level(f64::from(planet.radius()));
    gpu.pin_water_tier(crate::bench_tier());
    world.set_buffer_limit(gpu.buffer_limit_words());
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
    if frames.is_empty() {
        return Err("no frame is in the span asked for".into());
    }

    // The world was made at the Spawn; the first wait is for the Guard and everything under the
    // camera at the start, which can take minutes on a cold run.
    let start = flight.pose_at(0.0, Some(ground)).camera();
    let first = stream_to(
        &mut world,
        &mut gpu,
        start.position,
        [0.0; 3],
        Duration::from_secs(1_800),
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
    let total = frames.len();
    for (n, &frame) in frames.iter().enumerate() {
        let t = flight.frame_time(frame, render.fps);
        let pose = flight.pose_at(t, Some(ground));
        let camera = pose.camera();
        let streamed = stream_to(
            &mut world,
            &mut gpu,
            camera.position,
            velocity(&flight, t, ground),
            run.stall_cap,
        )?;
        slowest = slowest.max(streamed.took);
        if !streamed.settled {
            log.unsettled.push(frame);
            log.say(format!(
                "frame {frame} (t {t:.2} s): STREAMING DID NOT CATCH UP in {:.0} s: the camera is {:.1} m ahead of the scene, {} bricks wait for others, {} are queued",
                streamed.took.as_secs_f64(),
                streamed.lag_voxels / brick_store::VOXELS_PER_METRE,
                streamed.waiting,
                streamed.pending
            ));
        }
        // A look for holes: once a second of the video and at the end.
        let last = n + 1 == total;
        if last || frame % run.hole_every.max(1) == 0 {
            if let Some(update) = world.look_now(true)? {
                gpu.update_scene(world.scene(), &update)?;
            }
            let holes = world.stats().holes;
            if holes > 0 {
                log.holes.push((frame, holes));
                log.say(format!(
                    "frame {frame} (t {t:.2} s): {holes} HOLES in the scene"
                ));
            }
        }
        let image = draw(&mut gpu, &camera, &pose, &render, &fit, date, t);
        write_png(&run.out.join(frame_name(frame)), &image)?;
        drawn += 1;
        if n % 30 == 0 || last {
            eprintln!(
                "frame {frame} ({}/{total}) t {t:.2} s, streaming {:.2} s, {:.0} s elapsed",
                n + 1,
                streamed.took.as_secs_f64(),
                began.elapsed().as_secs_f64()
            );
        }
    }

    log.say(format!(
        "{drawn} frames in {:.0} s; the longest wait for the streaming was {:.1} s; {} frames drawn before it caught up, {} with holes",
        began.elapsed().as_secs_f64(),
        slowest.as_secs_f64(),
        log.unsettled.len(),
        log.holes.len()
    ));
    let mut report = log.lines.join("\n");
    let _ = write!(
        report,
        "\nunsettled frames: {:?}\nframes with holes: {:?}\n",
        log.unsettled, log.holes
    );
    std::fs::write(run.out.join("flythrough.txt"), report)?;
    Ok(if log.unsettled.is_empty() && log.holes.is_empty() {
        0
    } else {
        2
    })
}

/// One frame, settled: the sky, the Weather and the water at the pose's time, a fresh history, and
/// `render.settle` frames of a still camera.
fn draw(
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
    let mut image = gpu.render_upscaled(camera);
    for _ in 1..render.settle {
        image = gpu.render_upscaled(camera);
    }
    image
}

/// The pre-pass: the camera at every half second of the path, waiting for the streaming each time,
/// with a line for each stretch that took long. Nothing is drawn; it wakes the generator and the
/// loader's caches, and says where the real-time run will lag.
fn warm(
    flight: &Flight,
    ground: &dyn Fn(V3) -> f64,
    world: &mut World,
    gpu: &mut Offscreen,
    run: &Run,
    log: &mut Log,
) -> Result<(), Box<dyn Error>> {
    const STEP: f64 = 0.5;
    let began = Instant::now();
    let steps = (flight.duration() / STEP).ceil() as u32;
    let mut slow = 0;
    for s in 0..=steps {
        let t = (f64::from(s) * STEP).min(flight.duration());
        let camera = flight.pose_at(t, Some(ground)).camera();
        let streamed = stream_to(
            world,
            gpu,
            camera.position,
            velocity(flight, t, ground),
            run.stall_cap,
        )?;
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
    }
    log.say(format!(
        "warm pass: {} points in {:.0} s, {slow} slow",
        steps + 1,
        began.elapsed().as_secs_f64()
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// A short flight on the test Planet, small. It needs a GPU (lavapipe in CI): `windows-tests`
    /// skips it by name. The real Planet's flight is the 4090's.
    #[test]
    fn a_short_flythrough_writes_numbered_frames_and_a_log() {
        let out = std::env::temp_dir().join(format!("flythrough-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let script = out.join("path.toml");
        std::fs::write(
            &script,
            "[flight]\nfps = 10\n[[key]]\nat = { lat = 0, lon = 0, height = 3000, from = \"sea\" }\nlook = { bearing = 90, pitch = -20 }\ntime = 0.3\n\
             [[key]]\nat = { lat = 0.01, lon = 0.02, height = 1500, from = \"sea\" }\nlook = { bearing = 90, pitch = -20 }\ntime = 0.6\ncover = 0.5\nduration = 1\n",
        )
        .unwrap();
        let frames = out.join("frames");
        let status = run(&Run {
            script,
            out: frames.clone(),
            from: None,
            to: None,
            stride: 1,
            warm: true,
            stall_cap: Duration::from_secs(120),
            hole_every: 5,
            short: true,
            size: None,
            fps: None,
        })
        .unwrap();
        assert!(status == 0 || status == 2);
        // 11 frames at 10 fps over a second; the smoke test draws the first, the middle and the last.
        for n in [0, 5, 10] {
            let path = frames.join(frame_name(n));
            let image =
                png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()))
                    .read_info()
                    .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert_eq!((image.info().width, image.info().height), (64, 36));
        }
        let log = std::fs::read_to_string(frames.join("flythrough.txt")).unwrap();
        assert!(
            log.contains("3 frames of 11") && log.contains("warm pass"),
            "{log}"
        );
        let _ = std::fs::remove_dir_all(&out);
    }
}
