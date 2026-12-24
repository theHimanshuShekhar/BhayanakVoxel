//! The look-dev diagnosis sweep (#463, #464): `client lookdev --sweep grain|glow|all`.
//!
//! **Grain (#463):** four fixed close views (1-3 m from a surface, midday sun 60 degrees) are drawn
//! at today's game defaults and with one grain-changing switch at a time (shadow rays 2/8/16, GI at
//! one pixel in each 2 x 2 block or one ray per pixel, denoise Full/Temporal/Off, render scale
//! 0.5/1.0). Each variant is drawn still (64 captured frames after 32 warm-up frames) and moving
//! (0.5 m/s sideways, 64 frames at 60 Hz), and its still image is scored with LDR-FLIP against a
//! converged Reference at the output size (`--truth-spp`, default
//! [`crate::bench::convergence::DEFAULT_TRUTH_SPP`]); the Reference is also saved and scored at 1,
//! 16 and 256 samples.
//!
//! **Glow (#464):** the four close views and two wide views (the existing "forest floor" and
//! "meadow" still cameras under hero light B's 8 degree sun) are drawn at today's defaults and with
//! one change at a time: fixed exposure at the baseline's settled stops, fixed exposure EV100 15,
//! flat ambient off and on, albedo x 0.5, GI bounce off (the existing sun-and-sky-only switch),
//! hero tint off, tone Neutral, bloom off. Luminance p5/p50/p95, mean HSV saturation and the
//! shade/sunlit luminance ratio from the sun-weight buffer are written with each image.
//!
//! The close views reuse the recorded look-dev places in `shots.rs`: the still camera is moved
//! along its view direction to the stated distance from its target (for the canyon, whose gaze
//! target is below the ground of its long view, the camera is kept 0.75 m above the Planet's ground
//! and aimed at the ground under that target), and the tree view stands 2 m from the first recorded
//! tree place, looking 1 m up its trunk. Everything is written under `--out`: the PNGs in `grain/`
//! and `glow/`, `sweep.csv`, and the labelled `sweep.html` contact sheet.
//!
//! Nothing here runs unless `--sweep` is given: the default look-dev sheets are unchanged.

use std::error::Error;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use brick_store::VOXELS_PER_METRE as VPM;
use planet_gen::planet::Planet;
use render::lod::Bands;
use render::{Camera, Denoise, Image, Look, Offscreen, Resolution, Stages, Sun, ToneCurve};

use super::run::{Options, place_stamps, ring, settle_frames, still_camera, sun_at, sun_for};
use super::stamps;
use super::{SHOTS, Shot, Stamp};
use crate::bench::caves;
use crate::bench::convergence;
use crate::bench::path::level_camera;
use crate::bench::write_png;

/// Which half (or both) of the diagnosis sweep to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sweep {
    Grain,
    Glow,
    All,
}

impl Sweep {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "grain" => Some(Self::Grain),
            "glow" => Some(Self::Glow),
            "all" => Some(Self::All),
            _ => None,
        }
    }

    fn grain(self) -> bool {
        matches!(self, Self::Grain | Self::All)
    }

    fn glow(self) -> bool {
        matches!(self, Self::Glow | Self::All)
    }
}

/// One close or wide shot of the sweep.
struct View {
    id: &'static str,
    label: &'static str,
    /// Index into [`SHOTS`] whose place and stamps are built.
    base: usize,
    close: bool,
    camera: Camera,
    sun: Sun,
}

/// The grain variants: the baseline and one switch changed at a time from today's game defaults.
struct GrainVariant {
    id: &'static str,
    label: &'static str,
    shadow_rays: u32,
    gi_full_res: bool,
    denoise: Denoise,
    scale: f32,
}

/// Today's game defaults: 2 shadow rays, GI one ray per 2x2 block, denoise Full, scale 0.5.
const GRAIN_VARIANTS: [GrainVariant; 7] = [
    GrainVariant {
        id: "baseline",
        label: "baseline: shadow rays 2, GI 1 ray per 2x2 block, denoise Full, render scale 0.5",
        shadow_rays: render::DEFAULT_SHADOW_RAYS,
        gi_full_res: false,
        denoise: Denoise::Full,
        scale: 0.5,
    },
    GrainVariant {
        id: "shadow-rays-8",
        label: "shadow rays 8 (baseline 2)",
        shadow_rays: 8,
        gi_full_res: false,
        denoise: Denoise::Full,
        scale: 0.5,
    },
    GrainVariant {
        id: "shadow-rays-16",
        label: "shadow rays 16 (baseline 2)",
        shadow_rays: 16,
        gi_full_res: false,
        denoise: Denoise::Full,
        scale: 0.5,
    },
    GrainVariant {
        id: "gi-1-ray-per-pixel",
        label: "GI 1 ray per pixel (baseline 1 ray per 2x2 block)",
        shadow_rays: render::DEFAULT_SHADOW_RAYS,
        gi_full_res: true,
        denoise: Denoise::Full,
        scale: 0.5,
    },
    GrainVariant {
        id: "denoise-temporal",
        label: "denoise Temporal (baseline Full)",
        shadow_rays: render::DEFAULT_SHADOW_RAYS,
        gi_full_res: false,
        denoise: Denoise::Temporal,
        scale: 0.5,
    },
    GrainVariant {
        id: "denoise-off",
        label: "denoise Off (baseline Full)",
        shadow_rays: render::DEFAULT_SHADOW_RAYS,
        gi_full_res: false,
        denoise: Denoise::Off,
        scale: 0.5,
    },
    GrainVariant {
        id: "scale-1.0",
        label: "render scale 1.0 (baseline 0.5)",
        shadow_rays: render::DEFAULT_SHADOW_RAYS,
        gi_full_res: false,
        denoise: Denoise::Full,
        scale: 1.0,
    },
];

/// What a glow variant changes from the baseline (today's look-dev/game defaults).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GlowChange {
    Baseline,
    FixedBaselineStops,
    FixedEv10015,
    FlatAmbientOff,
    FlatAmbientOn,
    AlbedoHalf,
    GiBounceOff,
    HeroTintOff,
    ToneNeutral,
    BloomOff,
}

struct GlowVariant {
    id: &'static str,
    label: &'static str,
    note: &'static str,
    change: GlowChange,
}

const GLOW_VARIANTS: [GlowVariant; 10] = [
    GlowVariant {
        id: "baseline",
        label: "baseline: auto exposure, GI on, flat ambient off, albedo x1, hero tint, AgX, bloom on",
        note: "baseline (game defaults: GI on, flat ambient off, denoise Full)",
        change: GlowChange::Baseline,
    },
    GlowVariant {
        id: "fixed-exposure-baseline-stops",
        label: "fixed exposure at the baseline's settled stops",
        note: "fixed exposure at the baseline's settled stops",
        change: GlowChange::FixedBaselineStops,
    },
    GlowVariant {
        id: "fixed-exposure-ev100-15",
        label: "fixed exposure EV100 15: exposure = 1/(1.2 * 2^15), stops = -(15 + log2(1.2))",
        note: "fixed exposure EV100 15",
        change: GlowChange::FixedEv10015,
    },
    GlowVariant {
        id: "flat-ambient-off",
        label: "flat ambient off (today's look-dev default; same as baseline)",
        note: "flat ambient off (= baseline)",
        change: GlowChange::FlatAmbientOff,
    },
    GlowVariant {
        id: "flat-ambient-on",
        label: "flat ambient on (Offscreen's default; flat 0.25 in place of GI)",
        note: "flat ambient on",
        change: GlowChange::FlatAmbientOn,
    },
    GlowVariant {
        id: "albedo-0.5",
        label: "albedo x0.5 (frame-uniform multiplier in common.wgsl)",
        note: "albedo x0.5",
        change: GlowChange::AlbedoHalf,
    },
    GlowVariant {
        id: "gi-bounce-off",
        label: "GI bounce off (set_sun_and_sky_only: no GI, no emitters)",
        note: "GI bounce off (sun-and-sky-only: also disables emitters; Reference stops past 1st surface)",
        change: GlowChange::GiBounceOff,
    },
    GlowVariant {
        id: "hero-tint-off",
        label: "hero tint off (Look::HERO_B_UNTINTED)",
        note: "hero tint off",
        change: GlowChange::HeroTintOff,
    },
    GlowVariant {
        id: "tone-neutral",
        label: "tone Neutral (baseline AgX-like)",
        note: "tone curve Neutral",
        change: GlowChange::ToneNeutral,
    },
    GlowVariant {
        id: "bloom-off",
        label: "bloom off (baseline bloom on)",
        note: "bloom off",
        change: GlowChange::BloomOff,
    },
];

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let len = a.iter().map(|c| c * c).sum::<f64>().sqrt();
    a.map(|c| c / len)
}

pub(super) fn shot_index(name: &str) -> usize {
    SHOTS
        .iter()
        .position(|s| s.name == name)
        .unwrap_or_else(|| panic!("no shot named {name:?}"))
}

/// The still camera of `shot` moved along its view direction to `metres` from its still target.
pub(super) fn close_camera(shot: &Shot, metres: f64) -> Camera {
    let base = still_camera(shot);
    let target = shot.keys[1].target;
    let dist = sub(target, base.position)
        .iter()
        .map(|c| c * c)
        .sum::<f64>()
        .sqrt();
    let advance = (dist - metres * VPM).max(0.0);
    let forward = base.forward();
    let mut camera = base;
    camera.position = std::array::from_fn(|a| base.position[a] + forward[a] * advance);
    camera
}

/// The close tree view: 2 m from the first recorded Tree place, aimed 1 m up the trunk along the
/// place's face.
fn close_tree_camera(shot: &Shot) -> Camera {
    let place = *shot
        .places
        .iter()
        .find(|p| p.stamp == Stamp::Tree)
        .expect("the forest floor has a recorded tree");
    let base = still_camera(shot);
    let at = place.at.map(f64::from);
    let dir = unit(sub(base.position, at));
    let position = std::array::from_fn(|a| at[a] + dir[a] * (2.0 * VPM));
    let target = std::array::from_fn(|a| at[a] + f64::from(place.face[a]) * 20.0);
    level_camera(position, target)
}

/// The close flat-ground view from the canyon's still camera: 2.5 m before the still target along
/// the view direction, kept at least 0.75 m above the Planet's ground, and aimed at the ground under
/// the still target (the canyon's gaze target is 4 m below its 2 m eye, 2 m underground).
pub(super) fn close_ground_shade_sun(planet: &Planet, shot: &Shot) -> Camera {
    let base = still_camera(shot);
    let target = shot.keys[1].target;
    let forward = base.forward();
    let metres = 2.5;
    let mut position = std::array::from_fn(|a| target[a] - forward[a] * (metres * VPM));
    let up = unit(position);
    let ground = planet.sea_radius() + planet.ground_height(up);
    let min_radius = ground + 0.75 * VPM;
    let radius = position.iter().map(|c| c * c).sum::<f64>().sqrt();
    if radius < min_radius {
        position = up.map(|c| c * min_radius);
    }
    let up_target = unit(target);
    let surface_target =
        up_target.map(|c| c * (planet.sea_radius() + planet.ground_height(up_target)));
    level_camera(position, surface_target)
}

fn make_views(planet: &Planet) -> Vec<View> {
    let cliff = shot_index("sunlit cliff");
    let forest = shot_index("forest floor");
    let canyon = shot_index("canyon with haze");
    let meadow = shot_index("meadow");

    let camera = close_camera(&SHOTS[cliff], 2.0);
    let rock = View {
        id: "close-rock-face",
        label: "rock/cliff face, close at 2.0 m, midday sun 60 deg",
        base: cliff,
        close: true,
        camera,
        sun: sun_at(&camera, 60.0),
    };
    let camera = close_camera(&SHOTS[forest], 2.5);
    let cover = View {
        id: "close-ground-cover",
        label: "ground cover, close at 2.5 m, midday sun 60 deg",
        base: forest,
        close: true,
        camera,
        sun: sun_at(&camera, 60.0),
    };
    let camera = close_tree_camera(&SHOTS[forest]);
    let tree = View {
        id: "close-tree-trunk",
        label: "tree trunk with leaves, 2.0 m from the trunk, midday sun 60 deg",
        base: forest,
        close: true,
        camera,
        sun: sun_at(&camera, 60.0),
    };
    let camera = close_ground_shade_sun(planet, &SHOTS[canyon]);
    let ground = View {
        id: "close-ground-shade-sun",
        label: "flat ground face in shade and sun, close at 2.5 m, midday sun 60 deg",
        base: canyon,
        close: true,
        camera,
        sun: sun_at(&camera, 60.0),
    };
    let camera = still_camera(&SHOTS[forest]);
    let wide_forest = View {
        id: "wide-forest-floor",
        label: "forest floor, wide (existing look-dev still camera, hero light B sun 8 deg)",
        base: forest,
        close: false,
        camera,
        sun: sun_for(&camera),
    };
    let camera = still_camera(&SHOTS[meadow]);
    let wide_meadow = View {
        id: "wide-meadow",
        label: "meadow, wide (existing look-dev still camera, hero light B sun 8 deg)",
        base: meadow,
        close: false,
        camera,
        sun: sun_for(&camera),
    };
    vec![rock, cover, tree, ground, wide_forest, wide_meadow]
}

pub(super) fn build_scene(
    planet: &Planet,
    shot: &Shot,
    options: &Options,
    guard_first: usize,
) -> Result<render::Scene, Box<dyn Error>> {
    let h = options.size.1;
    let d0 = f64::from(h) / (2.0 * 35f64.to_radians().tan()) / f64::from(1u32 << options.d0_shift);
    let site = shot.keys[0].position;
    let mut store = planet.crust_around(site, ring(), crate::RING_LEVELS - 1);
    crate::loader::hold_guard(&mut store, planet, guard_first);
    let written = place_stamps(&mut store, shot);
    let mut scene = crate::planet_scene(&store, site, Bands::with_d0(d0), planet.max_radius())?;
    caves::fill(&mut scene, &mut store, site)?;
    eprintln!(
        "  place ready ({written} stamp Voxels), {} bricks",
        (0..render::lod::LEVELS)
            .map(|l| scene.level_bricks(l))
            .sum::<usize>()
    );
    Ok(scene)
}

pub(super) fn apply_common(gpu: &mut Offscreen, options: &Options, ground_level: f64, sun: Sun) {
    gpu.set_planet_radius(ground_level);
    gpu.pin_cloud_tier_to_machine();
    gpu.set_weather(options.weather);
    gpu.set_water_time(options.water_time);
    gpu.set_water_wind(options.water_wind);
    gpu.pin_water_tier(options.water_tier);
    gpu.set_look(Look::HERO_B);
    gpu.set_stages(Stages::default());
    gpu.set_flat_ambient(false);
    gpu.set_denoise(Denoise::Full);
    gpu.set_sun(sun);
}

pub(super) fn frame_ms(gpu: &Offscreen) -> Option<f64> {
    gpu.timers_supported()
        .then(|| gpu.timings().total().last())
        .flatten()
}

pub(super) fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

fn luma8(r: u8, g: u8, b: u8) -> f64 {
    (0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)) / 255.0
}

/// Mean over the image of the per-pixel temporal standard deviation of displayed luma, from the
/// per-pixel sums and sums of squares over `frames` frames.
fn temporal_grain(sum: &[f64], sumsq: &[f64], frames: u32) -> f64 {
    if sum.is_empty() || frames == 0 {
        return 0.0;
    }
    let n = f64::from(frames);
    let total: f64 = sum
        .iter()
        .zip(sumsq)
        .map(|(&s, &ss)| {
            let mean = s / n;
            (ss / n - mean * mean).max(0.0).sqrt()
        })
        .sum();
    total / sum.len() as f64
}

fn frame_lumas(image: &Image) -> Vec<f64> {
    image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| luma8(px[0], px[1], px[2]))
        .collect()
}

fn accumulate_luma(image: &Image, sum: &mut [f64], sumsq: &mut [f64]) {
    for ((px, s), ss) in image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(sum.iter_mut())
        .zip(sumsq.iter_mut())
    {
        let y = luma8(px[0], px[1], px[2]);
        *s += y;
        *ss += y * y;
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let at = ((p * (sorted.len() - 1) as f64).round() as usize).min(sorted.len() - 1);
    sorted[at]
}

/// Displayed luma percentiles (p5, p50, p95) and mean HSV saturation over the whole image.
pub(super) fn image_lum_sat(image: &Image) -> (f64, f64, f64, f64) {
    let mut lumas = Vec::with_capacity((image.width * image.height) as usize);
    let mut sat = 0.0;
    let mut count = 0usize;
    for px in image.rgba.as_chunks::<4>().0 {
        let (r, g, b) = (
            f64::from(px[0]) / 255.0,
            f64::from(px[1]) / 255.0,
            f64::from(px[2]) / 255.0,
        );
        lumas.push(0.2126 * r + 0.7152 * g + 0.0722 * b);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        if max > 0.0 {
            sat += (max - min) / max;
        }
        count += 1;
    }
    lumas.sort_by(|a, b| a.total_cmp(b));
    let mean_sat = if count > 0 { sat / count as f64 } else { 0.0 };
    (
        percentile(&lumas, 0.05),
        percentile(&lumas, 0.50),
        percentile(&lumas, 0.95),
        mean_sat,
    )
}

/// Mean displayed luma of shade/sunlit surface pixels and their counts. Shadowed is sun weight
/// `w <= 0.02`, sunlit is `w >= 0.2`; sky (G-buffer depth < 0) is skipped, and internal pixels are
/// mapped to output pixels by floor proportional coordinates.
pub(super) fn shade_sunlit_luma(
    image: &Image,
    signals: &[[f32; 4]],
    gbuffer: &render::GBuffer,
) -> (f64, u64, f64, u64) {
    let (out_w, out_h) = (image.width as usize, image.height as usize);
    let (iw, ih) = (gbuffer.width as usize, gbuffer.height as usize);
    if out_w == 0 || out_h == 0 || iw == 0 || ih == 0 {
        return (0.0, 0, 0.0, 0);
    }
    let (mut shade_sum, mut shade_n) = (0.0, 0u64);
    let (mut sun_sum, mut sun_n) = (0.0, 0u64);
    for y in 0..out_h {
        let iy = (y * ih / out_h).min(ih - 1);
        for x in 0..out_w {
            let ix = (x * iw / out_w).min(iw - 1);
            let idx = iy * iw + ix;
            if idx >= gbuffer.depth.len() || idx >= signals.len() || gbuffer.depth[idx] < 0.0 {
                continue;
            }
            let px = (y * out_w + x) * 4;
            if px + 3 >= image.rgba.len() {
                continue;
            }
            let luma = luma8(image.rgba[px], image.rgba[px + 1], image.rgba[px + 2]);
            let w = signals[idx][3];
            if w <= 0.02 {
                shade_sum += luma;
                shade_n += 1;
            } else if w >= 0.2 {
                sun_sum += luma;
                sun_n += 1;
            }
        }
    }
    let shade_mean = if shade_n > 0 {
        shade_sum / shade_n as f64
    } else {
        0.0
    };
    let sun_mean = if sun_n > 0 {
        sun_sum / sun_n as f64
    } else {
        0.0
    };
    (shade_mean, shade_n, sun_mean, sun_n)
}

struct ReferenceCheckpoint {
    spp: u32,
    path: String,
    flip_mean: Option<f64>,
}

struct ReferenceResult {
    truth_spp: u32,
    checkpoints: Vec<ReferenceCheckpoint>,
}

struct GrainViewResult {
    reference: ReferenceResult,
    variants: Vec<GrainVariantResult>,
}

struct GrainVariantResult {
    variant: &'static str,
    label: &'static str,
    still_path: String,
    moving_path: String,
    flip: Option<f64>,
    flip_p99: Option<f64>,
    grain: Option<f64>,
    flicker: Option<f64>,
    gpu_ms: Option<f64>,
    gpu_ms_moving: Option<f64>,
    exposure_stops: Option<f32>,
}

struct GlowViewResult {
    variants: Vec<GlowVariantResult>,
}

struct GlowVariantResult {
    id: &'static str,
    label: &'static str,
    path: String,
    gpu_ms: Option<f64>,
    lum_p5: f64,
    lum_p50: f64,
    lum_p95: f64,
    shade_sun_ratio: Option<f64>,
    saturation: f64,
    exposure_stops: Option<f32>,
    notes: String,
}

fn truth_checkpoints(truth_spp: u32) -> Vec<u32> {
    let mut points: Vec<u32> = [1u32, 16, 256]
        .into_iter()
        .filter(|&spp| spp < truth_spp)
        .collect();
    points.push(truth_spp);
    points.sort_unstable();
    points.dedup();
    points
}

fn render_reference(
    scene: &render::Scene,
    view: &View,
    options: &Options,
    ground_level: f64,
    truth_spp: u32,
) -> Result<(ReferenceResult, Image), Box<dyn Error>> {
    let (w, h) = options.size;
    let mut gpu = Offscreen::with_materials_full_reference(
        Resolution::scaled((w, h), 0.5),
        scene,
        stamps::table(),
    )?;
    apply_common(&mut gpu, options, ground_level, view.sun);
    let points = truth_checkpoints(truth_spp);
    let mut rendered = 0u32;
    let mut images: Vec<(u32, Image)> = Vec::new();
    for &spp in &points {
        while rendered < spp {
            let taken = gpu.reference_batch(&view.camera, spp - rendered);
            if taken == 0 {
                return Err("the Reference took no samples".into());
            }
            rendered += taken;
        }
        let image = gpu.render_reference(&view.camera, 0);
        images.push((spp, image));
    }
    let truth = images
        .iter()
        .find(|(spp, _)| *spp == truth_spp)
        .map(|(_, image)| image.clone())
        .ok_or("the Reference truth was not captured")?;
    let truth_rgb = convergence::score::rgb_of_rgba(&truth.rgba);
    let (pixels_w, pixels_h) = (truth.width as usize, truth.height as usize);
    let dir = format!("grain/{}", view.id);
    std::fs::create_dir_all(options.out.join(&dir))?;
    let mut checkpoints = Vec::new();
    for (spp, image) in images {
        let path = format!("{dir}/reference-{spp}spp.png");
        write_png(&options.out.join(&path), &image)?;
        let flip_mean = if spp == truth_spp {
            Some(0.0)
        } else {
            let test_rgb = convergence::score::rgb_of_rgba(&image.rgba);
            Some(
                convergence::score::flip(&truth_rgb, &test_rgb, (pixels_w, pixels_h))
                    .map_err(|e| format!("FLIP on {} reference at {spp} spp: {e}", view.id))?
                    .mean,
            )
        };
        checkpoints.push(ReferenceCheckpoint {
            spp,
            path,
            flip_mean,
        });
    }
    Ok((
        ReferenceResult {
            truth_spp,
            checkpoints,
        },
        truth,
    ))
}

fn render_grain_view(
    scene: &render::Scene,
    view: &View,
    options: &Options,
    ground_level: f64,
    truth_spp: u32,
) -> Result<GrainViewResult, Box<dyn Error>> {
    let (reference, truth) = render_reference(scene, view, options, ground_level, truth_spp)?;
    let truth_rgb = convergence::score::rgb_of_rgba(&truth.rgba);
    let (size_w, size_h) = (truth.width as usize, truth.height as usize);
    let (w, h) = options.size;
    let warmup = if options.short { 2 } else { 32 };
    let still_frames = if options.short { 4 } else { 64 };
    let moving_frames = if options.short { 4 } else { 64 };
    let dir = format!("grain/{}", view.id);
    std::fs::create_dir_all(options.out.join(&dir))?;
    let mut variants = Vec::new();

    for variant in &GRAIN_VARIANTS {
        let mut gpu = Offscreen::with_materials(
            Resolution::scaled((w, h), variant.scale),
            scene,
            stamps::table(),
        )?;
        apply_common(&mut gpu, options, ground_level, view.sun);
        gpu.set_shadow_rays(variant.shadow_rays);
        gpu.set_gi_full_res(variant.gi_full_res);
        gpu.set_denoise(variant.denoise);
        gpu.set_albedo_scale(1.0);
        gpu.set_fixed_exposure_stops(None);

        // Still: warm up, then capture `still_frames` frames of the fixed camera for the temporal
        // grain and GPU times, keeping the last image for FLIP.
        gpu.reset_accumulation();
        let _ = gpu.render_upscaled_first(&view.camera);
        for _ in 1..warmup {
            let _ = gpu.render_upscaled(&view.camera);
        }
        let pixel_count = (w * h) as usize;
        let mut sum = vec![0.0f64; pixel_count];
        let mut sumsq = vec![0.0f64; pixel_count];
        let mut still_ms = Vec::new();
        let mut still_image = gpu.render_upscaled(&view.camera);
        accumulate_luma(&still_image, &mut sum, &mut sumsq);
        if let Some(ms) = frame_ms(&gpu) {
            still_ms.push(ms);
        }
        for _ in 1..still_frames {
            still_image = gpu.render_upscaled(&view.camera);
            accumulate_luma(&still_image, &mut sum, &mut sumsq);
            if let Some(ms) = frame_ms(&gpu) {
                still_ms.push(ms);
            }
        }
        let grain = temporal_grain(&sum, &sumsq, still_frames);
        let exposure_stops = gpu.exposure_stops(false);
        let still_path = format!("{dir}/{}-still.png", variant.id);
        write_png(&options.out.join(&still_path), &still_image)?;
        let test_rgb = convergence::score::rgb_of_rgba(&still_image.rgba);
        let flip = convergence::score::flip(&truth_rgb, &test_rgb, (size_w, size_h))
            .map_err(|e| format!("FLIP on {} {}: {e}", view.id, variant.id))?;

        // Moving: reset, warm up at the start camera, then 64 frames moving 0.5 m/s sideways.
        gpu.reset_accumulation();
        let _ = gpu.render_upscaled_first(&view.camera);
        for _ in 1..warmup {
            let _ = gpu.render_upscaled(&view.camera);
        }
        let side = view.camera.right();
        let mut previous: Option<Vec<f64>> = None;
        let mut flicker_sum = 0.0;
        let mut flicker_pairs = 0usize;
        let mut moving_ms = Vec::new();
        let mut moving_image = None;
        for i in 0..moving_frames {
            let mut camera = view.camera;
            let offset = 0.5 * (f64::from(i) / 60.0) * VPM;
            camera.position = std::array::from_fn(|a| view.camera.position[a] + side[a] * offset);
            let image = gpu.render_upscaled(&camera);
            if let Some(ms) = frame_ms(&gpu) {
                moving_ms.push(ms);
            }
            let current = frame_lumas(&image);
            if let Some(prev) = &previous {
                let diff: f64 = current
                    .iter()
                    .zip(prev)
                    .map(|(a, b)| (a - b).abs())
                    .sum::<f64>()
                    / pixel_count as f64;
                flicker_sum += diff;
                flicker_pairs += 1;
            }
            previous = Some(current);
            moving_image = Some(image);
        }
        let moving_image = moving_image.ok_or("no moving frame was rendered")?;
        let moving_path = format!("{dir}/{}-moving.png", variant.id);
        write_png(&options.out.join(&moving_path), &moving_image)?;
        let flicker = (flicker_pairs > 0).then(|| flicker_sum / flicker_pairs as f64);

        variants.push(GrainVariantResult {
            variant: variant.id,
            label: variant.label,
            still_path,
            moving_path,
            flip: Some(flip.mean),
            flip_p99: Some(flip.p99),
            grain: Some(grain),
            flicker,
            gpu_ms: mean(&still_ms),
            gpu_ms_moving: mean(&moving_ms),
            exposure_stops,
        });
    }
    Ok(GrainViewResult {
        reference,
        variants,
    })
}

fn glow_metrics(
    image: &Image,
    signals: &[[f32; 4]],
    gbuffer: &render::GBuffer,
) -> (f64, f64, f64, Option<f64>, f64, u64, u64) {
    let (p5, p50, p95, saturation) = image_lum_sat(image);
    let (shade_mean, shade_n, sun_mean, sun_n) = shade_sunlit_luma(image, signals, gbuffer);
    let ratio = (shade_n > 0 && sun_n > 0 && sun_mean > 0.0).then(|| shade_mean / sun_mean);
    (p5, p50, p95, ratio, saturation, shade_n, sun_n)
}

fn render_glow_view(
    scene: &render::Scene,
    view: &View,
    options: &Options,
    ground_level: f64,
) -> Result<GlowViewResult, Box<dyn Error>> {
    let (w, h) = options.size;
    let dir = format!("glow/{}", view.id);
    std::fs::create_dir_all(options.out.join(&dir))?;
    let warmup = settle_frames(options);
    let mut variants = Vec::new();
    let mut baseline_stops: Option<f32> = None;

    for variant in &GLOW_VARIANTS {
        let mut gpu =
            Offscreen::with_materials(Resolution::scaled((w, h), 0.5), scene, stamps::table())?;
        apply_common(&mut gpu, options, ground_level, view.sun);
        match variant.change {
            GlowChange::Baseline => {}
            GlowChange::FixedBaselineStops => {
                let stops = baseline_stops.ok_or(
                    "the baseline exposure stops were not recorded before the fixed variant",
                )?;
                gpu.set_fixed_exposure_stops(Some(stops));
            }
            GlowChange::FixedEv10015 => {
                // exposure = 1 / (1.2 * 2^15) in physical cd/m2, converted to the renderer's
                // U-space (1 U = 7200 cd/m2): exposure_U = 7200 / (1.2 * 2^15), stops =
                // log2(6000) - 15 = -2.4493. The old -(15 + log2(1.2)) applied the cd-space
                // exposure to U-space radiance and was 7200x too dark (black frames).
                gpu.set_fixed_exposure_stops(Some(render::exposure_stops_for_ev100(15.0)));
            }
            GlowChange::FlatAmbientOff => gpu.set_flat_ambient(false),
            GlowChange::FlatAmbientOn => gpu.set_flat_ambient(true),
            GlowChange::AlbedoHalf => gpu.set_albedo_scale(0.5),
            GlowChange::GiBounceOff => gpu.set_sun_and_sky_only(true),
            GlowChange::HeroTintOff => gpu.set_look(Look::HERO_B_UNTINTED),
            GlowChange::ToneNeutral => gpu.set_stages(Stages {
                curve: ToneCurve::Neutral,
                ..Stages::default()
            }),
            GlowChange::BloomOff => gpu.set_stages(Stages {
                bloom: false,
                ..Stages::default()
            }),
        }

        gpu.reset_accumulation();
        let _ = gpu.render_upscaled_first(&view.camera);
        for _ in 1..warmup {
            let _ = gpu.render_upscaled(&view.camera);
        }
        let image = gpu.render_upscaled(&view.camera);
        let gpu_ms = frame_ms(&gpu);
        let exposure_stops = gpu.exposure_stops(false);
        if variant.change == GlowChange::Baseline {
            baseline_stops = exposure_stops;
        }
        let signals = gpu.read_light_signals();
        let gbuffer = gpu.gbuffer();
        let (lum_p5, lum_p50, lum_p95, ratio, saturation, shade_n, sun_n) =
            glow_metrics(&image, &signals, &gbuffer);
        let path = format!("{dir}/{}.png", variant.id);
        write_png(&options.out.join(&path), &image)?;
        variants.push(GlowVariantResult {
            id: variant.id,
            label: variant.label,
            path,
            gpu_ms,
            lum_p5,
            lum_p50,
            lum_p95,
            shade_sun_ratio: ratio,
            saturation,
            exposure_stops,
            notes: format!(
                "{}; shade/sunlit surface pixels {}/{} (w<=0.02 / w>=0.2; sky skipped)",
                variant.note, shade_n, sun_n
            ),
        });
    }
    Ok(GlowViewResult { variants })
}

struct MetricRow {
    set: &'static str,
    kind: &'static str,
    variant: String,
    shot: String,
    flip: Option<f64>,
    grain: Option<f64>,
    flicker: Option<f64>,
    gpu_ms: Option<f64>,
    gpu_ms_moving: Option<f64>,
    lum_p5: Option<f64>,
    lum_p50: Option<f64>,
    lum_p95: Option<f64>,
    shade_sun_ratio: Option<f64>,
    saturation: Option<f64>,
    exposure_stops: Option<f32>,
    notes: String,
}

pub(super) fn num(v: Option<f64>) -> String {
    v.map_or_else(String::new, |v| format!("{v:.6}"))
}

pub(super) fn csv_field(text: &str) -> String {
    if text.chars().any(|c| matches!(c, ',' | '"' | '\n' | '\r')) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

fn csv_of(rows: &[MetricRow]) -> String {
    let mut csv = String::from(
        "set,kind,variant,shot,flip,grain,flicker,gpu_ms,gpu_ms_moving,lum_p5,lum_p50,\
         lum_p95,shade_sun_ratio,saturation,exposure_stops,notes\n",
    );
    for r in rows {
        let fields = [
            r.set.to_string(),
            r.kind.to_string(),
            r.variant.clone(),
            r.shot.clone(),
            num(r.flip),
            num(r.grain),
            num(r.flicker),
            num(r.gpu_ms),
            num(r.gpu_ms_moving),
            num(r.lum_p5),
            num(r.lum_p50),
            num(r.lum_p95),
            num(r.shade_sun_ratio),
            num(r.saturation),
            r.exposure_stops
                .map_or_else(String::new, |s| format!("{s:.4}")),
            r.notes.clone(),
        ];
        let line: Vec<String> = fields.iter().map(|f| csv_field(f)).collect();
        csv.push_str(&line.join(","));
        csv.push('\n');
    }
    csv
}

fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn html_of(
    views: &[View],
    grain: &[Option<GrainViewResult>],
    glow: &[Option<GlowViewResult>],
    options: &Options,
    took: f64,
) -> String {
    let shown_truth_spp = grain
        .iter()
        .flatten()
        .next()
        .map(|r| r.reference.truth_spp)
        .unwrap_or_else(|| options.truth_spp.unwrap_or(convergence::DEFAULT_TRUTH_SPP));
    let checkpoints: Vec<u32> = grain
        .iter()
        .flatten()
        .next()
        .map(|r| r.reference.checkpoints.iter().map(|c| c.spp).collect())
        .unwrap_or_default();
    let checkpoint_list = if checkpoints.is_empty() {
        "none".to_string()
    } else {
        checkpoints
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let (warmup_frames, still_frames, moving_frames) = if options.short {
        (2u32, 4u32, 4u32)
    } else {
        (32, 64, 64)
    };
    let short_note = if options.short {
        " (short smoke run: close-rock-face only, short frame counts)"
    } else {
        ""
    };
    let mut html = String::new();
    html.push_str(
        "<!doctype html><meta charset=utf-8><title>look-dev grain and glow sweep (#463, #464)</title>\
         <style>body{font:14px system-ui;margin:1.5em;background:#16171a;color:#ddd}\
         h1,h2,h3{font-weight:600}p.d{max-width:110ch;color:#bbb}code{color:#9cf}\
         table{border-collapse:collapse}th,td{vertical-align:top;padding:4px 6px;border-top:1px solid #444}\
         th{font-size:12px;font-weight:500;color:#aaa;text-align:left;max-width:260px}\
         td.name{max-width:180px;font-size:12px;color:#aaa;position:sticky;left:0;background:#16171a}\
         td.name b{color:#ddd;font-size:15px}img{display:block;width:220px;height:auto}\
         .pair{display:flex;gap:6px}figure{margin:0}figcaption{font-size:11px;color:#aaa;max-width:240px}\
         .scroll{overflow-x:auto}</style>",
    );
    let (w, h) = options.size;
    let _ = write!(
        html,
        "<h1>Look-dev grain and glow sweep (#463, #464)</h1>\
         <p class=d><b>Diagnostic draft: not to be merged unless asked.</b> Rendered at {w}&times;{h} \
         ({took:.0} s){short_note}. Images, metrics and the full table are in <a href=\"sweep.csv\">sweep.csv</a>.</p>\
         <p class=d><b>Shots.</b> Four close views 1&ndash;3 m from a surface under midday sun at 60&deg;: \
         the rock/cliff face, ground cover and a tree trunk with leaves reuse the recorded look-dev places of \
         <code>shots.rs</code> (<code>sunlit cliff</code> for the rock, <code>forest floor</code> for the \
         ground cover and the tree) by moving the still camera along its view direction to the stated distance from \
         its target; the tree view stands 2 m from the first recorded tree place looking 1 m up its trunk; the \
         flat ground view reuses <code>canyon with haze</code>: it stands 2.5 m before the canyon's still target, \
         kept at least 0.75 m above the Planet's ground and aimed at the ground under that target because the \
         canyon's gaze target lies below its floor. The two wide glow shots are the existing &ldquo;forest \
         floor&rdquo; and &ldquo;meadow&rdquo; still cameras under hero light B&rsquo;s 8&deg; sun.</p>\
         <p class=d><b>Grain (#463).</b> Each variant changes one switch from today&rsquo;s game defaults \
         (shadow rays 2, GI one ray per 2&times;2 block, denoise Full, render scale 0.5). <b>Grain</b> is the mean \
         over displayed pixels of the per-pixel temporal standard deviation of 8-bit sRGB luma \
         (0.2126R+0.7152G+0.0722B / 255) over {still_frames} captured Still frames after {warmup_frames} warm-up frames. <b>Flicker</b> is \
         the mean over displayed pixels of the absolute luma difference between consecutive frames of a {moving_frames}-frame \
         Moving run at 0.5 m/s sideways (60 Hz); it is unreprojected and includes the camera&rsquo;s own motion. \
         <b>FLIP</b> is mean LDR-FLIP (flip-rs, PPD 67.02) of the variant&rsquo;s last Still frame against the \
         converged Reference at {shown_truth_spp} samples; the Reference checkpoints at {checkpoint_list} samples are scored \
         against the same converged truth. <b>GPU ms</b> is the mean of the frame GPU timestamps over the \
         captured frames when the device supports timers, else blank.</p>\
         <p class=d><b>Glow (#464).</b> Each variant changes one thing from the baseline. <b>Luminance p5/p50/p95</b> \
         and <b>saturation</b> are over all displayed pixels (luma as above; HSV saturation (max&minus;min)/max, \
         mean). The <b>shade/sunlit ratio</b> is the mean displayed luma of surface pixels with sun weight \
         w&le;0.02 divided by that of surface pixels with w&ge;0.2, read from the light-signal buffer and G-buffer \
         (sky pixels with depth &lt; 0 skipped), mapping internal to output pixels by floor proportional \
         coordinates. <b>Exposure stops</b> is the display transform&rsquo;s exposure in stops. \
         <b>Flat-ambient finding:</b> <code>Offscreen</code> starts with flat ambient on and denoise off, but \
         every look-dev path that draws the game&rsquo;s frames (<code>run.rs</code>, <code>tour/shoot.rs</code>, \
         <code>haze.rs</code>, and through the tour <code>at.rs</code> and <code>cloud_pairs.rs</code>) explicitly calls \
         <code>set_flat_ambient(false)</code> and <code>set_denoise(Full)</code>, so look-dev frames today use GI, not the flat ambient; \
         the one exception is the GI sheet&rsquo;s deliberate &ldquo;Primary before #54&rdquo; column. The sweep&rsquo;s \
         baseline is therefore flat ambient off, and the <code>flat-ambient-on</code> variant turns the flat-0.25 \
         path on. <b>GI bounce off</b> uses the existing sun-and-sky-only switch, which also disables emitters and \
         stops the Reference past its first surface.</p>",
    );

    if grain.iter().any(Option::is_some) {
        html.push_str("<h2>Grain (#463): close shots, Still and Moving</h2><div class=scroll><table><tr><th>shot</th>");
        for variant in &GRAIN_VARIANTS {
            let _ = write!(html, "<th>{}</th>", html_escape(variant.label));
        }
        html.push_str("</tr>");
        for (view, result) in views.iter().zip(grain) {
            let Some(result) = result else { continue };
            let _ = write!(
                html,
                "<tr><td class=name><b>{}</b><br>{}</td>",
                html_escape(view.id),
                html_escape(view.label)
            );
            for v in &result.variants {
                let _ = write!(
                    html,
                    "<td><div class=pair>\
                     <figure><a href=\"{0}\"><img src=\"{0}\" loading=lazy></a><figcaption>Still</figcaption></figure>\
                     <figure><a href=\"{1}\"><img src=\"{1}\" loading=lazy></a><figcaption>Moving</figcaption></figure>\
                     </div><figcaption>grain {2}<br>flicker {3}<br>FLIP mean {4} (p99 {5})<br>GPU ms {6} / moving {7}<br>exposure {8} stops</figcaption></td>",
                    html_escape(&v.still_path),
                    html_escape(&v.moving_path),
                    num(v.grain),
                    num(v.flicker),
                    num(v.flip),
                    num(v.flip_p99),
                    num(v.gpu_ms),
                    num(v.gpu_ms_moving),
                    v.exposure_stops
                        .map_or_else(|| "n/a".to_string(), |s| format!("{s:.4}")),
                );
            }
            html.push_str("</tr>");
        }
        html.push_str("</table></div><h3>Reference convergence checkpoints</h3><div class=scroll><table><tr><th>shot</th>");
        for spp in &checkpoints {
            let _ = write!(html, "<th>Reference at {spp} spp</th>");
        }
        html.push_str("</tr>");
        for (view, result) in views.iter().zip(grain) {
            let Some(result) = result else { continue };
            let _ = write!(
                html,
                "<tr><td class=name><b>{}</b><br>{}</td>",
                html_escape(view.id),
                html_escape(view.label)
            );
            for checkpoint in &result.reference.checkpoints {
                let _ = write!(
                    html,
                    "<td><figure><a href=\"{0}\"><img src=\"{0}\" loading=lazy></a>\
                     <figcaption>{1} spp; FLIP vs {2} spp: {3}</figcaption></figure></td>",
                    html_escape(&checkpoint.path),
                    checkpoint.spp,
                    result.reference.truth_spp,
                    num(checkpoint.flip_mean),
                );
            }
            html.push_str("</tr>");
        }
        html.push_str("</table></div>");
    }

    if glow.iter().any(Option::is_some) {
        html.push_str(
            "<h2>Glow (#464): close and wide shots</h2><div class=scroll><table><tr><th>shot</th>",
        );
        for variant in &GLOW_VARIANTS {
            let _ = write!(html, "<th>{}</th>", html_escape(variant.label));
        }
        html.push_str("</tr>");
        for (view, result) in views.iter().zip(glow) {
            let Some(result) = result else { continue };
            let _ = write!(
                html,
                "<tr><td class=name><b>{}</b><br>{}</td>",
                html_escape(view.id),
                html_escape(view.label)
            );
            for v in &result.variants {
                let _ = write!(
                    html,
                    "<td><figure><a href=\"{0}\"><img src=\"{0}\" loading=lazy></a>\
                     <figcaption>lum p5/p50/p95 {1} / {2} / {3}<br>shade/sunlit {4}<br>saturation {5}<br>\
                     exposure {6} stops; GPU {7} ms<br>{8}</figcaption></figure></td>",
                    html_escape(&v.path),
                    num(Some(v.lum_p5)),
                    num(Some(v.lum_p50)),
                    num(Some(v.lum_p95)),
                    num(v.shade_sun_ratio),
                    num(Some(v.saturation)),
                    v.exposure_stops
                        .map_or_else(|| "n/a".to_string(), |s| format!("{s:.4}")),
                    num(v.gpu_ms),
                    html_escape(&v.notes),
                );
            }
            html.push_str("</tr>");
        }
        html.push_str("</table></div>");
    }
    html
}

/// Renders the sweep, writes its images, `sweep.csv` and `sweep.html`, and returns the sheet's path.
pub fn run(options: &Options, sweep: Sweep) -> Result<PathBuf, Box<dyn Error>> {
    let began = Instant::now();
    std::fs::create_dir_all(&options.out)?;
    let ground_level = f64::from(crate::tool_planet().radius);
    eprintln!("making the 320 km world map (about 25 s)...");
    let planet = crate::planet_of(crate::world_map().0);
    let guard_first = crate::loader::GUARD_FIRST;
    let mut views = make_views(&planet);
    if options.short {
        // Smoke cut: one close shot for both sweeps, short frame counts and a small truth.
        views.retain(|v| v.id == "close-rock-face");
    }
    if !options.only.is_empty() {
        views.retain(|v| {
            options
                .only
                .iter()
                .any(|o| v.id.contains(o.as_str()) || v.label.contains(o.as_str()))
        });
    }
    let want_grain = sweep.grain();
    let want_glow = sweep.glow();
    if want_grain && !want_glow {
        // The grain sweep is the close shots only.
        views.retain(|v| v.close);
    }
    if views.is_empty() {
        return Err(format!("no sweep shot has {:?} in its name", options.only).into());
    }
    if want_grain && !views.iter().any(|v| v.close) {
        return Err("the grain sweep needs at least one close shot".into());
    }
    let truth_spp = {
        let base = options.truth_spp.unwrap_or(convergence::DEFAULT_TRUTH_SPP);
        if options.short { base.min(4) } else { base }
    };
    let mut grain_results: Vec<Option<GrainViewResult>> = views.iter().map(|_| None).collect();
    let mut glow_results: Vec<Option<GlowViewResult>> = views.iter().map(|_| None).collect();
    let mut bases: Vec<usize> = views.iter().map(|v| v.base).collect();
    bases.sort_unstable();
    bases.dedup();
    for base in bases {
        let shot = &SHOTS[base];
        eprintln!("[{}] {}: building the place", base, shot.name);
        let scene = build_scene(&planet, shot, options, guard_first)?;
        for (index, view) in views.iter().enumerate() {
            if view.base != base {
                continue;
            }
            if want_grain && view.close {
                eprintln!("grain {}", view.id);
                let result = render_grain_view(&scene, view, options, ground_level, truth_spp)?;
                grain_results[index] = Some(result);
            }
            if want_glow {
                eprintln!("glow {}", view.id);
                let result = render_glow_view(&scene, view, options, ground_level)?;
                glow_results[index] = Some(result);
            }
        }
    }

    // Assemble the metric rows in view order.
    let (warmup_frames, still_frames, moving_frames) = if options.short {
        (2u32, 4u32, 4u32)
    } else {
        (32, 64, 64)
    };
    let mut rows = Vec::new();
    for (index, view) in views.iter().enumerate() {
        if let Some(result) = &grain_results[index] {
            for checkpoint in &result.reference.checkpoints {
                rows.push(MetricRow {
                    set: "grain",
                    kind: "reference",
                    variant: format!("reference-{}spp", checkpoint.spp),
                    shot: view.id.to_string(),
                    flip: checkpoint.flip_mean,
                    grain: None,
                    flicker: None,
                    gpu_ms: None,
                    gpu_ms_moving: None,
                    lum_p5: None,
                    lum_p50: None,
                    lum_p95: None,
                    shade_sun_ratio: None,
                    saturation: None,
                    exposure_stops: None,
                    notes: if checkpoint.spp == result.reference.truth_spp {
                        format!(
                            "converged Reference truth ({} spp, output size)",
                            result.reference.truth_spp
                        )
                    } else {
                        format!(
                            "Reference checkpoint at {} spp; FLIP vs {} spp",
                            checkpoint.spp, result.reference.truth_spp
                        )
                    },
                });
            }
            for v in &result.variants {
                rows.push(MetricRow {
                    set: "grain",
                    kind: "still+moving",
                    variant: v.variant.to_string(),
                    shot: view.id.to_string(),
                    flip: v.flip,
                    grain: v.grain,
                    flicker: v.flicker,
                    gpu_ms: v.gpu_ms,
                    gpu_ms_moving: v.gpu_ms_moving,
                    lum_p5: None,
                    lum_p50: None,
                    lum_p95: None,
                    shade_sun_ratio: None,
                    saturation: None,
                    exposure_stops: v.exposure_stops,
                    notes: format!(
                        "{}; flip_p99={}; still {still_frames} frames after {warmup_frames} warm-up; moving 0.5 m/s sideways {moving_frames} frames at 60 Hz, unreprojected",
                        v.label,
                        v.flip_p99
                            .map_or_else(String::new, |x| format!("{x:.6}"))
                    ),
                });
            }
        }
        if let Some(result) = &glow_results[index] {
            for v in &result.variants {
                rows.push(MetricRow {
                    set: "glow",
                    kind: "glow",
                    variant: v.id.to_string(),
                    shot: view.id.to_string(),
                    flip: None,
                    grain: None,
                    flicker: None,
                    gpu_ms: v.gpu_ms,
                    gpu_ms_moving: None,
                    lum_p5: Some(v.lum_p5),
                    lum_p50: Some(v.lum_p50),
                    lum_p95: Some(v.lum_p95),
                    shade_sun_ratio: v.shade_sun_ratio,
                    saturation: Some(v.saturation),
                    exposure_stops: v.exposure_stops,
                    notes: format!("{}; {}", v.label, v.notes),
                });
            }
        }
    }
    let csv_path = options.out.join("sweep.csv");
    std::fs::write(&csv_path, csv_of(&rows))?;
    let took = began.elapsed().as_secs_f64();
    let html_path = options.out.join("sweep.html");
    std::fs::write(
        &html_path,
        html_of(&views, &grain_results, &glow_results, options, took),
    )?;
    eprintln!(
        "wrote {} and {} ({:.0} s)",
        html_path.display(),
        csv_path.display(),
        took
    );
    Ok(html_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_sweep_options_parse_and_the_default_is_unchanged() {
        use super::super::run::parse;
        let o = parse(args(&["--out", "d"])).unwrap();
        assert_eq!(o.sweep, None);
        assert_eq!(o.truth_spp, None);
        let o = parse(args(&[
            "--out",
            "d",
            "--sweep",
            "grain",
            "--truth-spp",
            "8",
        ]))
        .unwrap();
        assert_eq!(o.sweep, Some(Sweep::Grain));
        assert_eq!(o.truth_spp, Some(8));
        let o = parse(args(&["--out", "d", "--sweep", "glow"])).unwrap();
        assert_eq!(o.sweep, Some(Sweep::Glow));
        let o = parse(args(&["--out", "d", "--sweep", "all"])).unwrap();
        assert_eq!(o.sweep, Some(Sweep::All));
        assert!(parse(args(&["--out", "d", "--sweep", "bogus"])).is_err());
        assert!(parse(args(&["--out", "d", "--truth-spp", "8"])).is_err());
        assert!(
            parse(args(&[
                "--out",
                "d",
                "--sweep",
                "grain",
                "--truth-spp",
                "0"
            ]))
            .is_err()
        );
        assert!(
            parse(args(&["--out", "d", "--sweep", "grain", "--tour"])).is_err(),
            "--sweep is a sheet of its own"
        );
    }

    #[test]
    fn the_grain_variants_change_one_switch_at_a_time_from_the_game_defaults() {
        let base = &GRAIN_VARIANTS[0];
        assert_eq!(base.id, "baseline");
        assert_eq!(base.shadow_rays, render::DEFAULT_SHADOW_RAYS);
        assert!(!base.gi_full_res);
        assert_eq!(base.denoise, Denoise::Full);
        assert_eq!(base.scale, 0.5);
        let ids: Vec<&str> = GRAIN_VARIANTS.iter().map(|v| v.id).collect();
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len());
        for v in &GRAIN_VARIANTS[1..] {
            let changes = usize::from(v.shadow_rays != base.shadow_rays)
                + usize::from(v.gi_full_res != base.gi_full_res)
                + usize::from(v.denoise != base.denoise)
                + usize::from(v.scale != base.scale);
            assert_eq!(changes, 1, "{} changes more than one switch", v.id);
        }
    }

    #[test]
    fn the_glow_variants_are_the_baseline_and_nine_changes() {
        assert_eq!(GLOW_VARIANTS.len(), 10);
        assert_eq!(GLOW_VARIANTS[0].change, GlowChange::Baseline);
        let ids: Vec<&str> = GLOW_VARIANTS.iter().map(|v| v.id).collect();
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len());
        let changes: Vec<GlowChange> = GLOW_VARIANTS[1..].iter().map(|v| v.change).collect();
        for want in [
            GlowChange::FixedBaselineStops,
            GlowChange::FixedEv10015,
            GlowChange::FlatAmbientOff,
            GlowChange::FlatAmbientOn,
            GlowChange::AlbedoHalf,
            GlowChange::GiBounceOff,
            GlowChange::HeroTintOff,
            GlowChange::ToneNeutral,
            GlowChange::BloomOff,
        ] {
            assert!(changes.contains(&want), "missing {want:?}");
        }
    }

    #[test]
    fn reference_checkpoints_keep_the_ladder_below_the_truth() {
        assert_eq!(truth_checkpoints(1024), [1, 16, 256, 1024]);
        assert_eq!(truth_checkpoints(8192), [1, 16, 256, 8192]);
        assert_eq!(truth_checkpoints(256), [1, 16, 256]);
        assert_eq!(truth_checkpoints(4), [1, 4]);
        assert_eq!(truth_checkpoints(1), [1]);
    }

    #[test]
    fn the_metrics_are_luma_saturation_and_an_exact_percentile() {
        // 2 x 2 image: black, white, red, green.
        let image = Image {
            width: 2,
            height: 2,
            rgba: vec![
                0, 0, 0, 255, 255, 255, 255, 255, 255, 0, 0, 255, 0, 255, 0, 255,
            ],
        };
        let (p5, p50, p95, sat) = image_lum_sat(&image);
        // Lumas: 0, 1, 0.2126, 0.7152, sorted: 0, 0.2126, 0.7152, 1.
        assert!((p5 - 0.0).abs() < 1e-12);
        assert!((p50 - 0.2126).abs() < 1e-3 || (p50 - 0.7152).abs() < 1e-3);
        assert!((p95 - 1.0).abs() < 1e-12);
        // Saturations: black 0, white 0, red 1, green 1 -> mean 0.5.
        assert!((sat - 0.5).abs() < 1e-12);
    }

    #[test]
    fn temporal_grain_is_the_mean_temporal_standard_deviation() {
        // One pixel alternating 0 and 1 over two frames: sum 1, sumsq 1, mean 0.5, std 0.5.
        let grain = temporal_grain(&[1.0], &[1.0], 2);
        assert!((grain - 0.5).abs() < 1e-12);
        // Two pixels, one constant and one alternating: mean of 0 and 0.5.
        let grain = temporal_grain(&[2.0, 1.0], &[2.0, 1.0], 2);
        assert!((grain - 0.25).abs() < 1e-12);
    }

    #[test]
    fn shade_and_sunlit_means_come_from_the_sun_weight_and_skip_sky() {
        let image = Image {
            width: 2,
            height: 1,
            rgba: vec![10, 10, 10, 255, 40, 40, 40, 255],
        };
        let signals = [[0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let gbuffer = render::GBuffer {
            width: 2,
            height: 1,
            depth: vec![10.0, 10.0],
            normal: vec![[0.0; 3]; 2],
            albedo: vec![0; 8],
        };
        let (shade, shade_n, sun, sun_n) = shade_sunlit_luma(&image, &signals, &gbuffer);
        assert_eq!((shade_n, sun_n), (1, 1));
        assert!(shade < sun);
        // A sky pixel (negative depth) is ignored even with a sun weight.
        let sky = render::GBuffer {
            depth: vec![-1.0, 10.0],
            ..gbuffer.clone()
        };
        let (_, shade_n, _, sun_n) = shade_sunlit_luma(&image, &signals, &sky);
        assert_eq!((shade_n, sun_n), (0, 1));
    }

    #[test]
    fn the_close_camera_is_the_requested_distance_from_the_still_target() {
        let shot = &SHOTS[shot_index("sunlit cliff")];
        let base = still_camera(shot);
        let target = shot.keys[1].target;
        let camera = close_camera(shot, 2.0);
        let dist = sub(target, camera.position)
            .iter()
            .map(|c| c * c)
            .sum::<f64>()
            .sqrt();
        assert!((dist - 2.0 * VPM).abs() < 1e-6, "distance {dist}");
        assert!(
            dist < sub(target, base.position)
                .iter()
                .map(|c| c * c)
                .sum::<f64>()
                .sqrt()
        );
    }

    #[test]
    fn the_tree_camera_stands_two_metres_from_the_first_tree() {
        let shot = &SHOTS[shot_index("forest floor")];
        let place = *shot.places.iter().find(|p| p.stamp == Stamp::Tree).unwrap();
        let camera = close_tree_camera(shot);
        let at = place.at.map(f64::from);
        let dist = sub(camera.position, at)
            .iter()
            .map(|c| c * c)
            .sum::<f64>()
            .sqrt();
        assert!((dist - 2.0 * VPM).abs() < 1e-9, "distance {dist}");
    }

    #[test]
    fn csv_fields_with_commas_are_quoted() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("a\"b"), "\"a\"\"b\"");
        let rows = vec![MetricRow {
            set: "glow",
            kind: "glow",
            variant: "v".into(),
            shot: "s".into(),
            flip: None,
            grain: None,
            flicker: None,
            gpu_ms: Some(1.5),
            gpu_ms_moving: None,
            lum_p5: Some(0.1),
            lum_p50: None,
            lum_p95: None,
            shade_sun_ratio: None,
            saturation: None,
            exposure_stops: Some(-2.5),
            notes: "a b".into(),
        }];
        let csv = csv_of(&rows);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0],
            "set,kind,variant,shot,flip,grain,flicker,gpu_ms,gpu_ms_moving,lum_p5,lum_p50,lum_p95,shade_sun_ratio,saturation,exposure_stops,notes"
        );
        let cells: Vec<&str> = lines[1].split(',').collect();
        assert_eq!(cells.len(), 16, "{lines:?}");
        assert_eq!(cells[7], "1.500000");
        assert_eq!(cells[9], "0.100000");
        assert_eq!(cells[14], "-2.5000");
        assert_eq!(cells[15], "a b");
    }

    #[test]
    fn the_fixed_ev100_15_variant_exposes_in_physical_u_space_not_cd_space() {
        // Old: -(15 + log2(1.2)) = -15.263 (1475x too dark). New: log2(7200 / (1.2 * 2^15))
        // = -2.4493, so the noon sunlit white 4.87 U is about 0.89 and an 18% card about 0.16.
        let fixed = render::exposure_stops_for_ev100(15.0);
        let old = -(15.0f32 + 1.2f32.log2());
        assert!((fixed - (-2.449_254)).abs() < 1e-4, "{fixed}");
        assert!(fixed - old > 12.8);
        assert!((4.87 * fixed.exp2() - 0.891_7).abs() < 0.005);
        assert!((0.18 * 4.87 * fixed.exp2() - 0.160_5).abs() < 0.005);
    }
}
