//! The cold start's look (#432): `client lookdev --out DIR --cold 5,15,30 [--cold-hour H]`.
//!
//! A cold start at the Spawn as the client makes it (the same load, the loader and the scene thread
//! running, frames at 60 Hz), the camera [`SPAWN_HEIGHT`](crate::SPAWN_HEIGHT) over the ground,
//! facing the Spawn's view (bearing 128 degrees) and **level** (the window spawns pitched down).
//! The times are seconds of loading after `load` returns, which is when the player has control.
//!
//! At each time the loader is paused and no more of what it made is taken in, so the scene on the
//! GPU is frozen, and it is shaded once, settled as a still view. The time the capture takes is not
//! counted. Then loading goes on until nothing is left to load, or [`FILL_CAP`], and that last
//! state is shaded too.
//!
//! It writes `tNN.png`, `settled.png`, the sheet `board.png` (a row a time and the last state) and
//! `stats.txt`: how much was loaded, and how bright the sky and the ground are.

use std::error::Error;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use render::daylight::{SkyFit, latitude_degrees};
use render::{Camera, Image, Mode, Offscreen, Scene};
use sim::{DEFAULT_DAY_LENGTH_SECONDS, WorldClock};

use super::run::{Options, still_settled};
use super::tour::{Row, Tone, contact_sheet};
use crate::bench::realtime::{GenHooks, build_full};
use crate::bench::write_png;
use crate::day::DayClock;
use crate::loader::gpu_maker::Handle as Maker;
use crate::world::World;

const FRAME: Duration = Duration::from_micros(16_667);
/// Frames of the frozen fill before it is shaded, for the radiance cache.
const WARM_FRAMES: u32 = 128;
/// The longest wait for the fill to finish: the last state is then drawn as it is, and the
/// statistics say what was left.
const FILL_CAP: Duration = Duration::from_secs(420);
/// How often the wait for the fill says what is left.
const PROGRESS: Duration = Duration::from_secs(20);

/// What the capture draws with, which every frame moves on.
struct Run {
    world: World,
    gpu: Offscreen,
    camera: Camera,
    frames: u64,
    /// The GPU maker of ground, if the GPU makes it here, told of each frame as the window tells
    /// it (#562).
    maker: Option<Maker>,
}

impl Run {
    /// One paced frame of the window: what the loader made is taken in, copied to the GPU and drawn.
    fn frame(&mut self) -> Result<(), Box<dyn Error>> {
        let began = Instant::now();
        if let Some(update) = self.world.recentre(self.camera.position)? {
            self.gpu.update_scene(self.world.scene(), &update)?;
        }
        self.gpu.draw_upscaled_timed(&self.camera);
        self.gpu.take_hardware_updates();
        self.frames += 1;
        std::thread::sleep(FRAME.saturating_sub(began.elapsed()));
        if let Some(maker) = &self.maker {
            let gpu_ms = self.gpu.timings().total().average();
            maker.frame(began.elapsed().as_secs_f64() * 1e3, gpu_ms, false);
        }
        Ok(())
    }

    /// Whether the resident set is complete for the bands: nothing waits and nothing is queued.
    fn filled(&self) -> bool {
        self.world.waiting() == 0
            && self.world.rebanding() == 0
            && self.world.caught_up(self.camera.position)
            && self.world.loader().is_some_and(|l| l.pending == 0)
    }

    /// What keeps [`Run::filled`] from being true.
    fn left(&self) -> String {
        let loader = self.world.loader().unwrap_or_default();
        format!(
            "{} waiting, {} rebanding, {} asked and not received, {} generated, lag {:.1}",
            self.world.waiting(),
            self.world.rebanding(),
            loader.pending,
            loader.generated,
            self.world.lag(self.camera.position)
        )
    }

    /// The frozen fill, settled, and the exposure it is shown at.
    fn shade(&mut self, options: &Options) -> (Image, f32) {
        for _ in 0..WARM_FRAMES {
            self.gpu.draw_upscaled_timed(&self.camera);
        }
        let image = still_settled(&mut self.gpu, &self.camera, options);
        let stops = self.gpu.exposure_stops(false).unwrap_or(0.0);
        (image, stops)
    }
}

/// The pixels of a frame by what they hit: sky (no hit) and ground.
fn masks(depth: &[f32]) -> [(&'static str, Vec<bool>); 2] {
    [
        ("sky", depth.iter().map(|&d| d < 0.0).collect()),
        ("ground", depth.iter().map(|&d| d >= 0.0).collect()),
    ]
}

/// The mean display luma (Rec. 709 weights on the sRGB bytes, 0 to 255) of the pixels `mask`
/// keeps, or `None` if it keeps none.
fn mean_luma(image: &Image, mask: &[bool]) -> Option<f64> {
    let (mut sum, mut count) = (0u64, 0u64);
    for (pixel, _) in image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(mask)
        .filter(|(_, keep)| **keep)
    {
        sum += 2126 * u64::from(pixel[0]) + 7152 * u64::from(pixel[1]) + 722 * u64::from(pixel[2]);
        count += 1;
    }
    (count > 0).then(|| sum as f64 / count as f64 / 10_000.0)
}

/// The share of the image and the mean luma of the sky and the ground, and the exposure.
fn stats_of(
    text: &mut String,
    depth: &[f32],
    image: &Image,
    stops: f32,
) -> Result<(), std::fmt::Error> {
    for (name, mask) in &masks(depth) {
        let share = mask.iter().filter(|m| **m).count() as f64 * 100.0 / mask.len() as f64;
        match mean_luma(image, mask) {
            Some(luma) => writeln!(
                text,
                "  {name}: {share:.1}% of the image, mean luma {luma:.1}"
            )?,
            None => writeln!(text, "  {name}: none")?,
        }
    }
    writeln!(text, "  exposure: {stops:+.2} stops")
}

/// Runs the cold start and writes the sheet, returning its path.
pub fn run(options: &Options) -> Result<PathBuf, Box<dyn Error>> {
    let out: &Path = &options.out;
    std::fs::create_dir_all(out)?;
    // As the window does: the renderer is made over an empty scene before loading starts, so that
    // making it (the shaders' compile) is no part of the time the player has had control.
    let (w, h) = options.size;
    let mut gpu = Offscreen::new(w, h, &Scene::default())?;
    gpu.set_flat_ambient(false);
    gpu.set_denoise(render::Denoise::Full);
    gpu.set_sharpening(render::SHARPENING);
    gpu.pin_gi_rays_to_machine();
    let mut built = build_full(&GenHooks::default())?;
    // The player has control when `load` returns: the loader is running from here on.
    let control = Instant::now();
    let mut camera = built.setup.spawn;
    camera.turn(0.0, -camera.pitch);
    gpu.set_scene(built.world.scene())?;
    gpu.set_planet_radius(f64::from(crate::tool_planet().radius));
    built.start_maker(&gpu);
    let world = built.world;
    world.set_scene_paging(gpu.scene_paging());
    // The sky of a new Planet's first frame, as the window makes it, or of `--cold-hour`.
    let latitude = latitude_degrees(camera.position);
    let fit = SkyFit::at_spawn(latitude);
    let time = options
        .cold_hour
        .map_or(fit.start_time(), |hour| hour / 24.0);
    let mut day = DayClock::new(WorldClock::new(time, DEFAULT_DAY_LENGTH_SECONDS), fit);
    let drive = day.frame(0.0, 0u32, Mode::Primary, latitude);
    gpu.set_day_sky(drive.sky, true);
    gpu.set_water_time(day.water_time());
    let setup = control.elapsed();
    let gpu_name = gpu.gpu_info().name.clone();
    let mut run = Run {
        world,
        gpu,
        camera,
        frames: 0,
        maker: built.maker,
    };

    let mut stats = String::new();
    writeln!(
        stats,
        "{gpu_name}; {w}x{h}; {}; time of day {:.2} h; latitude {latitude:.4}; load {:.1} s before control; \
         first frame {:.1} s after it (counted in t)",
        machine::profile().describe(),
        time * 24.0,
        built.setup.load().as_secs_f64(),
        setup.as_secs_f64()
    )?;
    let mut rows = Vec::new();
    let mut paused = Duration::ZERO;
    let loading = |paused: Duration| control.elapsed().saturating_sub(paused);
    for &t in &options.cold {
        let at = Duration::from_secs(u64::from(t));
        while loading(paused) < at {
            run.frame()?;
        }
        let reached = loading(paused).as_secs_f64();
        let pause = Instant::now();
        run.world.pause_loading(true);
        let (image, stops) = run.shade(options);
        let depth = run.gpu.gbuffer().depth;
        let loader = run.world.loader().unwrap_or_default();
        writeln!(
            stats,
            "t = {t} s (frozen at {reached:.2} s after {} frames; {} bricks generated, {} queued, {} waiting)",
            run.frames,
            loader.generated,
            loader.pending,
            run.world.waiting()
        )?;
        stats_of(&mut stats, &depth, &image, stops)?;
        write_png(&out.join(format!("t{t:02}.png")), &image)?;
        rows.push((format!("t={t}s"), image));
        run.world.pause_loading(false);
        paused += pause.elapsed();
        std::fs::write(out.join("stats.txt"), &stats)?;
        eprintln!("cold: t = {t} s drawn");
    }

    let mut said = Instant::now();
    let complete = loop {
        if run.filled() {
            break true;
        }
        if loading(paused) > FILL_CAP {
            break false;
        }
        if said.elapsed() >= PROGRESS {
            said = Instant::now();
            eprintln!(
                "cold: {:.0} s, {}",
                loading(paused).as_secs_f64(),
                run.left()
            );
        }
        run.frame()?;
    };
    let filled = loading(paused).as_secs_f64();
    let state = if complete {
        format!("filled at {filled:.1} s")
    } else {
        format!("NOT complete at the {filled:.0} s cap: {}", run.left())
    };
    run.world.pause_loading(true);
    let (image, stops) = run.shade(options);
    let depth = run.gpu.gbuffer().depth;
    writeln!(stats, "settled ({state})")?;
    stats_of(&mut stats, &depth, &image, stops)?;
    write_png(&out.join("settled.png"), &image)?;
    rows.push(("last".to_string(), image));

    let sheet_rows: Vec<Row> = rows
        .into_iter()
        .map(|(label, image)| Row {
            label: vec![(Tone::Heading, label)],
            image: Some(image),
        })
        .collect();
    let title = [
        "Spawn cold start, bearing 128, level, t = seconds of loading after control".to_string(),
    ];
    let sheet = contact_sheet(&title, &sheet_rows, 120, 2600);
    let path = out.join("board.png");
    write_png(&path, &sheet)?;
    std::fs::write(out.join("stats.txt"), &stats)?;
    eprint!("{stats}");
    let maker = run.maker.take();
    // The World first, as the game does: its loader holds the maker.
    drop(run);
    if let Some(maker) = maker {
        maker.stop();
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_masks_split_the_pixels_by_hit() {
        let [(_, sky), (_, ground)] = masks(&[-1.0, 0.0, 3.0]);
        assert_eq!(sky, [true, false, false]);
        assert_eq!(ground, [false, true, true]);
    }

    #[test]
    fn the_mean_luma_is_of_the_kept_pixels_alone() {
        let image = Image {
            width: 2,
            height: 1,
            rgba: vec![255, 255, 255, 255, 0, 0, 0, 255],
        };
        assert_eq!(mean_luma(&image, &[true, false]), Some(255.0));
        assert_eq!(mean_luma(&image, &[false, false]), None);
    }
}
