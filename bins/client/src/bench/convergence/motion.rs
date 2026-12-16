//! The pinned moving path's temporal-stability (ghosting) score (#399).
//!
//! A still view cannot see what Primary's temporal history does when the camera moves: trails
//! behind moving edges, smearing where the upscaler's history is clamped, noise where a disoccluded
//! pixel has no history. This measure sweeps a short pinned path in a close-object scene (trunks
//! and a low bush 1.5 to 2.5 m from the camera, with sky and far ground behind them) and compares
//! every frame of the moving Primary with the **same camera's settled Primary** (history reset,
//! then `SETTLE_FRAMES` frames of the still camera, exposure set at once). Both images are of the
//! same camera and renderer, so their difference is the temporal error alone, without a per-frame
//! Reference truth: the metric is FLIP (the convergence phase's LDR FLIP), and a gate on it later
//! can hold the mean (or worst) moving frame to a threshold. It is recorded, not gated, until the
//! optimisation pass after the showcase (#399, #342).
//!
//! The scene is synthetic and pinned, not on the 320 km Planet: it is cheap enough for local
//! before/after checks on lavapipe and deterministic, while showing the near-edge-against-far-
//! background motion that ghosted in the 4090 playtest. Before #399's fix the worst frame (10)
//! was FLIP 0.501 on the old shader; with the upscaler's history depth check, fast-motion history
//! shortening and tighter fast-motion clamp it is 0.289 (the summary mean over frames 1.. is
//! 0.173 to 0.153).

use std::error::Error;
use std::fs;
use std::path::Path;

use render::{Camera, Denoise, Image, Offscreen, Resolution};
use serde::Serialize;

use super::Settings;
use super::score::{self, Flip};
use super::views::{self, MotionPath, View};
use crate::bench::path::{CameraPath, Keyframe};
use crate::bench::write_png;

/// The frames of the pinned path, after the warm-up. The first is the still start (the baseline);
/// the rest sweep the camera quickly across the close objects and carry the history.
pub const FRAMES: usize = 12;
/// Frames drawn at the path's first camera before the measured frames, to fill the upscaler's and
/// denoiser's histories and the radiance cache at the start.
pub const WARM_FRAMES: u32 = 16;
/// Frames of the settled same-camera Primary each moving frame is scored against.
pub const SETTLE_FRAMES: u32 = 32;

/// The score of one frame of the path.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MotionFrame {
    pub frame: usize,
    /// The moving camera's position and look target, in Voxels.
    pub camera_position: [f64; 3],
    pub camera_target: [f64; 3],
    /// FLIP of the moving Primary against the same camera's settled Primary: the temporal error
    /// of the moving frame (null without FLIP).
    pub flip_mean: Option<f64>,
    pub flip_p99: Option<f64>,
}

/// The report's `convergence.motion` block: a pinned moving path's ghosting / temporal stability.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MotionReport {
    pub name: &'static str,
    pub what: &'static str,
    /// The scene the path is over.
    pub scene: &'static str,
    pub width: u32,
    pub height: u32,
    /// The path's frames, warm-up and settle frames.
    pub frames: usize,
    pub warm_frames: u32,
    pub settle_frames: u32,
    /// The path's first and last camera positions, in Voxels.
    pub camera_from: [f64; 3],
    pub camera_to: [f64; 3],
    /// The mean and the worst of the moving frames' FLIP means (frames 1.., after the still
    /// start), and the worst p99: null without FLIP.
    pub flip_mean: Option<f64>,
    pub flip_max: Option<f64>,
    pub flip_p99_max: Option<f64>,
    /// The moving frame with the worst `flip_mean` among frames 1.., whose images `files` are.
    pub worst_frame: Option<usize>,
    pub per_frame: Vec<MotionFrame>,
    /// The worst moving frame's image and its settled image, in `convergence/motion/`.
    pub files: Vec<String>,
    /// How to read it (also in docs/agents/benchmarking.md).
    pub method: &'static str,
}

const METHOD: &str = "FLIP (LDR, ppd 67.02) of each moving Primary frame against the same camera's \
    settled Primary (history reset, then 32 frames at that camera): the temporal error alone, with \
    no per-frame Reference truth; the summary is the mean over frames 1.., after the path's still \
    first frame.";

/// The pinned path of the motion measure.
fn path(p: MotionPath) -> CameraPath {
    CameraPath::new(vec![
        Keyframe {
            position: p.from,
            target: p.from_target,
        },
        Keyframe {
            position: p.to,
            target: p.to_target,
        },
    ])
}

fn lerp(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    std::array::from_fn(|i| a[i] * (1.0 - t) + b[i] * t)
}

/// Runs the path on `view`'s scene and writes its report and two images under `out/convergence/motion/`.
pub fn run(view: &View, settings: &Settings, out: &Path) -> Result<MotionReport, Box<dyn Error>> {
    let resolution = Resolution::scaled(settings.size, render::upscale::DEFAULT_SCALE);
    let pixels = (settings.size.0 as usize, settings.size.1 as usize);
    let p = views::motion_path();
    let path = path(p);
    let cameras: Vec<Camera> = (0..FRAMES as u32)
        .map(|f| path.camera_at(f, FRAMES as u32))
        .collect();
    let targets: Vec<[f64; 3]> = (0..FRAMES)
        .map(|f| lerp(p.from_target, p.to_target, f as f64 / (FRAMES - 1) as f64))
        .collect();
    let settle_frames = SETTLE_FRAMES;

    let set_gpu = |gpu: &mut Offscreen| {
        view.light(gpu);
        gpu.set_flat_ambient(false);
        gpu.set_denoise(Denoise::Full);
        gpu.set_shadow_weight(settings.gi.shadow_weight);
        gpu.set_keep_history(true);
    };
    let mut moving_gpu = Offscreen::with_resolution(resolution, &view.scene)?;
    set_gpu(&mut moving_gpu);
    let mut settled_gpu = Offscreen::with_resolution(resolution, &view.scene)?;
    set_gpu(&mut settled_gpu);

    eprintln!(
        "convergence: motion ({FRAMES} frames on {}): warm-up, path, settled frames...",
        view.name
    );
    moving_gpu.reset_accumulation();
    let _ = moving_gpu.render_upscaled_first(&cameras[0]);
    for _ in 1..WARM_FRAMES {
        moving_gpu.draw_upscaled(&cameras[0]);
    }

    let rgb = |image: &Image| score::rgb_of_rgba(&image.rgba);
    let mut per_frame = Vec::new();
    let mut worst: Option<(f64, usize, Image, Image)> = None;
    for (frame, camera) in cameras.iter().enumerate() {
        let moving = moving_gpu.render_upscaled(camera);

        settled_gpu.reset_accumulation();
        let _ = settled_gpu.render_upscaled_first(camera);
        for _ in 1..settle_frames.saturating_sub(1) {
            settled_gpu.draw_upscaled(camera);
        }
        let settled = settled_gpu.render_upscaled(camera);

        let flip: Option<Flip> = if settings.flip {
            let test = rgb(&moving);
            let reference = rgb(&settled);
            Some(score::flip(&reference, &test, pixels)?)
        } else {
            None
        };
        let mean = flip.map(|f| f.mean);
        if settings.flip {
            if frame > 0
                && let Some(m) = mean
                && worst.as_ref().is_none_or(|(w, ..)| m > *w)
            {
                worst = Some((m, frame, moving.clone(), settled.clone()));
            }
        } else {
            worst = Some((0.0, frame, moving.clone(), settled.clone()));
        }
        per_frame.push(MotionFrame {
            frame,
            camera_position: camera.position,
            camera_target: targets[frame],
            flip_mean: mean,
            flip_p99: flip.map(|f| f.p99),
        });
    }
    let moving_frames: Vec<&MotionFrame> = per_frame.iter().skip(1).collect();
    let mean = if settings.flip && !moving_frames.is_empty() {
        Some(
            moving_frames
                .iter()
                .filter_map(|f| f.flip_mean)
                .sum::<f64>()
                / moving_frames.len() as f64,
        )
    } else {
        None
    };
    let max = if settings.flip {
        moving_frames
            .iter()
            .filter_map(|f| f.flip_mean)
            .fold(None, |best: Option<f64>, v| {
                Some(best.map_or(v, |b| b.max(v)))
            })
    } else {
        None
    };
    let p99_max = if settings.flip {
        moving_frames
            .iter()
            .filter_map(|f| f.flip_p99)
            .fold(None, |best: Option<f64>, v| {
                Some(best.map_or(v, |b| b.max(v)))
            })
    } else {
        None
    };

    let folder = out.join(super::FOLDER).join("motion");
    fs::create_dir_all(&folder).map_err(|e| format!("cannot create {}: {e}", folder.display()))?;
    let mut files = Vec::new();
    let worst_frame = worst.as_ref().map(|(_, frame, ..)| *frame);
    if let Some((_, _, moving, settled)) = worst {
        write_png(&folder.join("moving.png"), &moving)?;
        write_png(&folder.join("settled.png"), &settled)?;
        files.push("motion/moving.png".to_string());
        files.push("motion/settled.png".to_string());
    }
    Ok(MotionReport {
        name: "close_object_sweep",
        what: "a fast sweep across close trunks and a low bush 1.5 to 2.5 m from the camera, with \
               sky and far ground behind them",
        scene: view.scene_name,
        width: settings.size.0,
        height: settings.size.1,
        frames: FRAMES,
        warm_frames: WARM_FRAMES,
        settle_frames,
        camera_from: p.from,
        camera_to: p.to,
        flip_mean: mean,
        flip_max: max,
        flip_p99_max: p99_max,
        worst_frame,
        per_frame,
        files,
        method: METHOD,
    })
}

/// The summary for stderr.
pub fn print_summary(report: &MotionReport) {
    let num =
        |v: Option<f64>, digits: usize| v.map_or("n/a".to_string(), |v| format!("{v:.digits$}"));
    eprintln!(
        "convergence, motion {} ({} frames, settle {}): mean FLIP {} (worst {} p99 {}), recorded, not gated",
        report.name,
        report.frames,
        report.settle_frames,
        num(report.flip_mean, 4),
        num(report.flip_max, 4),
        num(report.flip_p99_max, 4),
    );
}
