//! The look sheet (#469, throwaway prototype): `client lookdev --look-sheet`.
//!
//! Six look-dev-only variants are drawn over seven views at three sun elevations (noon 60 deg,
//! golden 6 deg, dusk -2 deg):
//!
//! - **A "today"**: the shipped defaults (hero light B, today's albedos, 0.12 rad sun, auto
//!   exposure, AgX, bloom added at 0.05).
//! - **B "research chain"**: the research air (`Atmosphere::RESEARCH_B`, Earth Rayleigh and one
//!   thin `mie_g = 0.77` haze, white 4.87 U sun), the proposed real-world albedos of research #466
//!   as a look-dev-only table override, a 0.03 rad sun, the light-driven EV100 with a +-1 stop
//!   pixel trim, bloom mixed at 0.03, AgX, the Punchy-like CDL (power 1.2, saturation 1.2),
//!   Photon's output grade (teal +0.10, S-curve gain 1.05) and a 0.05 vignette.
//! - **B-albedo-today**: B with today's albedos.
//! - **B-sun-0.12**: B with the 0.12 rad sun.
//! - **C "Lottes punch"**: B with Photon's Lottes curve (`a 1.5`, `d 0.91`, `hdr_max 8`,
//!   `mid_in 0.26`, `mid_out 0.32`, per channel) in place of AgX + CDL, then the same
//!   `grade_out` and vignette, then the sRGB encode that Photon's framebuffer applies (Lottes and
//!   `grade_out` are in linear display space; the renderer's shown image is display-encoded).
//! - **D "warm haze kept"**: B plus today's 1 km tinted haze layer at 50% strength (and the hero
//!   sky tint halfway to identity), no night floor (`Atmosphere::RESEARCH_D`).
//!
//! Each view and time also has two converged Reference views at `--truth-spp` (default 256,
//! clamped to 4 with `--short`): `reference-A` under A's light (hero light B, today's albedos,
//! 0.12 rad sun) through the game's default display chain, and `reference-B` under B's light
//! (research air, real albedos, 0.03 rad sun) through B's look-dev chain (light EV100 + trim,
//! bloom mix, AgX + CDL + grade_out + vignette). A is scored by FLIP against `reference-A`; B,
//! B-albedo-today, B-sun-0.12, C and D against `reference-B`.
//!
//! Output in `--out`: Primary stills (32 warm-up + 64 captured frames; 2 + 4 with `--short`) at
//! `looksheet/<time>/<view>/<variant>.png`, the two references as `reference-A.png` and
//! `reference-B.png`, `looksheet.csv` with one row per frame (variants and the two references),
//! and a self-contained `looksheet.html` viewer whose optional board panel loads `board.js`
//! (`window.BOARD = {noon:[...], golden:[...], dusk:[...], forest:[...], cliff:[...], far:[...],
//! clouds:[...]}`); no board images or `board.js` are written or committed by this prototype.
//!
//! Only `--look-sheet` runs this; the default look-dev paths and the game are unchanged.

use std::error::Error;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use materials::MaterialTable;
use planet_gen::planet::Planet;
use render::atmosphere::{Atmosphere, TableId, haze_luminance, sky_horizontal_illuminance_over_pi};
use render::{Camera, Image, Look, LookChain, LookDev, Offscreen, Resolution, Sun};

use super::SHOTS;
use super::run::{Options, still_camera, sun_at_with_radius};
use super::stamps;
use super::sweep::{
    apply_common, build_scene, close_camera, close_ground_shade_sun, csv_field, frame_ms,
    image_lum_sat, mean, num, shade_sunlit_luma, shot_index,
};
use crate::bench::convergence;
use crate::bench::write_png;

/// The look sheet's output subfolder.
const LOOKSHEET_DIR: &str = "looksheet";
/// The sun elevations of the sheet, in degrees.
const NOON_ELEVATION: f64 = 60.0;
const GOLDEN_ELEVATION: f64 = 6.0;
const DUSK_ELEVATION: f64 = -2.0;
/// Frames a still Primary has: 32 warm-up + 64 captured (2 + 4 with `--short`).
const WARMUP_FRAMES: u32 = 32;
const CAPTURED_FRAMES: u32 = 64;
const SHORT_WARMUP_FRAMES: u32 = 2;
const SHORT_CAPTURED_FRAMES: u32 = 4;
/// Samples of each Reference at `--truth-spp` by default.
const DEFAULT_TRUTH_SPP: u32 = 256;
/// The short smoke run's cap on `--truth-spp`.
const SHORT_TRUTH_SPP: u32 = 4;

/// One sun elevation of the sheet.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TimeDef {
    id: &'static str,
    label: &'static str,
    elevation: f64,
}

const TIMES: [TimeDef; 3] = [
    TimeDef {
        id: "noon",
        label: "Noon (60°)",
        elevation: NOON_ELEVATION,
    },
    TimeDef {
        id: "golden",
        label: "Golden (6°)",
        elevation: GOLDEN_ELEVATION,
    },
    TimeDef {
        id: "dusk",
        label: "Dusk (−2°)",
        elevation: DUSK_ELEVATION,
    },
];

/// How a variant's display chain is set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VariantChain {
    /// A: the game's stages and auto-exposure, no look-dev override.
    Today,
    /// B family and D: light EV100 + trim, bloom mix, AgX + CDL + grade_out + vignette.
    AgxCdl,
    /// C: light EV100 + trim, bloom mix, Lottes + grade_out + vignette.
    Lottes,
}

/// One look variant of the sheet.
#[derive(Clone, Copy, Debug)]
struct VariantDef {
    id: &'static str,
    label: &'static str,
    kind: &'static str,
    notes: &'static str,
    look: Look,
    real_albedos: bool,
    sun_radius: f32,
    chain: VariantChain,
}

impl VariantDef {
    /// Whether the variant's same-light Reference is B (true) or A (false).
    fn uses_reference_b(&self) -> bool {
        self.chain != VariantChain::Today
    }

    /// The look-dev display override of the variant for a light EV100 (`None` for A).
    fn look_dev(&self, ev100: Option<f32>) -> Option<LookDev> {
        match self.chain {
            VariantChain::Today => None,
            VariantChain::AgxCdl => Some(LookDev {
                light_ev100: ev100,
                bloom_mix: true,
                chain: LookChain::AgxCdl,
            }),
            VariantChain::Lottes => Some(LookDev {
                light_ev100: ev100,
                bloom_mix: true,
                chain: LookChain::Lottes,
            }),
        }
    }
}

const VARIANTS: [VariantDef; 6] = [
    VariantDef {
        id: "A",
        label: "A (today)",
        kind: "variant",
        notes: "hero light B, today's albedos, sun 0.12 rad; game defaults: auto exposure, AgX, bloom +0.05",
        look: Look::HERO_B,
        real_albedos: false,
        sun_radius: 0.12,
        chain: VariantChain::Today,
    },
    VariantDef {
        id: "B",
        label: "B (research chain)",
        kind: "variant",
        notes: "research air, real albedos, sun 0.03 rad; light EV100 +-1 trim, bloom mix 0.03, AgX+CDL(1.2/1.2)+grade_out+vignette",
        look: Look::RESEARCH_B,
        real_albedos: true,
        sun_radius: 0.03,
        chain: VariantChain::AgxCdl,
    },
    VariantDef {
        id: "B-albedo-today",
        label: "B (albedo: today)",
        kind: "variant",
        notes: "B with today's albedos",
        look: Look::RESEARCH_B,
        real_albedos: false,
        sun_radius: 0.03,
        chain: VariantChain::AgxCdl,
    },
    VariantDef {
        id: "B-sun-0.12",
        label: "B (sun 0.12 rad)",
        kind: "variant",
        notes: "B with the 0.12 rad sun disc",
        look: Look::RESEARCH_B,
        real_albedos: true,
        sun_radius: 0.12,
        chain: VariantChain::AgxCdl,
    },
    VariantDef {
        id: "C",
        label: "C (Lottes punch)",
        kind: "variant",
        notes: "B with Photon's Lottes curve (a 1.5, d 0.91, hdr_max 8, 0.26->0.32) in place of AgX+CDL; grade_out, vignette, then sRGB encode",
        look: Look::RESEARCH_B,
        real_albedos: true,
        sun_radius: 0.03,
        chain: VariantChain::Lottes,
    },
    VariantDef {
        id: "D",
        label: "D (warm haze kept)",
        kind: "variant",
        notes: "B with today's 1 km tinted haze at 50% strength and the hero sky tint halfway to identity",
        look: Look::RESEARCH_D,
        real_albedos: true,
        sun_radius: 0.03,
        chain: VariantChain::AgxCdl,
    },
];

const REFERENCE_A_ID: &str = "reference-A";
const REFERENCE_B_ID: &str = "reference-B";
const REFERENCE_A_LABEL: &str = "Reference A (today's light and chain)";
const REFERENCE_B_LABEL: &str = "Reference B (research light and chain)";

/// One view of the sheet: its still camera and the shot place whose scene it uses.
struct LookView {
    id: &'static str,
    label: &'static str,
    /// Index into [`SHOTS`] whose place and stamps are built.
    base: usize,
    camera: Camera,
}

fn make_views(planet: &Planet) -> Vec<LookView> {
    let forest = shot_index("forest floor");
    let cliff = shot_index("sunlit cliff");
    let meadow = shot_index("meadow");
    let canyon = shot_index("canyon with haze");
    let pullout = shot_index("pull-out to the Planet");

    let wide = |id, label, base| {
        let camera = still_camera(&SHOTS[base]);
        LookView {
            id,
            label,
            base,
            camera,
        }
    };
    let close_rock = close_camera(&SHOTS[cliff], 2.0);
    let close_ground = close_ground_shade_sun(planet, &SHOTS[canyon]);
    vec![
        wide("forest-floor", "Forest floor", forest),
        wide("sunlit-cliff", "Sunlit cliff", cliff),
        wide("meadow", "Meadow", meadow),
        wide("canyon-with-haze", "Canyon with haze", canyon),
        wide("pull-out-to-the-planet", "Pull-out to the Planet", pullout),
        LookView {
            id: "close-rock-face",
            label: "Close rock face (2.0 m)",
            base: cliff,
            camera: close_rock,
        },
        LookView {
            id: "close-ground-shade-sun",
            label: "Close ground, shade and sun (2.5 m)",
            base: canyon,
            camera: close_ground,
        },
    ]
}

/// The board category of a view at a time (#469): at golden and dusk every view uses that category;
/// at noon the forest floor is "forest", the sunlit cliff "cliff", the canyon and the pull-out
/// "far", and the meadow and both close views "noon".
fn board_category(time: &str, view: &str) -> &'static str {
    if time == "golden" {
        return "golden";
    }
    if time == "dusk" {
        return "dusk";
    }
    match view {
        "forest-floor" => "forest",
        "sunlit-cliff" => "cliff",
        "canyon-with-haze" | "pull-out-to-the-planet" => "far",
        _ => "noon",
    }
}

/// One row of `looksheet.csv` and one entry of the viewer's data.
#[derive(Clone, Debug)]
struct SheetRow {
    time: &'static str,
    view: &'static str,
    variant: &'static str,
    kind: &'static str,
    label: &'static str,
    ev100: Option<f64>,
    exposure_stops: Option<f32>,
    lum_p5: f64,
    lum_p50: f64,
    lum_p95: f64,
    saturation: f64,
    shade_sunlit_ratio: Option<f64>,
    gpu_ms: Option<f64>,
    flip: Option<f64>,
    notes: &'static str,
}

fn csv_of(rows: &[SheetRow]) -> String {
    let mut csv = String::from(
        "time,view,variant,kind,label,ev100,exposure_stops,lum_p5,lum_p50,lum_p95,saturation,\
         shade_sunlit_ratio,gpu_ms,flip,notes\n",
    );
    for r in rows {
        let fields = [
            r.time.to_string(),
            r.view.to_string(),
            r.variant.to_string(),
            r.kind.to_string(),
            r.label.to_string(),
            r.ev100.map_or_else(String::new, |v| format!("{v:.4}")),
            r.exposure_stops
                .map_or_else(String::new, |s| format!("{s:.4}")),
            num(Some(r.lum_p5)),
            num(Some(r.lum_p50)),
            num(Some(r.lum_p95)),
            num(Some(r.saturation)),
            num(r.shade_sunlit_ratio),
            num(r.gpu_ms),
            num(r.flip),
            r.notes.to_string(),
        ];
        let line: Vec<String> = fields.iter().map(|f| csv_field(f)).collect();
        csv.push_str(&line.join(","));
        csv.push('\n');
    }
    csv
}

fn ratio_of(shade_mean: f64, shade_n: u64, sun_mean: f64, sun_n: u64) -> Option<f64> {
    (shade_n > 0 && sun_n > 0 && sun_mean > 0.0).then(|| shade_mean / sun_mean)
}

fn shade_ratio(image: &Image, signals: &[[f32; 4]], gbuffer: &render::GBuffer) -> Option<f64> {
    let (shade, shade_n, sun, sun_n) = shade_sunlit_luma(image, signals, gbuffer);
    ratio_of(shade, shade_n, sun, sun_n)
}

/// The light-driven EV100 (after +0.5 EV compensation and the [-1, 15.6] clamp) from a Primary
/// frame's `SunFreeSkyClear` table and the research air's sun on the ground.
fn ev100_from_probe(rows: &[[f32; 3]], camera: &Camera, sun: &Sun) -> f32 {
    let sky = sky_horizontal_illuminance_over_pi(rows);
    let sky_luma = haze_luminance(sky);
    let direction = sun.direction();
    let up = camera.horizon_up;
    let mu_s = (f64::from(direction[0]) * up[0]
        + f64::from(direction[1]) * up[1]
        + f64::from(direction[2]) * up[2]) as f32;
    let mu_s = mu_s.clamp(-1.0, 1.0);
    let sun_light = Atmosphere::RESEARCH_B.sun_light_on_ground(mu_s);
    let sun_luma = haze_luminance(sun_light);
    render::compensate_ev100(render::ev100_from_light(sun_luma, sky_luma, mu_s))
}

/// The reference chain of a variant: the same look, sun and albedos, in the Reference path tracer
/// at the output size, with `truth_spp` samples.
struct ReferenceStill {
    image: Image,
    exposure_stops: Option<f32>,
    gpu_ms: Option<f64>,
}

fn accumulate_reference(
    gpu: &mut Offscreen,
    camera: &Camera,
    truth_spp: u32,
) -> Result<Option<f64>, Box<dyn Error>> {
    let mut rendered = 0u32;
    let mut ms = Vec::new();
    while rendered < truth_spp {
        let taken = gpu.reference_batch(camera, truth_spp - rendered);
        if taken == 0 {
            return Err("the Reference took no samples".into());
        }
        rendered += taken;
        if let Some(x) = frame_ms(gpu) {
            ms.push(x);
        }
    }
    Ok(mean(&ms))
}

fn render_reference_a(
    scene: &render::Scene,
    camera: &Camera,
    sun: &Sun,
    options: &Options,
    ground_level: f64,
    truth_spp: u32,
) -> Result<ReferenceStill, Box<dyn Error>> {
    let mut gpu = Offscreen::with_materials_full_reference(
        Resolution::scaled(options.size, 0.5),
        scene,
        stamps::table(),
    )?;
    apply_common(&mut gpu, options, ground_level, *sun);
    gpu.set_look(Look::HERO_B);
    gpu.set_look_dev(None);
    gpu.set_fixed_exposure_stops(None);
    gpu.reset_accumulation();
    let gpu_ms = accumulate_reference(&mut gpu, camera, truth_spp)?;
    let exposure_stops = gpu.exposure_stops(true);
    let image = gpu.render_reference(camera, 0);
    Ok(ReferenceStill {
        image,
        exposure_stops,
        gpu_ms,
    })
}

/// Renders Reference B and returns it with the clamped light EV100 it used: one Primary frame
/// fills the atmosphere's sun-free sky table for the EV100, then the Reference accumulates with the
/// B look-dev chain.
fn render_reference_b(
    scene: &render::Scene,
    camera: &Camera,
    sun: &Sun,
    options: &Options,
    ground_level: f64,
    real: &MaterialTable,
    truth_spp: u32,
) -> Result<(ReferenceStill, f32), Box<dyn Error>> {
    let mut gpu = Offscreen::with_materials_full_reference(
        Resolution::scaled(options.size, 0.5),
        scene,
        real,
    )?;
    apply_common(&mut gpu, options, ground_level, *sun);
    gpu.set_look(Look::RESEARCH_B);
    gpu.set_look_dev(None);
    gpu.set_fixed_exposure_stops(None);
    gpu.reset_accumulation();
    let _ = gpu.render_upscaled_first(camera);
    let rows = gpu.read_atmosphere_table(TableId::SunFreeSkyClear);
    let ev100 = ev100_from_probe(&rows, camera, sun);
    gpu.set_look_dev(Some(B_LOOK_DEV.with_ev100(ev100)));
    gpu.reset_accumulation();
    let gpu_ms = accumulate_reference(&mut gpu, camera, truth_spp)?;
    let exposure_stops = gpu.exposure_stops(true);
    let image = gpu.render_reference(camera, 0);
    Ok((
        ReferenceStill {
            image,
            exposure_stops,
            gpu_ms,
        },
        ev100,
    ))
}

/// The look-dev display settings the B family uses; `ev100` is filled after the atmosphere probe.
struct BLookDev {
    chain: LookChain,
}

impl BLookDev {
    fn with_ev100(&self, ev100: f32) -> LookDev {
        LookDev {
            light_ev100: Some(ev100),
            bloom_mix: true,
            chain: self.chain,
        }
    }
}

const B_LOOK_DEV: BLookDev = BLookDev {
    chain: LookChain::AgxCdl,
};

struct VariantFrame {
    row: SheetRow,
    image: Image,
    /// The Primary light signals and G-buffer, which are also the masks for the Reference's
    /// shade/sunlit ratio (the geometry and the sun's azimuth and elevation are the same, only the
    /// variant's light and display chain differ).
    signals: Vec<[f32; 4]>,
    gbuffer: render::GBuffer,
}

/// The settings every view and time of a sheet run shares.
struct SheetCtx<'a> {
    options: &'a Options,
    ground_level: f64,
    real: &'a MaterialTable,
    truth_spp: u32,
    warmup: u32,
    captured: u32,
}

fn render_variant(
    scene: &render::Scene,
    view: &LookView,
    time: &TimeDef,
    def: &VariantDef,
    ev100: f32,
    ctx: &SheetCtx,
) -> Result<VariantFrame, Box<dyn Error>> {
    let options = ctx.options;
    let (w, h) = options.size;
    let camera = view.camera;
    let sun = sun_at_with_radius(&camera, time.elevation, def.sun_radius);
    let table = if def.real_albedos {
        ctx.real
    } else {
        stamps::table()
    };
    let mut gpu = Offscreen::with_materials(Resolution::scaled((w, h), 0.5), scene, table)?;
    apply_common(&mut gpu, options, ctx.ground_level, sun);
    gpu.set_look(def.look);
    gpu.set_look_dev(def.look_dev(Some(ev100)));
    gpu.set_fixed_exposure_stops(None);
    gpu.set_albedo_scale(1.0);
    gpu.reset_accumulation();
    let _ = gpu.render_upscaled_first(&camera);
    for _ in 1..ctx.warmup {
        let _ = gpu.render_upscaled(&camera);
    }
    let mut ms = Vec::new();
    let mut image = gpu.render_upscaled(&camera);
    if let Some(x) = frame_ms(&gpu) {
        ms.push(x);
    }
    for _ in 1..ctx.captured {
        image = gpu.render_upscaled(&camera);
        if let Some(x) = frame_ms(&gpu) {
            ms.push(x);
        }
    }
    let exposure_stops = gpu.exposure_stops(false);
    let signals = gpu.read_light_signals();
    let gbuffer = gpu.gbuffer();
    let (p5, p50, p95, saturation) = image_lum_sat(&image);
    let shade_sunlit_ratio = shade_ratio(&image, &signals, &gbuffer);
    let gpu_ms = mean(&ms);
    let row = SheetRow {
        time: time.id,
        view: view.id,
        variant: def.id,
        kind: def.kind,
        label: def.label,
        ev100: def.uses_reference_b().then_some(f64::from(ev100)),
        exposure_stops,
        lum_p5: p5,
        lum_p50: p50,
        lum_p95: p95,
        saturation,
        shade_sunlit_ratio,
        gpu_ms,
        flip: None,
        notes: def.notes,
    };
    Ok(VariantFrame {
        row,
        image,
        signals,
        gbuffer,
    })
}

fn render_view_time(
    scene: &render::Scene,
    view: &LookView,
    time: &TimeDef,
    ctx: &SheetCtx,
) -> Result<Vec<SheetRow>, Box<dyn Error>> {
    let options = ctx.options;
    let (w, h) = options.size;
    let camera = view.camera;
    let dir = format!("{LOOKSHEET_DIR}/{}/{}", time.id, view.id);
    std::fs::create_dir_all(options.out.join(&dir))?;

    // Reference A: A's light, today's albedos and the game's own display chain.
    let sun_a = sun_at_with_radius(&camera, time.elevation, VARIANTS[0].sun_radius);
    let ref_a = render_reference_a(
        scene,
        &camera,
        &sun_a,
        options,
        ctx.ground_level,
        ctx.truth_spp,
    )?;
    let (ra_p5, ra_p50, ra_p95, ra_sat) = image_lum_sat(&ref_a.image);
    write_png(
        &options.out.join(&dir).join("reference-A.png"),
        &ref_a.image,
    )?;
    let ref_a_rgb = convergence::score::rgb_of_rgba(&ref_a.image.rgba);

    // Reference B: B's light, real albedos and B's look-dev chain.
    let sun_b = sun_at_with_radius(&camera, time.elevation, VARIANTS[1].sun_radius);
    let (ref_b, ev100) = render_reference_b(
        scene,
        &camera,
        &sun_b,
        options,
        ctx.ground_level,
        ctx.real,
        ctx.truth_spp,
    )?;
    let (rb_p5, rb_p50, rb_p95, rb_sat) = image_lum_sat(&ref_b.image);
    write_png(
        &options.out.join(&dir).join("reference-B.png"),
        &ref_b.image,
    )?;
    let ref_b_rgb = convergence::score::rgb_of_rgba(&ref_b.image.rgba);

    let mut variant_rows = Vec::with_capacity(VARIANTS.len());
    let mut ref_a_ratio = None;
    let mut ref_b_ratio = None;
    for def in &VARIANTS {
        let mut frame = render_variant(scene, view, time, def, ev100, ctx)?;
        let png_path = format!("{dir}/{}.png", def.id);
        write_png(&options.out.join(&png_path), &frame.image)?;
        let test_rgb = convergence::score::rgb_of_rgba(&frame.image.rgba);
        let reference_rgb = if def.uses_reference_b() {
            &ref_b_rgb
        } else {
            &ref_a_rgb
        };
        let flip = convergence::score::flip(reference_rgb, &test_rgb, (w as usize, h as usize))
            .map_err(|e| format!("FLIP on {} {} {}: {e}", time.id, view.id, def.id))?;
        frame.row.flip = Some(flip.mean);
        if def.id == VARIANTS[0].id {
            ref_a_ratio = shade_ratio(&ref_a.image, &frame.signals, &frame.gbuffer);
        } else if def.id == VARIANTS[1].id {
            ref_b_ratio = shade_ratio(&ref_b.image, &frame.signals, &frame.gbuffer);
        }
        variant_rows.push(frame.row);
    }
    variant_rows.push(SheetRow {
        time: time.id,
        view: view.id,
        variant: REFERENCE_A_ID,
        kind: "reference",
        label: REFERENCE_A_LABEL,
        ev100: None,
        exposure_stops: ref_a.exposure_stops,
        lum_p5: ra_p5,
        lum_p50: ra_p50,
        lum_p95: ra_p95,
        saturation: ra_sat,
        shade_sunlit_ratio: ref_a_ratio,
        gpu_ms: ref_a.gpu_ms,
        flip: None,
        notes: "HERO_B light, today's albedos, sun 0.12 rad; game defaults: auto exposure, AgX, bloom +0.05; shade/sunlit masks from variant A Primary",
    });
    variant_rows.push(SheetRow {
        time: time.id,
        view: view.id,
        variant: REFERENCE_B_ID,
        kind: "reference",
        label: REFERENCE_B_LABEL,
        ev100: Some(f64::from(ev100)),
        exposure_stops: ref_b.exposure_stops,
        lum_p5: rb_p5,
        lum_p50: rb_p50,
        lum_p95: rb_p95,
        saturation: rb_sat,
        shade_sunlit_ratio: ref_b_ratio,
        gpu_ms: ref_b.gpu_ms,
        flip: None,
        notes: "RESEARCH_B light, real albedos, sun 0.03 rad; light EV100 +-1 trim, bloom mix 0.03, AgX+CDL+grade_out+vignette; shade/sunlit masks from variant B Primary",
    });
    Ok(variant_rows)
}

fn js_string(text: &str) -> String {
    let mut s = String::from("\"");
    for ch in text.chars() {
        match ch {
            '\\' => s.push_str("\\\\"),
            '"' => s.push_str("\\\""),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '<' => s.push_str("\\u003c"),
            _ => s.push(ch),
        }
    }
    s.push('"');
    s
}

fn json_num(v: Option<f64>) -> String {
    match v.filter(|x| x.is_finite()) {
        Some(x) => format!("{x:.6}"),
        None => "null".to_string(),
    }
}

fn html_of(
    views: &[(&'static str, &'static str)],
    rows: &[SheetRow],
    options: &Options,
    took: f64,
    truth_spp: u32,
) -> String {
    let mut times_js = String::from("[");
    for (i, t) in TIMES.iter().enumerate() {
        if i > 0 {
            times_js.push(',');
        }
        let _ = write!(
            times_js,
            "{{\"id\":{},\"label\":{}}}",
            js_string(t.id),
            js_string(t.label)
        );
    }
    times_js.push(']');
    let mut views_js = String::from("[");
    for (i, (id, label)) in views.iter().enumerate() {
        if i > 0 {
            views_js.push(',');
        }
        let _ = write!(
            views_js,
            "{{\"id\":{},\"label\":{}}}",
            js_string(id),
            js_string(label)
        );
    }
    views_js.push(']');
    let mut variants_js = String::from("[");
    for (i, v) in VARIANTS.iter().enumerate() {
        if i > 0 {
            variants_js.push(',');
        }
        let _ = write!(
            variants_js,
            "{{\"id\":{},\"label\":{}}}",
            js_string(v.id),
            js_string(v.label)
        );
    }
    variants_js.push(']');
    let mut data_js = String::from("{");
    for (i, r) in rows.iter().enumerate() {
        if i > 0 {
            data_js.push(',');
        }
        let key = format!("{}|{}|{}", r.time, r.view, r.variant);
        let path = format!("{LOOKSHEET_DIR}/{}/{}/{}.png", r.time, r.view, r.variant);
        let _ = write!(
            data_js,
            "{}:{{\"label\":{},\"kind\":{},\"ev100\":{},\"exposure_stops\":{},\"lum_p5\":{},\
             \"lum_p50\":{},\"lum_p95\":{},\"saturation\":{},\"shade_sunlit_ratio\":{},\
             \"gpu_ms\":{},\"flip\":{},\"path\":{}}}",
            js_string(&key),
            js_string(r.label),
            js_string(r.kind),
            json_num(r.ev100),
            json_num(r.exposure_stops.map(f64::from)),
            json_num(Some(r.lum_p5)),
            json_num(Some(r.lum_p50)),
            json_num(Some(r.lum_p95)),
            json_num(Some(r.saturation)),
            json_num(r.shade_sunlit_ratio),
            json_num(r.gpu_ms),
            json_num(r.flip),
            js_string(&path),
        );
    }
    data_js.push('}');
    let mut view_cat_js = String::from("{");
    for (i, (id, _)) in views.iter().enumerate() {
        if i > 0 {
            view_cat_js.push(',');
        }
        let _ = write!(
            view_cat_js,
            "{}:{}",
            js_string(id),
            js_string(board_category("noon", id))
        );
    }
    view_cat_js.push('}');

    let (w, h) = options.size;
    let short_note = if options.short {
        " · short smoke run: close-rock-face only, 2 warm-up + 4 captured frames, truth SPP capped at 4"
    } else {
        ""
    };
    let mut html = String::new();
    html.push_str(
        "<!doctype html><html lang=en><head><meta charset=utf-8>\
         <meta name=viewport content=\"width=device-width,initial-scale=1\">\
         <title>The look sheet (#469) — prototype</title>\
         <style>\
         :root{color-scheme:dark}\
         *{box-sizing:border-box}\
         body{margin:0;padding:18px 18px 96px;background:#141519;color:#e6e7ea;font:14px/1.45 system-ui,-apple-system,Segoe UI,Roboto,sans-serif}\
         h1{font-size:21px;font-weight:650;margin:0 0 6px}\
         h1 span{font-size:12px;font-weight:500;color:#f0b35a;border:1px solid #6b4e22;border-radius:999px;padding:1px 7px;margin-left:6px;vertical-align:2px}\
         h2{font-size:15px;font-weight:600;margin:16px 0 6px}\
         p.d{max-width:150ch;color:#b9bdc6;margin:4px 0}\
         .controls{display:flex;flex-wrap:wrap;gap:14px 22px;margin:12px 0 10px;align-items:flex-start}\
         .group{display:flex;gap:8px;align-items:center;flex-wrap:wrap}\
         .gl{font-size:11px;text-transform:uppercase;letter-spacing:.08em;color:#8b919e}\
         .buttons{display:flex;gap:5px;flex-wrap:wrap}\
         button{font:inherit;font-size:12.5px;color:#dfe2e8;background:#23262d;border:1px solid #353a44;border-radius:7px;padding:5px 9px;cursor:pointer}\
         button:hover{background:#2c313a;border-color:#4a515e}\
         button.active{background:#e6e7ea;color:#15161a;border-color:#e6e7ea;font-weight:600}\
         main{display:flex;flex-direction:column;gap:10px;align-items:stretch}\
         #stage{display:flex;flex-direction:column;align-items:center;gap:8px}\
         #frame-title{font-size:14px;color:#cfd3da}\
         #main{display:block;max-width:100%;max-height:72vh;width:auto;height:auto;background:#000;border-radius:4px;border:1px solid #2a2d34}\
         #readout{display:flex;flex-wrap:wrap;gap:4px 18px;justify-content:center;max-width:1200px;font-size:12.5px;padding:2px 4px}\
         .metric{display:flex;flex-direction:column;align-items:flex-start;min-width:88px}\
         .metric span{font-size:10.5px;text-transform:uppercase;letter-spacing:.05em;color:#8b919e}\
         .metric b{font-weight:600;color:#f0f2f5;font-variant-numeric:tabular-nums}\
         #refs{display:flex;gap:14px;justify-content:center;flex-wrap:wrap;max-width:1200px}\
         #refs figure{margin:0;width:min(360px,44vw)}\
         #refs img{display:block;width:100%;height:auto;border:1px solid #2a2d34;border-radius:3px;background:#000}\
         #refs figcaption{font-size:11.5px;color:#aeb3bd;padding-top:3px}\
         #refs a{color:#9ec4ff;text-decoration:none}\
         #board{border-top:1px solid #2b2f37;margin-top:14px;padding-top:4px}\
         #board-status{color:#aeb3bd;font-size:12.5px}\
         #board-thumbs{display:flex;flex-wrap:wrap;gap:8px;margin:8px 0}\
         #board-thumbs a{display:block;border:2px solid transparent;border-radius:4px;overflow:hidden;background:#000;line-height:0}\
         #board-thumbs a.selected{border-color:#f0b35a}\
         #board-thumbs img{display:block;height:112px;width:auto;max-width:220px;object-fit:contain}\
         #board-preview-wrap{margin:10px 0 0;max-width:900px}\
         #board-preview{display:block;max-width:100%;max-height:58vh;border:1px solid #2a2d34;border-radius:4px;background:#000}\
         #board-preview-wrap figcaption{font-size:12px;color:#aeb3bd;padding-top:4px;white-space:pre-wrap}\
         #board-preview-wrap a{color:#9ec4ff}\
         #pill{position:fixed;left:50%;bottom:16px;transform:translateX(-50%);display:flex;align-items:center;gap:10px;background:rgba(22,24,29,.95);border:1px solid #3b414c;border-radius:999px;padding:7px 10px;box-shadow:0 8px 30px rgba(0,0,0,.45);z-index:20;max-width:calc(100vw - 24px)}\
         #pill button{border-radius:999px;padding:7px 12px;font-size:15px;line-height:1}\
         #pill-label{font-size:14px;font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}\
         #pill-count{font-size:11px;color:#9aa0ac;font-variant-numeric:tabular-nums}\
         @media(max-width:700px){body{padding:10px 10px 92px}#main{max-height:56vh}}\
         </style></head><body>",
    );
    let _ = write!(
        html,
        "<h1>The look sheet <span>#469 throwaway prototype</span></h1>\
         <p class=d>Six look variants over seven views at noon 60°, golden 6° and dusk −2°: <b>A</b> today, \
         <b>B</b> research chain (Earth Rayleigh, <code>mie_g 0.77</code>, one thin haze, white 4.87 U sun, \
         real-world albedos, 0.03 rad sun, light EV100 with ±1 stop trim, bloom mix 0.03, AgX → Punchy-like CDL → \
         grade_out → vignette 0.05), <b>B-albedo-today</b>, <b>B-sun-0.12</b>, <b>C</b> Lottes punch, \
         <b>D</b> warm haze kept (B plus today&rsquo;s 1 km tinted haze at 50%). Primary stills at {w}&times;{h} \
         ({warmup} warm-up + {captured} captured frames per frame); each view and time also has \
         <b>Reference A</b> (today&rsquo;s light and game chain) and <b>Reference B</b> (research light and B&rsquo;s \
         chain) at {truth_spp} samples. Rendered in {took:.0} s{short_note}. CSV numbers for every frame are in \
         <a href=\"looksheet.csv\">looksheet.csv</a>.</p>",
        warmup = if options.short {
            SHORT_WARMUP_FRAMES
        } else {
            WARMUP_FRAMES
        },
        captured = if options.short {
            SHORT_CAPTURED_FRAMES
        } else {
            CAPTURED_FRAMES
        },
    );
    html.push_str(
        "<div class=controls>\
         <div class=group><span class=gl>Time</span><div id=times class=buttons></div></div>\
         <div class=group><span class=gl>View</span><div id=views class=buttons></div></div>\
         </div>\
         <main><section id=stage>\
         <div id=frame-title></div>\
         <img id=main alt=\"\">\
         <div id=readout></div>\
         <div id=refs>\
         <figure><a id=ref-a-link target=_blank rel=noopener><img id=ref-a-img alt=\"Reference A\"></a><figcaption id=ref-a-cap></figcaption></figure>\
         <figure><a id=ref-b-link target=_blank rel=noopener><img id=ref-b-img alt=\"Reference B\"></a><figcaption id=ref-b-cap></figcaption></figure>\
         </div>\
         </section>\
         <section id=board><h2>Board <span id=board-category></span></h2>\
         <p id=board-status></p>\
         <div id=board-thumbs></div>\
         <figure id=board-preview-wrap hidden><img id=board-preview alt=\"\"><figcaption id=board-preview-cap></figcaption></figure>\
         </section></main>\
         <div id=pill>\
         <button id=prev type=button aria-label=\"Previous variant\">◀</button>\
         <div id=pill-label></div><span id=pill-count></span>\
         <button id=next type=button aria-label=\"Next variant\">▶</button>\
         </div>\
         <script src=\"board.js\" onerror=\"window.__boardMissing=true\"></script>\
         <script>",
    );
    let _ = write!(
        html,
        "const TIMES={times_js};\nconst VIEWS={views_js};\nconst VARIANTS={variants_js};\nconst DATA={data_js};\nconst VIEW_CATEGORY={view_cat_js};\n"
    );
    html.push_str(
        r#"const PAGE_DIR="looksheet";
const main=document.getElementById('main');
const titleEl=document.getElementById('frame-title');
const readout=document.getElementById('readout');
const pillLabel=document.getElementById('pill-label');
const pillCount=document.getElementById('pill-count');
const timesBox=document.getElementById('times');
const viewsBox=document.getElementById('views');
const boardBox=document.getElementById('board');
const boardStatus=document.getElementById('board-status');
const boardThumbs=document.getElementById('board-thumbs');
const boardWrap=document.getElementById('board-preview-wrap');
const boardPreview=document.getElementById('board-preview');
const boardPreviewCap=document.getElementById('board-preview-cap');
const boardCategory=document.getElementById('board-category');

function fmt(v,d){return (v===null||v===undefined||!Number.isFinite(Number(v)))?'—':Number(v).toFixed(d);}
function colFor(time,view){
  if(time==='golden') return 'golden';
  if(time==='dusk') return 'dusk';
  return VIEW_CATEGORY[view]||'noon';
}
const state={time:TIMES[0].id,view:VIEWS[0].id,variant:'B'};
function byId(list,id){return list.find(x=>x.id===id);}
function parseHash(){
  const raw=location.hash.replace(/^#/,'');
  if(!raw) return;
  const parts=raw.split('/').map(decodeURIComponent);
  if(parts.length===3&&byId(TIMES,parts[0])&&byId(VIEWS,parts[1])&&byId(VARIANTS,parts[2])){
    state.time=parts[0];state.view=parts[1];state.variant=parts[2];
  }
}
function writeHash(){
  const h='#'+[state.time,state.view,state.variant].map(encodeURIComponent).join('/');
  if(location.hash===h) return;
  try{history.replaceState(null,'',h);}catch(e){location.hash=h;}
}
function keyOf(time,view,variant){return time+'|'+view+'|'+variant;}
function makeButtons(){
  for(const t of TIMES){
    const b=document.createElement('button');b.type='button';b.textContent=t.label;b.dataset.time=t.id;
    b.addEventListener('click',()=>{state.time=t.id;writeHash();render();});
    timesBox.appendChild(b);
  }
  for(const v of VIEWS){
    const b=document.createElement('button');b.type='button';b.textContent=v.label;b.dataset.view=v.id;
    b.addEventListener('click',()=>{state.view=v.id;writeHash();render();});
    viewsBox.appendChild(b);
  }
}
function renderRefs(){
  for(const ref of ['reference-A','reference-B']){
    const key=keyOf(state.time,state.view,ref);
    const r=DATA[key]||{};
    const p=`${PAGE_DIR}/${state.time}/${state.view}/${ref}.png`;
    const img=document.getElementById(ref==='reference-A'?'ref-a-img':'ref-b-img');
    const cap=document.getElementById(ref==='reference-A'?'ref-a-cap':'ref-b-cap');
    const link=document.getElementById(ref==='reference-A'?'ref-a-link':'ref-b-link');
    img.src=p;link.href=p;
    cap.textContent=`${r.label||ref} · shade/sunlit ${fmt(r.shade_sunlit_ratio,4)} · exposure ${fmt(r.exposure_stops,3)} stops`;
  }
}
function renderMetrics(r){
  const metrics=[
    ['EV100',fmt(r.ev100,2)],
    ['Exposure stops',fmt(r.exposure_stops,4)],
    ['Luma p5',fmt(r.lum_p5,4)],
    ['Luma p50',fmt(r.lum_p50,4)],
    ['Luma p95',fmt(r.lum_p95,4)],
    ['Mean saturation',fmt(r.saturation,4)],
    ['Shade / sunlit',fmt(r.shade_sunlit_ratio,4)],
    ['FLIP vs Ref',fmt(r.flip,4)],
    ['GPU ms',fmt(r.gpu_ms,2)],
  ];
  readout.replaceChildren();
  for(const [name,value] of metrics){
    const d=document.createElement('div');d.className='metric';
    const s=document.createElement('span');s.textContent=name;
    const b=document.createElement('b');b.textContent=value;
    d.append(s,b);readout.appendChild(d);
  }
}
function renderBoard(){
  const cat=colFor(state.time,state.view);
  boardCategory.textContent='· '+cat;
  boardThumbs.replaceChildren();
  boardWrap.hidden=true;
  const board=window.BOARD;
  if(!board||typeof board!=='object'){
    boardStatus.textContent='board.js not loaded (this prototype commits no board images). Place a board.js next to looksheet.html defining window.BOARD = {noon:[...], golden:[...], dusk:[...], forest:[...], cliff:[...], far:[...], clouds:[...]}; the panel will show the category thumbnails here, clickable to preview.';
    return;
  }
  const list=Array.isArray(board[cat])?board[cat]:[];
  if(list.length===0){
    boardStatus.textContent=`board.js has no images for category "${cat}".`;
    return;
  }
  boardStatus.textContent=`board.js category "${cat}": ${list.length} thumbnail${list.length===1?'':'s'} (click to preview; open in a new tab from the caption).`;
  const entries=list.map(item=>typeof item==='string'?{path:item,label:item}:(item&&typeof item==='object'?{path:item.path||item.src||'',label:item.label||item.caption||item.path||''}:{path:String(item),label:String(item)}));
  entries.forEach((item,idx)=>{
    const a=document.createElement('a');a.href=item.path;a.target='_blank';a.rel='noopener';a.title=item.label;
    const img=document.createElement('img');img.src=item.path;img.alt=item.label;img.loading='lazy';
    a.appendChild(img);
    a.addEventListener('click',ev=>{
      ev.preventDefault();
      for(const other of boardThumbs.querySelectorAll('a')) other.classList.remove('selected');
      a.classList.add('selected');
      boardPreview.src=item.path;boardPreview.alt=item.label;
      boardPreviewCap.replaceChildren();
      boardPreviewCap.append(item.label+' — ');
      const open=document.createElement('a');open.href=item.path;open.target='_blank';open.rel='noopener';open.textContent='open image ↗';
      boardPreviewCap.appendChild(open);
      boardWrap.hidden=false;
    });
    boardThumbs.appendChild(a);
  });
}
function render(){
  const time=byId(TIMES,state.time)||TIMES[0];
  const view=byId(VIEWS,state.view)||VIEWS[0];
  const variant=byId(VARIANTS,state.variant)||VARIANTS[0];
  for(const b of timesBox.querySelectorAll('button')) b.classList.toggle('active',b.dataset.time===state.time);
  for(const b of viewsBox.querySelectorAll('button')) b.classList.toggle('active',b.dataset.view===state.view);
  const key=keyOf(state.time,state.view,state.variant);
  const r=DATA[key]||{};
  const p=`${PAGE_DIR}/${state.time}/${state.view}/${state.variant}.png`;
  main.src=p;main.alt=`${view.label} at ${time.label}: ${variant.label}`;
  titleEl.textContent=`${view.label} · ${time.label} · ${variant.label}`;
  renderMetrics(r);
  renderRefs();
  pillLabel.textContent=variant.label;
  pillCount.textContent=`${VARIANTS.findIndex(v=>v.id===state.variant)+1} / ${VARIANTS.length}`;
  renderBoard();
}
function step(d){
  const i=VARIANTS.findIndex(v=>v.id===state.variant);
  const next=VARIANTS[(i+d+VARIANTS.length)%VARIANTS.length];
  state.variant=next.id;writeHash();render();
}
document.getElementById('prev').addEventListener('click',()=>step(-1));
document.getElementById('next').addEventListener('click',()=>step(1));
window.addEventListener('keydown',ev=>{
  if(ev.key==='ArrowLeft'){ev.preventDefault();step(-1);}
  else if(ev.key==='ArrowRight'){ev.preventDefault();step(1);}
});
window.addEventListener('hashchange',()=>{parseHash();render();});
makeButtons();
parseHash();
writeHash();
render();
"#,
    );
    html.push_str("</script></body></html>");
    html
}

/// Renders the look sheet, writes its images, `looksheet.csv` and `looksheet.html`, and returns the
/// HTML path.
pub fn run(options: &Options) -> Result<PathBuf, Box<dyn Error>> {
    let began = Instant::now();
    std::fs::create_dir_all(&options.out)?;
    let real = MaterialTable::lookdev_real_albedos()?;
    let ground_level = f64::from(crate::tool_planet().radius);
    eprintln!("making the 100 km world map (about 25 s)...");
    let planet = crate::planet_of(crate::world_map().0);
    let guard_first = crate::loader::GUARD_FIRST;
    let mut views = make_views(&planet);
    if options.short {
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
    if views.is_empty() {
        return Err(format!("no look-sheet view has {:?} in its name", options.only).into());
    }
    let truth_spp = {
        let base = options.truth_spp.unwrap_or(DEFAULT_TRUTH_SPP);
        if options.short {
            base.min(SHORT_TRUTH_SPP)
        } else {
            base
        }
    };
    let (warmup, captured) = if options.short {
        (SHORT_WARMUP_FRAMES, SHORT_CAPTURED_FRAMES)
    } else {
        (WARMUP_FRAMES, CAPTURED_FRAMES)
    };
    let ctx = SheetCtx {
        options,
        ground_level,
        real: &real,
        truth_spp,
        warmup,
        captured,
    };
    let mut rows: Vec<SheetRow> = Vec::new();
    let mut bases: Vec<usize> = views.iter().map(|v| v.base).collect();
    bases.sort_unstable();
    bases.dedup();
    for base in bases {
        let shot = &SHOTS[base];
        eprintln!("[{}] {}: building the place", base, shot.name);
        let scene = build_scene(&planet, shot, options, guard_first)?;
        for view in views.iter().filter(|v| v.base == base) {
            for time in &TIMES {
                eprintln!(
                    "look-sheet {} {} ({:.0} deg)",
                    view.id, time.id, time.elevation
                );
                rows.extend(render_view_time(&scene, view, time, &ctx)?);
            }
        }
    }
    let csv_path = options.out.join("looksheet.csv");
    std::fs::write(&csv_path, csv_of(&rows))?;
    let took = began.elapsed().as_secs_f64();
    let view_meta: Vec<(&'static str, &'static str)> =
        views.iter().map(|v| (v.id, v.label)).collect();
    let html_path = options.out.join("looksheet.html");
    std::fs::write(
        &html_path,
        html_of(&view_meta, &rows, options, took, truth_spp),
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

    #[test]
    fn the_times_and_six_variants_are_the_sheets_ordered_look_sets() {
        let times: Vec<(&str, f64)> = TIMES.iter().map(|t| (t.id, t.elevation)).collect();
        assert_eq!(times, [("noon", 60.0), ("golden", 6.0), ("dusk", -2.0)]);
        let ids: Vec<&str> = VARIANTS.iter().map(|v| v.id).collect();
        assert_eq!(ids, ["A", "B", "B-albedo-today", "B-sun-0.12", "C", "D"]);
        assert!(VARIANTS[0].label.contains("today"));
        assert_eq!(VARIANTS[1].label, "B (research chain)");
        assert!(VARIANTS[4].label.contains("Lottes"));
        assert!(VARIANTS[5].label.contains("warm haze"));
        // Every B-family, C and D variant uses the research light and B's reference.
        for v in &VARIANTS {
            assert_eq!(v.uses_reference_b(), v.id != "A", "{}", v.id);
            if v.id == "A" {
                assert_eq!(v.look, Look::HERO_B);
                assert!(!v.real_albedos);
                assert_eq!(v.sun_radius, 0.12);
                assert!(v.look_dev(Some(12.0)).is_none());
            } else {
                assert_eq!(v.sun_radius, if v.id == "B-sun-0.12" { 0.12 } else { 0.03 });
                assert_eq!(v.real_albedos, v.id != "B-albedo-today");
                assert!(v.look_dev(Some(12.0)).unwrap().bloom_mix);
            }
        }
        assert_eq!(VARIANTS[1].look, Look::RESEARCH_B);
        assert_eq!(VARIANTS[5].look, Look::RESEARCH_D);
        assert_eq!(VARIANTS[4].chain, VariantChain::Lottes);
        assert_eq!(
            VARIANTS[4].look_dev(Some(9.5)).unwrap().chain,
            LookChain::Lottes
        );
        assert_eq!(
            VARIANTS[1].look_dev(Some(9.5)).unwrap().chain,
            LookChain::AgxCdl
        );
        assert_eq!(
            VARIANTS[1].look_dev(Some(9.5)).unwrap().light_ev100,
            Some(9.5)
        );
    }

    #[test]
    fn the_board_categories_follow_the_look_map_mapping() {
        assert_eq!(board_category("noon", "forest-floor"), "forest");
        assert_eq!(board_category("noon", "sunlit-cliff"), "cliff");
        assert_eq!(board_category("noon", "canyon-with-haze"), "far");
        assert_eq!(board_category("noon", "pull-out-to-the-planet"), "far");
        assert_eq!(board_category("noon", "meadow"), "noon");
        assert_eq!(board_category("noon", "close-rock-face"), "noon");
        assert_eq!(board_category("noon", "close-ground-shade-sun"), "noon");
        for view in [
            "forest-floor",
            "sunlit-cliff",
            "meadow",
            "canyon-with-haze",
            "pull-out-to-the-planet",
            "close-rock-face",
            "close-ground-shade-sun",
        ] {
            assert_eq!(board_category("golden", view), "golden", "{view}");
            assert_eq!(board_category("dusk", view), "dusk", "{view}");
        }
    }

    fn sample_row(time: &'static str, view: &'static str, variant: &'static str) -> SheetRow {
        SheetRow {
            time,
            view,
            variant,
            kind: if variant.starts_with("reference") {
                "reference"
            } else {
                "variant"
            },
            label: "B (research chain)",
            ev100: Some(12.25),
            exposure_stops: Some(0.3007),
            lum_p5: 0.01,
            lum_p50: 0.125,
            lum_p95: 0.75,
            saturation: 0.42,
            shade_sunlit_ratio: Some(0.25),
            gpu_ms: Some(1.5),
            flip: Some(0.0123),
            notes: "test, with comma",
        }
    }

    #[test]
    fn the_csv_has_the_required_columns_and_quotes_notes() {
        let rows = vec![
            sample_row("noon", "forest-floor", "B"),
            sample_row("noon", "forest-floor", "reference-A"),
        ];
        let csv = csv_of(&rows);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(
            lines[0],
            "time,view,variant,kind,label,ev100,exposure_stops,lum_p5,lum_p50,lum_p95,saturation,\
             shade_sunlit_ratio,gpu_ms,flip,notes"
        );
        assert!(lines[1].starts_with("noon,forest-floor,B,variant,"));
        assert!(lines[1].contains("\"test, with comma\""));
        assert!(lines[1].contains("12.2500,0.3007"));
        assert!(lines[2].starts_with("noon,forest-floor,reference-A,reference,"));
    }

    #[test]
    fn the_viewer_is_self_contained_with_state_pill_keys_hash_and_board_hook() {
        let options = Options {
            out: PathBuf::from("out"),
            size: (320, 180),
            spp: 64,
            compare: None,
            descent_frames: 12,
            atmosphere: false,
            day: false,
            date: 0,
            latitude: None,
            gi: false,
            untinted: false,
            only: Vec::new(),
            tour: false,
            clouds: false,
            short: true,
            weather: render::Weather::Clear,
            water_time: 0.0,
            water_wind: None,
            water_tier: None,
            gi_reach: None,
            at: super::super::at::Request::default(),
            d0_shift: 0,
            haze: false,
            sweep: None,
            look_sheet: true,
            truth_spp: Some(4),
        };
        let rows = vec![
            sample_row("noon", "forest-floor", "B"),
            sample_row("noon", "forest-floor", "reference-A"),
            sample_row("noon", "forest-floor", "reference-B"),
        ];
        let views = [("forest-floor", "Forest floor")];
        let html = html_of(&views, &rows, &options, 1.0, 4);
        assert!(html.starts_with("<!doctype html>"));
        assert!(!html.contains("width=320"));
        assert!(html.contains("320&times;180"));
        assert!(html.contains("id=pill"));
        assert!(html.contains("Previous variant") && html.contains("Next variant"));
        assert!(html.contains("ArrowLeft") && html.contains("ArrowRight"));
        assert!(html.contains("location.hash") && html.contains("history.replaceState"));
        assert!(html.contains("id=main"));
        assert!(html.contains("<script src=\"board.js\""));
        assert!(html.contains("window.BOARD"));
        assert!(html.contains("const TIMES="));
        assert!(html.contains("\"noon|forest-floor|B\""));
        assert!(html.contains("\"ev100\":12.250000"));
        assert!(html.contains("\"flip\":0.012300"));
        assert!(html.contains("looksheet/noon/forest-floor/B.png"));
        assert!(html.contains("Forest floor") && html.contains("Noon (60°)"));
        assert!(!html.contains("<script src=\"http"));
        assert!(!html.contains("https://"));
    }

    #[test]
    fn the_look_sheet_options_parse_and_conflicts_are_refused() {
        use super::super::run::parse;
        let args = |list: &[&str]| -> Vec<String> { list.iter().map(|s| s.to_string()).collect() };
        assert!(!parse(args(&["--out", "d"])).unwrap().look_sheet);
        let o = parse(args(&[
            "--out",
            "d",
            "--look-sheet",
            "--truth-spp",
            "8",
            "--short",
            "--size",
            "320x180",
        ]))
        .unwrap();
        assert!(o.look_sheet);
        assert_eq!(o.truth_spp, Some(8));
        assert!(o.short);
        assert_eq!(o.size, (320, 180));
        // --truth-spp still works for the sweep and only those.
        assert!(
            parse(args(&[
                "--out",
                "d",
                "--sweep",
                "grain",
                "--truth-spp",
                "8"
            ]))
            .is_ok()
        );
        assert!(parse(args(&["--out", "d", "--truth-spp", "8"])).is_err());
        for other in [
            &["--sweep", "grain"][..],
            &["--atmosphere"],
            &["--day"],
            &["--gi"],
            &["--tour"],
            &["--clouds"],
            &["--haze"],
            &["--untinted"],
            &["--compare", "old"],
            &["--at", "1,2"],
            &["--at-brick", "1,2,3"],
            &["--shots", "f.toml"],
        ] {
            let mut all = vec!["--out", "d", "--look-sheet"];
            all.extend_from_slice(other);
            let e = parse(args(&all)).unwrap_err();
            assert!(
                e.contains("--look-sheet is a sheet of its own"),
                "{other:?}: {e}"
            );
        }
    }
}
