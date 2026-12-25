//! The veil's pick board (#432): `client lookdev --out DIR --cold 5,15,30 [--cold-hour H]`.
//!
//! A cold start at the Spawn as the client makes it (the same load, the loader and the scene thread
//! running, frames at 60 Hz), the camera [`SPAWN_HEIGHT`](crate::SPAWN_HEIGHT) over the ground,
//! facing the Spawn's view (bearing 128 degrees) and **level** (the window spawns pitched down).
//! The times are seconds of loading after `load` returns, which is when the player has control.
//!
//! **Every veil is drawn of the same fill.** At each time the loader is paused and no more of what
//! it made is taken in, so the scene on the GPU is frozen, and it is shaded once with each
//! [`Veil`](render::Veil), each settled as a still view. The time the capture takes is not counted.
//! Then loading goes on until nothing is left to load, or [`FILL_CAP`], and that last state is
//! shaded with each veil too. The target is the last state with no veil.
//!
//! It writes `tNN-<veil>.png`, `settled-<veil>.png`, the sheet `board.png` (rows are the times and
//! the last state, columns the veils and the target) and `stats.txt`: how coarse the fill is, and
//! how bright the too coarse pixels are under each veil.

use std::error::Error;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use render::daylight::{SkyFit, latitude_degrees};
use render::{Camera, Image, Mode, Offscreen, Scene, Veil};
use sim::{DEFAULT_DAY_LENGTH_SECONDS, WorldClock};

use super::run::{Options, still_settled};
use super::tour::{Row, Tone, contact_sheet, draw_text};
use crate::bench::realtime::{GenHooks, build_full};
use crate::bench::write_png;
use crate::day::DayClock;
use crate::world::World;

const FRAME: Duration = Duration::from_micros(16_667);
/// Frames of the frozen fill before the first veil is drawn, for the radiance cache.
const WARM_FRAMES: u32 = 128;
/// The longest wait for the fill to finish: the last state is then drawn as it is, and the
/// statistics say what was left.
const FILL_CAP: Duration = Duration::from_secs(420);
/// How often the wait for the fill says what is left.
const PROGRESS: Duration = Duration::from_secs(20);
/// The columns, in order, and their names on the sheet.
const COLUMNS: [(Veil, &str); 3] = [
    (Veil::Off, "A no veil"),
    (Veil::Built, "B as built"),
    (Veil::Horizon, "C sky at horizon"),
];

/// What the capture draws with, which every frame moves on.
struct Run {
    world: World,
    gpu: Offscreen,
    camera: Camera,
    frames: u64,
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

    /// The frozen fill with `veil`, settled, and the exposure it is shown at.
    fn shade(&mut self, veil: Veil, options: &Options) -> (Image, f32) {
        self.gpu.set_veil(veil);
        let image = still_settled(&mut self.gpu, &self.camera, options);
        let stops = self.gpu.exposure_stops(false).unwrap_or(0.0);
        (image, stops)
    }
}

/// Which pixels of a frozen fill are which, by how many levels too coarse their hit is.
struct Masks {
    /// The share of all pixels at each count, 0 to 7, of the pixels that hit something.
    histogram: [f64; 8],
    /// Sky (no hit), sharp ground (at most one level too coarse: no veil), veiled (two or more),
    /// heavily veiled (four or more).
    masks: [(&'static str, Vec<bool>); 4],
}

impl Masks {
    fn of(depth: &[f32], too_coarse: &[u8]) -> Masks {
        let mut histogram = [0.0; 8];
        for (d, &n) in depth.iter().zip(too_coarse) {
            if *d >= 0.0 {
                histogram[usize::from(n & 7)] += 100.0 / depth.len() as f64;
            }
        }
        let mask = |keep: &dyn Fn(f32, u8) -> bool| -> Vec<bool> {
            depth
                .iter()
                .zip(too_coarse)
                .map(|(&d, &n)| keep(d, n))
                .collect()
        };
        Masks {
            histogram,
            masks: [
                ("sky", mask(&|d, _| d < 0.0)),
                ("sharp ground", mask(&|d, n| d >= 0.0 && n <= 1)),
                ("veiled (2+ levels)", mask(&|d, n| d >= 0.0 && n >= 2)),
                ("veiled 4+ levels", mask(&|d, n| d >= 0.0 && n >= 4)),
            ],
        }
    }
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

/// `image` with `label` written on it, on a dark strip at the top left.
fn labelled(image: &Image, label: &str) -> Image {
    let mut out = image.clone();
    let scale = 4;
    let (w, h) = (label.len() * 8 * scale + 4 * scale, 12 * scale);
    for y in 0..h.min(out.height as usize) {
        for x in 0..w.min(out.width as usize) {
            let at = (y * out.width as usize + x) * 4;
            out.rgba[at..at + 4].copy_from_slice(&[16, 16, 20, 255]);
        }
    }
    draw_text(
        &mut out,
        2 * scale,
        2 * scale,
        scale,
        label,
        [255, 255, 255, 255],
    );
    out
}

/// `images`, all of one size, side by side with a gap between.
fn side_by_side(images: &[Image]) -> Image {
    const GAP: usize = 8;
    let (w, h) = (images[0].width as usize, images[0].height as usize);
    let width = images.len() * (w + GAP) - GAP;
    let mut out = Image {
        width: width as u32,
        height: h as u32,
        rgba: vec![255; width * h * 4],
    };
    for (n, image) in images.iter().enumerate() {
        for y in 0..h {
            let to = (y * width + n * (w + GAP)) * 4;
            out.rgba[to..to + w * 4].copy_from_slice(&image.rgba[y * w * 4..][..w * 4]);
        }
    }
    out
}

fn stats_of(
    text: &mut String,
    masks: &Masks,
    shades: &[(&str, &Image, f32)],
) -> Result<(), std::fmt::Error> {
    let shares: Vec<String> = masks
        .histogram
        .iter()
        .enumerate()
        .filter(|(_, share)| **share >= 0.05)
        .map(|(n, share)| format!("{n}: {share:.1}%"))
        .collect();
    writeln!(
        text,
        "  ground pixels by levels too coarse: {}",
        shares.join(", ")
    )?;
    for (name, mask) in &masks.masks {
        let share = mask.iter().filter(|m| **m).count() as f64 * 100.0 / mask.len() as f64;
        write!(text, "  {name} ({share:.1}% of the image), mean luma:")?;
        for (veil, image, _) in shades {
            match mean_luma(image, mask) {
                Some(luma) => write!(text, "  {veil} {luma:.1}")?,
                None => write!(text, "  {veil} -")?,
            }
        }
        writeln!(text)?;
    }
    write!(text, "  exposure, stops:")?;
    for (veil, _, stops) in shades {
        write!(text, "  {veil} {stops:+.2}")?;
    }
    writeln!(text)
}

/// Runs the cold start and writes the board, returning its path.
pub fn run(options: &Options) -> Result<PathBuf, Box<dyn Error>> {
    let out: &Path = &options.out;
    std::fs::create_dir_all(out)?;
    // As the window does: the renderer is made over an empty scene before loading starts, so that
    // making it (the shaders' compile) is no part of the time the player has had control.
    let (w, h) = options.size;
    let mut gpu = Offscreen::new(w, h, &Scene::default())?;
    gpu.set_flat_ambient(false);
    gpu.set_denoise(render::Denoise::Full);
    let built = build_full(&GenHooks::default())?;
    // The player has control when `load` returns: the loader is running from here on.
    let control = Instant::now();
    let mut camera = built.setup.spawn;
    camera.turn(0.0, -camera.pitch);
    gpu.set_scene(built.world.scene())?;
    gpu.set_planet_radius(f64::from(crate::tool_planet().radius));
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
        for _ in 0..WARM_FRAMES {
            run.gpu.draw_upscaled_timed(&run.camera);
        }
        let shades = COLUMNS.map(|(veil, name)| {
            let (image, stops) = run.shade(veil, options);
            (veil, name, image, stops)
        });
        // The fill is the same for all three: its mask is of the last one's G-buffer.
        let depth = run.gpu.gbuffer().depth;
        let too_coarse = run.gpu.too_coarse();
        let loader = run.world.loader().unwrap_or_default();
        writeln!(
            stats,
            "t = {t} s (frozen at {reached:.2} s after {} frames; {} bricks generated, {} queued, {} waiting)",
            run.frames,
            loader.generated,
            loader.pending,
            run.world.waiting()
        )?;
        let named: Vec<(&str, &Image, f32)> = shades
            .iter()
            .map(|(veil, _, image, stops)| (veil.slug(), image, *stops))
            .collect();
        stats_of(&mut stats, &Masks::of(&depth, &too_coarse), &named)?;
        for (veil, _, image, _) in &shades {
            write_png(&out.join(format!("t{t:02}-{}.png", veil.slug())), image)?;
        }
        rows.push((
            Some(t),
            shades.map(|(_, name, image, _)| labelled(&image, &format!("{name}, t={t}s"))),
        ));
        run.gpu.set_veil(Veil::default());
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
    for _ in 0..WARM_FRAMES {
        run.gpu.draw_upscaled_timed(&run.camera);
    }
    // The last state is shaded three ways too: what of it is still coarse shows each veil's work.
    // The target is the one with no veil, the nearest to the view a complete fill would give.
    let shades = COLUMNS.map(|(veil, name)| {
        let (image, stops) = run.shade(veil, options);
        (veil, name, image, stops)
    });
    let depth = run.gpu.gbuffer().depth;
    let too_coarse = run.gpu.too_coarse();
    writeln!(stats, "settled ({state})")?;
    let named: Vec<(&str, &Image, f32)> = shades
        .iter()
        .map(|(veil, _, image, stops)| (veil.slug(), image, *stops))
        .collect();
    stats_of(&mut stats, &Masks::of(&depth, &too_coarse), &named)?;
    for (veil, _, image, _) in &shades {
        write_png(&out.join(format!("settled-{}.png", veil.slug())), image)?;
    }
    let target = labelled(&shades[0].2, "target: settled, no veil");
    rows.push((
        None,
        shades.map(|(_, name, image, _)| labelled(&image, &format!("{name}, settled"))),
    ));

    let sheet_rows: Vec<Row> = rows
        .into_iter()
        .map(|(t, images)| {
            let mut all = images.to_vec();
            all.push(target.clone());
            let label = t.map_or_else(|| "last".to_string(), |t| format!("t={t}s"));
            Row {
                label: vec![(Tone::Heading, label)],
                image: Some(side_by_side(&all)),
            }
        })
        .collect();
    let title = [
        "#432 the fill veil: Spawn cold start, bearing 128, level, t = seconds of loading after control"
            .to_string(),
        "each row is one frozen fill shaded three ways; A no veil, B as built (haze along the ray), \
         C fades to the sky at the horizon; last column: the last state with no veil"
            .to_string(),
    ];
    let sheet = contact_sheet(&title, &sheet_rows, 120, 2600);
    let path = out.join("board.png");
    write_png(&path, &sheet)?;
    std::fs::write(out.join("stats.txt"), &stats)?;
    eprint!("{stats}");
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_masks_split_the_pixels_by_hit_and_by_levels_too_coarse() {
        // Sky, sharp, veiled, heavily veiled.
        let masks = Masks::of(&[-1.0, 3.0, 3.0, 3.0], &[0, 1, 2, 5]);
        let kept: Vec<Vec<bool>> = masks.masks.iter().map(|(_, m)| m.clone()).collect();
        assert_eq!(kept[0], [true, false, false, false]);
        assert_eq!(kept[1], [false, true, false, false]);
        assert_eq!(kept[2], [false, false, true, true]);
        assert_eq!(kept[3], [false, false, false, true]);
        assert_eq!(masks.histogram[5], 25.0);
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
