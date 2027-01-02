//! The close shots' scores (#489, #470): what the game's image of a still close view has that the
//! Reference does not, what it has lost, and how much a slow walk flickers. `client lookdev --shots
//! lookdev-close.toml --scores` draws each shot at the game's render scale and writes `scores.md`
//! and `scores.json` beside the images.
//!
//! - **blotches**: the low-frequency part (Gaussian 6 to 48 px at 720p) of the lightness error
//!   against the Reference, its root mean square in CIELAB L*. A global bias is taken out, so it is
//!   the patches, not the brightness.
//! - **lost texture**: of the Reference's fine detail (under 3 px at 720p), the share the image no
//!   longer has: one minus the slope of the image's detail against the Reference's. 0 keeps it all.
//! - **speckle**: the fine detail of the image that does not follow the Reference's, its root mean
//!   square in L*: grain the denoiser left, and the per-Voxel noise of a face.
//! - **FLIP**: the mean and 99th percentile against the Reference.
//! - **flicker**: a slow walk forward ([`STEP_VOXELS`] a frame); the FLIP of each moving frame
//!   against the same camera's settled image (#399), its mean and worst.
//!
//! All scores are lower-better. The CPU work is split in fixed pieces, so it does not depend on the
//! threads.

use std::error::Error;

use render::{Camera, Image, Offscreen};
use serde::Serialize;

use crate::bench::convergence::score;

/// Frames of the walk, after [`WARM_FRAMES`] at its start.
pub const WALK_FRAMES: usize = 12;
/// Frames drawn at the walk's start before the measured frames.
const WARM_FRAMES: u32 = 16;
/// Frames of the settled image each moving frame is scored against.
const SETTLE_FRAMES: u32 = 32;
/// Frames of the still view, as a window shows a view that has stopped.
const STILL_FRAMES: u32 = 128;
/// Voxels (5 cm) the walk moves a frame: 0.5 is 1.5 m/s at 60 frames a second.
pub const STEP_VOXELS: f64 = 0.5;

/// A shot's scores. See the module's doc.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Scores {
    pub name: String,
    pub blotches: f64,
    pub lost_texture: f64,
    pub speckle: f64,
    pub flip: f64,
    pub flip_p99: f64,
    pub flicker: f64,
    pub flicker_max: f64,
    /// GPU milliseconds of the still frames' `gi` and `denoise` passes and of the whole frame, on
    /// the machine as it was (other work shares it): compare only within one run.
    pub gi_ms: Option<f64>,
    pub denoise_ms: Option<f64>,
    pub frame_ms: Option<f64>,
}

/// The images a shot's scores were taken from.
pub struct Images {
    pub primary: Image,
    pub reference: Image,
    /// The worst moving frame of the walk and the same camera's settled image.
    pub walk: Image,
    pub walk_settled: Image,
}

/// CIELAB L* (0 to 100) of each pixel of an sRGB image.
pub fn lightness(image: &Image) -> Vec<f32> {
    let linear: Vec<f32> = (0..=255u8)
        .map(|c| render::srgb_decode(f32::from(c) / 255.0))
        .collect();
    let mut out = vec![0.0; (image.width * image.height) as usize];
    machine::par_fill(&mut out, 1 << 14, machine::bulk_threads(), |i| {
        let p = &image.rgba[4 * i..4 * i + 3];
        let y = 0.2126 * linear[usize::from(p[0])]
            + 0.7152 * linear[usize::from(p[1])]
            + 0.0722 * linear[usize::from(p[2])];
        if y > 216.0 / 24389.0 {
            116.0 * y.cbrt() - 16.0
        } else {
            y * (24389.0 / 27.0)
        }
    });
    out
}

/// One box blur of radius `r` along the rows of an image `w` wide, the edge pixels repeated.
fn box_rows(v: &[f32], w: usize, r: usize) -> Vec<f32> {
    let mut out = vec![0.0; v.len()];
    machine::par_chunks(&mut out, 16 * w, machine::bulk_threads(), |from, chunk| {
        for (k, row) in chunk.chunks_mut(w).enumerate() {
            let src = &v[from + k * w..from + k * w + w];
            let at = |x: isize| f64::from(src[x.clamp(0, w as isize - 1) as usize]);
            let r = r as isize;
            let mut sum: f64 = (-r..=r).map(at).sum();
            for (x, o) in row.iter_mut().enumerate() {
                *o = (sum / (2 * r + 1) as f64) as f32;
                let x = x as isize;
                sum += at(x + r + 1) - at(x - r);
            }
        }
    });
    out
}

fn transpose(v: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![0.0; v.len()];
    machine::par_fill(&mut out, 1 << 14, machine::bulk_threads(), |i| {
        // `out` is h wide and w high.
        let (x, y) = (i / h, i % h);
        v[y * w + x]
    });
    out
}

/// The radius of each of three box blurs that together are about a Gaussian of `sigma`, one pixel
/// at the least: a radius of 0, which a small image's scale would ask for, blurs nothing.
fn box_radius(sigma: f64) -> usize {
    ((((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round() as usize).max(1)
}

/// About a Gaussian blur of `sigma` pixels: three box blurs each way.
pub fn blur(v: &[f32], w: usize, h: usize, sigma: f64) -> Vec<f32> {
    let r = box_radius(sigma);
    let rows = |v: Vec<f32>, w: usize| (0..3).fold(v, |v, _| box_rows(&v, w, r));
    let across = rows(v.to_vec(), w);
    let down = rows(transpose(&across, w, h), h);
    transpose(&down, h, w)
}

/// Gaussian sigmas of the scores, in pixels of a 720-line image.
const BLOTCH_FINE: f64 = 6.0;
const BLOTCH_WIDE: f64 = 48.0;
const DETAIL: f64 = 3.0;

/// The `blotches`, `lost_texture` and `speckle` of `image` against `reference`, both lightness of
/// `w` by `h` pixels.
pub fn error_scores(image: &[f32], reference: &[f32], w: usize, h: usize) -> (f64, f64, f64) {
    assert_eq!(image.len(), reference.len());
    let s = h as f64 / 720.0;
    let difference: Vec<f32> = image.iter().zip(reference).map(|(a, b)| a - b).collect();
    let fine = blur(&difference, w, h, BLOTCH_FINE * s);
    let wide = blur(&difference, w, h, BLOTCH_WIDE * s);
    let n = image.len() as f64;
    let blotches = (fine
        .iter()
        .zip(&wide)
        .map(|(a, b)| f64::from(a - b).powi(2))
        .sum::<f64>()
        / n)
        .sqrt();
    let detail = |v: &[f32]| -> Vec<f32> {
        let low = blur(v, w, h, DETAIL * s);
        v.iter().zip(low).map(|(a, b)| a - b).collect()
    };
    let (i, r) = (detail(image), detail(reference));
    let (mut cov, mut var) = (0.0, 0.0);
    for (&a, &b) in i.iter().zip(&r) {
        cov += f64::from(a) * f64::from(b);
        var += f64::from(b) * f64::from(b);
    }
    let kept = if var > 0.0 { cov / var } else { 1.0 };
    let speckle = (i
        .iter()
        .zip(&r)
        .map(|(&a, &b)| (f64::from(a) - kept * f64::from(b)).powi(2))
        .sum::<f64>()
        / n)
        .sqrt();
    (blotches, (1.0 - kept).max(0.0), speckle)
}

/// The view from `camera` after `frames` frames that have not moved, with the exposure where it
/// settles: as `run::still_settled` has it, it is set at once after a first run of frames and the
/// histories start over.
fn settle(gpu: &mut Offscreen, camera: &Camera, frames: u32) -> Image {
    gpu.reset_accumulation();
    for _ in 1..frames {
        gpu.draw_upscaled(camera);
    }
    gpu.render_upscaled_first(camera);
    gpu.reset_accumulation();
    for _ in 1..frames {
        gpu.draw_upscaled(camera);
    }
    gpu.render_upscaled(camera)
}

/// What gives a shot its Reference: the picture of that many samples from that camera.
pub type Reference<'a> =
    dyn FnMut(&mut Offscreen, &Camera, u32) -> Result<Image, Box<dyn Error>> + 'a;

/// Draws the shot `name` on `gpu` and scores it: the still view at `walk[0]`, the walk along
/// `walk`'s other cameras, and the Reference of `spp` samples at `walk[0]`, which `reference` gives.
pub fn shot(
    gpu: &mut Offscreen,
    name: &str,
    walk: &[Camera],
    spp: u32,
    reference: &mut Reference<'_>,
) -> Result<(Scores, Images), Box<dyn Error>> {
    let still = walk.first().ok_or("a walk has a start")?;
    let primary = settle(gpu, still, STILL_FRAMES);
    let time = |name: &str| gpu.timings().pass(name).and_then(|p| p.times.average());
    let (gi_ms, denoise_ms) = (time("gi"), time("denoise"));
    let frame_ms = gpu.timings().total().average();

    let _ = settle(gpu, still, WARM_FRAMES);
    let moving: Vec<Image> = walk[1..].iter().map(|c| gpu.render_upscaled(c)).collect();

    let size = (primary.width as usize, primary.height as usize);
    let rgb = |image: &Image| score::rgb_of_rgba(&image.rgba);
    let mut flicker = Vec::new();
    let mut worst: Option<(f64, Image, Image)> = None;
    for (camera, moving) in walk[1..].iter().zip(moving) {
        let settled = settle(gpu, camera, SETTLE_FRAMES);
        let mean = score::flip(&rgb(&settled), &rgb(&moving), size)?.mean;
        flicker.push(mean);
        if worst.as_ref().is_none_or(|(w, ..)| mean > *w) {
            worst = Some((mean, moving, settled));
        }
    }
    let (flicker_max, walk_image, walk_settled) = worst.ok_or("a walk moves")?;

    let reference = reference(gpu, still, spp)?;
    if (reference.width, reference.height) != (primary.width, primary.height) {
        return Err("the Reference is not of the image's size".into());
    }
    let flip = score::flip(&rgb(&reference), &rgb(&primary), size)?;
    let (blotches, lost_texture, speckle) =
        error_scores(&lightness(&primary), &lightness(&reference), size.0, size.1);
    let scores = Scores {
        name: name.into(),
        blotches,
        lost_texture,
        speckle,
        flip: flip.mean,
        flip_p99: flip.p99,
        flicker: flicker.iter().sum::<f64>() / flicker.len() as f64,
        flicker_max,
        gi_ms,
        denoise_ms,
        frame_ms,
    };
    Ok((
        scores,
        Images {
            primary,
            reference,
            walk: walk_image,
            walk_settled,
        },
    ))
}

/// The scores as a Markdown table.
pub fn table(scores: &[Scores]) -> String {
    let ms = |v: Option<f64>| v.map_or("-".into(), |v| format!("{v:.2}"));
    let mut text = String::from(
        "| shot | blotches | lost texture | speckle | FLIP | FLIP p99 | flicker | flicker max | gi ms | denoise ms | frame ms |\n\
         |---|---|---|---|---|---|---|---|---|---|---|\n",
    );
    for s in scores {
        text += &format!(
            "| {} | {:.3} | {:.3} | {:.3} | {:.4} | {:.3} | {:.4} | {:.4} | {} | {} | {} |\n",
            s.name,
            s.blotches,
            s.lost_texture,
            s.speckle,
            s.flip,
            s.flip_p99,
            s.flicker,
            s.flicker_max,
            ms(s.gi_ms),
            ms(s.denoise_ms),
            ms(s.frame_ms),
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A textured image: columns that alternate, on a ramp.
    fn textured(w: usize, h: usize) -> Vec<f32> {
        (0..w * h)
            .map(|i| {
                let x = i % w;
                40.0 + 0.1 * x as f32 + if (x / 2).is_multiple_of(2) { 4.0 } else { -4.0 }
            })
            .collect()
    }

    #[test]
    fn the_same_image_scores_nothing() {
        let v = textured(256, 144);
        let (blotches, lost, speckle) = error_scores(&v, &v, 256, 144);
        assert!(blotches < 1e-6 && lost < 1e-6 && speckle < 1e-4);
    }

    #[test]
    fn a_blurred_image_has_lost_its_texture_and_nothing_else() {
        let (w, h) = (256, 144);
        let v = textured(w, h);
        let smeared = blur(&v, w, h, 4.0);
        let (blotches, lost, speckle) = error_scores(&smeared, &v, w, h);
        assert!(lost > 0.8, "{lost}");
        assert!(blotches < 0.5 && speckle < 0.5, "{blotches} {speckle}");
    }

    #[test]
    fn a_patch_is_a_blotch_and_a_bias_is_not() {
        let (w, h) = (640, 720);
        let v = vec![50.0; w * h];
        let brighter = vec![55.0; w * h];
        assert!(error_scores(&brighter, &v, w, h).0 < 1e-3);
        let patchy: Vec<f32> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                if (x / 40 + y / 40).is_multiple_of(2) {
                    55.0
                } else {
                    45.0
                }
            })
            .collect();
        let (blotches, _, _) = error_scores(&patchy, &v, w, h);
        assert!(blotches > 2.0, "{blotches}");
    }

    #[test]
    fn noise_is_speckle_and_not_lost_texture() {
        let (w, h) = (256, 144);
        let v = textured(w, h);
        // A fixed pseudo-random sign per pixel.
        let noisy: Vec<f32> = v
            .iter()
            .enumerate()
            .map(|(i, &x)| {
                x + if (i as u32).wrapping_mul(2_654_435_761) >> 31 == 0 {
                    3.0
                } else {
                    -3.0
                }
            })
            .collect();
        let (_, lost, speckle) = error_scores(&noisy, &v, w, h);
        assert!(lost < 0.1, "{lost}");
        assert!(speckle > 2.0, "{speckle}");
    }

    #[test]
    fn a_blur_keeps_a_flat_image_and_its_mean() {
        let v = vec![7.0; 100 * 60];
        assert!(
            blur(&v, 100, 60, 9.0)
                .iter()
                .all(|&x| (x - 7.0).abs() < 1e-5)
        );
    }
}
