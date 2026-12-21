//! The art direction's display transform (#202, the owner's picks of #148): auto-exposure, bloom
//! and the tone curve, run on the linear HDR image of a view. The CPU side of
//! `shaders/post.wgsl`, which says what each pass does.
//!
//! It runs on both views' images (ADR 0005): Primary's lit image before the upscaler, and the
//! Reference view's mean (as a copy of it, never the accumulation itself) before the copy to the
//! window. It lights nothing and changes nothing a view accumulates, and each stage can be
//! switched off ([`Stages`]), so that the dev can see what it does.
//!
//! The numbers are the prototype's, as rendered (#200, `bench/lookdev/post.rs`):
//! - **Tone curve:** the AgX-like curve ([`ToneCurve::Agx`]), which is already display-encoded. The
//!   owner chose it over Khronos PBR Neutral on 2026-11-16 from a combination sheet of the real
//!   renderer, because the hero light B look they liked was rendered with it. Neutral (then the
//!   sRGB curve) and a desaturated Neutral stay selectable, for look-dev.
//! - **Auto-exposure:** the scene's log-average luminance to middle grey 0.18, within 0.125 to 32
//!   (-3 to +5 stops), adapting in stops with `k = 1 - e^(-dt / tau)`, tau 2.5 s. Each view has an
//!   exposure of its own. The Reference view's still frames use the settled one (`k = 1`), metered
//!   on the mean's 4 x 4 boxes and held from [`REFERENCE_METERED_UP_TO`] samples.
//! - **Bloom:** 0.05 of the mean of the exposed image blurred at three scales. The Gaussians'
//!   standard deviations are `[2.5, 7, 18] * width / 640` pixels of the image they are of: 5, 14 and
//!   36 px of a 1280-wide image and 10, 28 and 72 px of a 2560-wide one (the prototype scaled them
//!   by `width / 640`, and its sheet was 1280 wide). The blurs are made at a quarter of the size,
//!   so that the widest costs 109 taps and not 433.

use bytemuck::{Pod, Zeroable};

use crate::profiler::Profiler;
use crate::shaders;
use crate::tracer::{
    Plane, buffer_binding, buffer_entry, layout_entry, plane_entry, storage_texture,
};

/// Format of the linear HDR images that the kernels draw and this transform reads.
pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// How much of the bloom is added to the exposed image.
pub const BLOOM_STRENGTH: f32 = 0.05;
/// The bloom's three Gaussians, as standard deviations in pixels of an image 640 wide.
pub const BLOOM_SIGMAS: [f32; 3] = [2.5, 7.0, 18.0];
/// The width that [`BLOOM_SIGMAS`] are for.
pub const BLOOM_WIDTH: f32 = 640.0;
/// How much smaller than the image the blurs are made, along each axis.
const BLOOM_DOWN: u32 = 4;

/// The grey that auto-exposure puts the scene's mean at.
pub const MIDDLE_GREY: f32 = 0.18;
/// What the grey of the auto-exposure is at full night, as a share of [`MIDDLE_GREY`] (#203): the
/// exposure that makes a night's dim scene as bright as a day's would show it as day, so the night
/// is put under it (1.7 stops) and stays dark, and the sky's stars and the moon stand out of it.
pub const NIGHT_GREY_SHARE: f32 = 0.3;
/// The exposures auto-exposure may reach: -3 and +5 stops.
pub const EXPOSURE_RANGE: (f32, f32) = (0.125, 32.0);
/// The time constant of the exposure's adaptation, in seconds.
pub const ADAPTATION_TAU: f32 = 2.5;

/// The workgroup size of the exposure's first pass, in each direction (`exposure` in `post.wgsl`).
const EXPOSURE_TILE: u32 = 16;

/// The stages of the art direction that can be switched off, for comparison. All on is the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stages {
    /// The tone curve ([`Stages::curve`]). Off, light above 1 is white, as before #202.
    pub tone: bool,
    /// Which tone curve, when the stage is on. AgX-like is the game's (the owner's pick, 2026-11-16).
    pub curve: ToneCurve,
    /// How the smooth normals are kept to the face's side. Face (0.25) is the game's.
    pub normal_bias: NormalBias,
    /// Auto-exposure. Off, the exposure is 1.
    pub exposure: bool,
    pub bloom: bool,
    /// Smooth computed normals on natural Materials. Off, every hit has its face's normal.
    pub smooth_normals: bool,
}

impl Stages {
    /// Every stage off: what the renderer drew before #202, bar the light's palette.
    pub const NONE: Stages = Stages {
        tone: false,
        curve: ToneCurve::Neutral,
        normal_bias: NormalBias::Face,
        exposure: false,
        bloom: false,
        smooth_normals: false,
    };
}

impl Default for Stages {
    fn default() -> Self {
        Self {
            tone: true,
            curve: ToneCurve::Agx,
            normal_bias: NormalBias::Face,
            exposure: true,
            bloom: true,
            smooth_normals: true,
        }
    }
}

/// Look-dev-only display chain (#469), not for the game. `None` (no look-dev) leaves every path
/// of the game and the other sheets exactly as it was; when set it replaces the game's exposure
/// and/or display chain with a candidate look set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookDev {
    /// Light-driven EV100 (after the +0.5 EV compensation and the [-1, 15.6] clamp), replacing
    /// the pixel-metered exposure. Pixel metering is then only a trim of at most
    /// [`LOOKDEV_TRIM_STOPS`] stops around the light exposure.
    pub light_ev100: Option<f32>,
    /// Blend the scene and the bloom with `mix(scene, bloom, LOOKDEV_BLOOM_MIX)` instead of
    /// adding [`BLOOM_STRENGTH`] of the bloom.
    pub bloom_mix: bool,
    /// The tone curve and grade after exposure.
    pub chain: LookChain,
}

/// The tone/grade chains the look-dev sheet compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LookChain {
    /// The game's [`Stages`] path, unchanged.
    Plain,
    /// AgX, then the Punchy-like CDL (`power` 1.2, `saturation` 1.2), then [`grade_out`], then
    /// [`vignette`].
    AgxCdl,
    /// Photon's Lottes curve in place of AgX + CDL, then the same [`grade_out`] and [`vignette`],
    /// then the sRGB encode that Photon's framebuffer applies (both Lottes and `grade_out` work
    /// in linear display space, while this renderer's `shown` image is display-encoded).
    Lottes,
}

/// How far the pixel metering may trim the light-driven exposure, in stops.
pub const LOOKDEV_TRIM_STOPS: f32 = 1.0;
/// The bloom's weight when it is mixed into the scene rather than added: `mix(scene, bloom, 0.03)`.
pub const LOOKDEV_BLOOM_MIX: f32 = 0.03;
/// The CDL's power (Punchy-like, the lower end of Sobotka's 1.2 to 1.35).
pub const LOOKDEV_CDL_POWER: f32 = 1.2;
/// The CDL's saturation (Punchy-like, the lower end of Sobotka's 1.2 to 1.4).
pub const LOOKDEV_CDL_SATURATION: f32 = 1.2;
/// Photon's output grade: teal saturation boost around hue 210 degrees, half width 20 degrees.
pub const LOOKDEV_GRADE_TEAL: f32 = 0.10;
/// Photon's output grade: the S-curve gain in sqrt space.
pub const LOOKDEV_GRADE_GAIN: f32 = 1.05;
/// Photon's vignette intensity (0.08 in Photon; the look sheet starts at 0.05).
pub const LOOKDEV_VIGNETTE: f32 = 0.05;
/// One U of the renderer's light in cd/m2: a sunlit white surface facing the sun at noon is
/// `sun_light` 4.87 U = 35,000 cd/m2 (110,000 lux / pi), from research #465 section 4.1.
pub const LOOKDEV_UNIT_CD_PER_M2: f32 = 7200.0;
/// The light-driven exposure's EV100 clamp: the night floor and midday ceiling (research #465).
pub const LOOKDEV_EV100_MIN: f32 = -1.0;
pub const LOOKDEV_EV100_MAX: f32 = 15.6;
/// The +0.5 EV compensation of the light-driven exposure.
pub const LOOKDEV_EV_COMPENSATION: f32 = 0.5;

/// The raw EV100 from the sun's and the sky's illuminance on a horizontal surface (research
/// #465, Frostbite's three lines): `L_ref = 0.18 * (E_sun * max(sin(elevation), 0) + E_sky) / pi`,
/// `EV100 = log2(L_ref * 100 / 12.5)`. `E_sun` and `E_sky / pi` are in U (the renderer's
/// radiance unit, where 1 U = 7200 cd/m2): `E_sun / pi` is `sun_light_on_ground`'s luminance and
/// `E_sky / pi` is the sky's horizontal irradiance over pi. Compensation and clamping are
/// [`compensate_ev100`].
pub fn ev100_from_light(sun_light_u: f32, sky_over_pi_u: f32, sin_elevation: f32) -> f32 {
    let l_ref_u = MIDDLE_GREY * (sun_light_u * sin_elevation.max(0.0) + sky_over_pi_u).max(0.0);
    let l_ref_cd = l_ref_u * LOOKDEV_UNIT_CD_PER_M2;
    (l_ref_cd * 100.0 / 12.5).max(1e-9).log2()
}

/// The light EV100 after the +0.5 EV compensation and the `[-1, 15.6]` clamp.
pub fn compensate_ev100(raw_ev100: f32) -> f32 {
    (raw_ev100 - LOOKDEV_EV_COMPENSATION).clamp(LOOKDEV_EV100_MIN, LOOKDEV_EV100_MAX)
}

/// The exposure in stops (log2 in U space) for an EV100: the physical exposure
/// `1 / (1.2 * 2^EV100)` in cd/m2, converted to U space where 1 U = 7200 cd/m2:
/// `exposure_U = 7200 / (1.2 * 2^EV100) = 6000 / 2^EV100`, so `stops = log2(6000) - EV100`.
/// (The old sweep set `stops = -(EV100 + log2(1.2))`, which is the cd-space exposure applied to
/// U-space radiance and was 7200 times too small.)
pub fn exposure_stops_for_ev100(ev100: f32) -> f32 {
    (LOOKDEV_UNIT_CD_PER_M2 / 1.2).log2() - ev100
}

/// The tone curves the look-dev sheet compares. The game's is [`ToneCurve::Agx`]; the others are
/// for look-dev.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToneCurve {
    /// Khronos PBR Neutral, then the sRGB curve.
    Neutral,
    /// The prototype's AgX-like curve, which is the display-encoded image itself.
    Agx,
    /// Neutral, then [`NEUTRAL_DESAT_KEPT`] of its colourfulness in linear light, then sRGB.
    NeutralDesat,
}

impl ToneCurve {
    pub const ALL: [ToneCurve; 3] = [ToneCurve::Neutral, ToneCurve::Agx, ToneCurve::NeutralDesat];

    pub fn slug(self) -> &'static str {
        match self {
            ToneCurve::Neutral => "neutral",
            ToneCurve::Agx => "agx",
            ToneCurve::NeutralDesat => "neutral-desat",
        }
    }

    pub fn from_slug(slug: &str) -> Option<ToneCurve> {
        Self::ALL.into_iter().find(|c| c.slug() == slug)
    }

    /// What the display transform shows of the linear, exposed `colour` (the CPU twin of `tone` in
    /// `post.wgsl`), as 0..1 encoded values.
    pub fn apply(self, colour: [f32; 3]) -> [f32; 3] {
        let colour = colour.map(|x| x.max(0.0));
        let encode = |x: f32| crate::srgb_encode(x.clamp(0.0, 1.0));
        match self {
            ToneCurve::Neutral => neutral(colour).map(encode),
            ToneCurve::Agx => agx(colour),
            ToneCurve::NeutralDesat => desaturate(neutral(colour), NEUTRAL_DESAT_KEPT).map(encode),
        }
    }
}

/// The share of Neutral's colourfulness that [`ToneCurve::NeutralDesat`] keeps: the rest is taken
/// toward Rec.709 luminance, in linear light. Fitted on the real renderer's Reference images of the
/// six open-air look-dev shots under hero light B, with face normals: the value at which the mean
/// HSV saturation of Neutral matches AgX's (ratio 1.0 at 0.55; 1.77 undesaturated) and the
/// colour (RGB over luma) differs least from AgX's (error 0.095 undesaturated, 0.019 at 0.6,
/// 0.021 at 0.5). The tones themselves stay Neutral's: that is not what this changes.
pub const NEUTRAL_DESAT_KEPT: f32 = 0.55;

/// How the smooth normal is kept to the side of the face the ray came through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalBias {
    /// A quarter of the face's normal is added to the smooth one: the prototype's, as rendered.
    Face,
    /// Nothing is added: the normal is the smooth one alone.
    None,
}

impl NormalBias {
    pub const ALL: [NormalBias; 2] = [NormalBias::Face, NormalBias::None];

    pub fn slug(self) -> &'static str {
        match self {
            NormalBias::Face => "face-bias",
            NormalBias::None => "no-bias",
        }
    }

    /// How much of the face's normal is added to the unit smooth normal.
    pub fn weight(self) -> f32 {
        match self {
            NormalBias::Face => 0.25,
            NormalBias::None => 0.0,
        }
    }
}

/// `colour` with its distance from its Rec.709 luminance scaled by `kept` (1 is unchanged, 0 is
/// grey), in the light it is given in.
pub fn desaturate(colour: [f32; 3], kept: f32) -> [f32; 3] {
    let luminance = 0.2126 * colour[0] + 0.7152 * colour[1] + 0.0722 * colour[2];
    colour.map(|x| luminance + (x - luminance) * kept)
}

/// The prototype's AgX-like curve (Sobotka's, in the polynomial form of Wrensch) on one linear
/// colour: the CPU twin of `agx` in `post.wgsl`, and the prototype's `agx` as it was (#200,
/// `bench/lookdev/post.rs`). Its result is the display-encoded value, not light.
pub fn agx(colour: [f32; 3]) -> [f32; 3] {
    const IN: [[f32; 3]; 3] = [
        [0.842_479, 0.078_433_6, 0.079_223_74],
        [0.042_328_24, 0.878_468_6, 0.079_166_13],
        [0.042_375_65, 0.078_433_6, 0.879_143],
    ];
    const OUT: [[f32; 3]; 3] = [
        [1.196_879, -0.098_020_88, -0.099_029_74],
        [-0.052_896_85, 1.151_903_1, -0.098_961_18],
        [-0.052_971_64, -0.098_043_45, 1.151_073_7],
    ];
    const MIN_EV: f32 = -12.473_93;
    const MAX_EV: f32 = 4.026_069;
    let mul = |m: [[f32; 3]; 3], c: [f32; 3]| -> [f32; 3] {
        std::array::from_fn(|i| m[i][0] * c[0] + m[i][1] * c[1] + m[i][2] * c[2])
    };
    let v = mul(IN, colour.map(|x| x.max(1e-10)));
    let v = v.map(|x| (x.log2().clamp(MIN_EV, MAX_EV) - MIN_EV) / (MAX_EV - MIN_EV));
    let contrast = |x: f32| {
        let (x2, x4) = (x * x, x * x * x * x);
        15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x
            - 0.00232
    };
    mul(OUT, v.map(contrast)).map(|x| x.clamp(0.0, 1.0))
}

/// The standard deviations, in pixels of an image `width` wide, of the bloom's three blurs.
pub fn bloom_sigmas(width: u32) -> [f32; 3] {
    BLOOM_SIGMAS.map(|s| s * width as f32 / BLOOM_WIDTH)
}

/// The exposure that puts a scene whose mean log luminance (natural log) is `mean_log_luminance`
/// at middle grey, within [`EXPOSURE_RANGE`]: the settled exposure.
pub fn settled_exposure(mean_log_luminance: f32) -> f32 {
    (MIDDLE_GREY / mean_log_luminance.exp()).clamp(EXPOSURE_RANGE.0, EXPOSURE_RANGE.1)
}

/// The share of [`MIDDLE_GREY`] that auto-exposure aims at when the sky is `night_level` dark (0 to
/// 1: [`crate::DaySky::night`]): 1 by day, [`NIGHT_GREY_SHARE`] at night, smooth between.
pub fn grey_share(night_level: f32) -> f32 {
    1.0 - (1.0 - NIGHT_GREY_SHARE) * night_level.clamp(0.0, 1.0)
}

/// The share of the way to the settled exposure that `dt` seconds covers: `1 - e^(-dt / tau)`.
pub fn adaptation_rate(dt: f32) -> f32 {
    1.0 - (-dt.max(0.0) / ADAPTATION_TAU).exp()
}

/// The Khronos PBR Neutral tone mapper on one linear colour: the CPU twin of `neutral` in
/// `post.wgsl`, for tests.
pub fn neutral(colour: [f32; 3]) -> [f32; 3] {
    const START_COMPRESSION: f32 = 0.8 - 0.04;
    const DESATURATION: f32 = 0.15;
    let lowest = colour[0].min(colour[1]).min(colour[2]);
    let offset = if lowest < 0.08 {
        lowest - 6.25 * lowest * lowest
    } else {
        0.04
    };
    let c = colour.map(|x| x - offset);
    let peak = c[0].max(c[1]).max(c[2]);
    if peak < START_COMPRESSION {
        return c;
    }
    let d = 1.0 - START_COMPRESSION;
    let new_peak = 1.0 - d * d / (peak + d - START_COMPRESSION);
    let c = c.map(|x| x * new_peak / peak);
    let g = 1.0 - 1.0 / (DESATURATION * (peak - new_peak) + 1.0);
    c.map(|x| x + (new_peak - x) * g)
}

/// The Punchy-like CDL on a display-encoded colour, clamped to 0..1: power then saturation in
/// Rec.709 luminance (the CPU twin of `cdl` in `post.wgsl`).
pub fn cdl(colour: [f32; 3]) -> [f32; 3] {
    let p = colour.map(|x| x.clamp(0.0, 1.0).powf(LOOKDEV_CDL_POWER));
    let luminance = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    p.map(|x| (luminance + (x - luminance) * LOOKDEV_CDL_SATURATION).clamp(0.0, 1.0))
}

/// Timothy Lottes' 2016 filmic curve with Photon's constants, per channel, clamped to 0..1 on
/// output (the CPU twin of `lottes` in `post.wgsl`).
pub fn lottes(colour: [f32; 3]) -> [f32; 3] {
    const A: f32 = 1.5;
    const D: f32 = 0.91;
    const HDR_MAX: f32 = 8.0;
    const MID_IN: f32 = 0.26;
    const MID_OUT: f32 = 0.32;
    let ad = A * D;
    let b = (-MID_IN.powf(A) + HDR_MAX.powf(A) * MID_OUT)
        / ((HDR_MAX.powf(ad) - MID_IN.powf(ad)) * MID_OUT);
    let c = (HDR_MAX.powf(ad) * MID_IN.powf(A) - HDR_MAX.powf(A) * MID_IN.powf(ad) * MID_OUT)
        / ((HDR_MAX.powf(ad) - MID_IN.powf(ad)) * MID_OUT);
    colour.map(|v| {
        let x = v.max(0.0);
        (x.powf(A) / (x.powf(ad) * b + c)).clamp(0.0, 1.0)
    })
}

/// `pulse` of Photon's `global.glsl`: a smooth bump of full width `width` around `center`
/// (periodic with `period`), 1 at the centre and 0 at `center +/- width`.
fn pulse(x: f32, center: f32, width: f32, period: f32) -> f32 {
    let t = (x - center + 0.5 * period) / period;
    let wrapped = t.fract() * period - 0.5 * period;
    let d = wrapped.abs() / width;
    if d > 1.0 {
        0.0
    } else {
        1.0 - d * d * (3.0 - 2.0 * d)
    }
}

/// Photon's `isolate_hue`: 0 for greys and blacks, else the periodic pulse around `center` on the
/// hue wheel in degrees.
fn isolate_hue(hsl: [f32; 3], center: f32, width: f32) -> f32 {
    if hsl[1] < 1e-2 || hsl[2] < 1e-2 {
        return 0.0;
    }
    pulse(hsl[0] * 360.0, center, width, 360.0)
}

/// RGB to HSL, the exact port of Photon's `rgb_to_hsl`.
fn rgb_to_hsl(c: [f32; 3]) -> [f32; 3] {
    let (r, g, b) = (c[0], c[1], c[2]);
    let p = if g >= b {
        [g, b, 0.0, -1.0 / 3.0]
    } else {
        [b, g, -1.0, 2.0 / 3.0]
    };
    let q = if r >= p[0] {
        [r, p[1], p[2], p[0]]
    } else {
        [p[0], p[1], p[3], r]
    };
    let d = q[0] - q[1].min(q[3]);
    let e = 1e-6;
    [
        (q[2] + (q[3] - q[1]) / (6.0 * d + e)).abs(),
        d / (q[0] + e),
        q[0],
    ]
}

/// HSL to RGB, the exact port of Photon's `hsl_to_rgb`.
fn hsl_to_rgb(c: [f32; 3]) -> [f32; 3] {
    let k = [1.0f32, 2.0 / 3.0, 1.0 / 3.0, 3.0];
    let sat = c[1].clamp(0.0, 1.0);
    let light = c[2].clamp(0.0, 1.0);
    std::array::from_fn(|i| {
        let p = ((c[0] + k[i]).fract() * 6.0 - k[3]).abs();
        light * (k[0] * (1.0 - sat) + (p - k[0]).clamp(0.0, 1.0) * sat)
    })
}

/// Photon's symmetric S-curve `gain(x, k)`.
fn photon_gain(x: f32, k: f32) -> f32 {
    if x < 0.5 {
        0.5 * (2.0 * x).powf(k)
    } else {
        1.0 - 0.5 * (2.0 * (1.0 - x)).powf(k)
    }
}

/// Photon's `grade_output`: the input [0,1] is taken to sqrt space, the teal hues (center 210
/// degrees, half width 20 degrees) are saturated by `+10%`, the S-curve `gain(1.05)` is applied,
/// then squared (the CPU twin of `grade_out` in `post.wgsl`). The orange and green boosts are 0
/// and the green hue shift is 0, as the sheet's chain asks.
pub fn grade_out(colour: [f32; 3]) -> [f32; 3] {
    let rgb = colour.map(|x| x.clamp(0.0, 1.0).sqrt());
    let mut hsl = rgb_to_hsl(rgb);
    let teal = isolate_hue(hsl, 210.0, 20.0);
    hsl[1] *= 1.0 + LOOKDEV_GRADE_TEAL * teal;
    let rgb = hsl_to_rgb(hsl);
    let rgb = rgb.map(|x| photon_gain(x, LOOKDEV_GRADE_GAIN));
    rgb.map(|x| (x * x).clamp(0.0, 1.0))
}

/// Photon's vignette at a uv in 0..1: `(16 * (u*v - u) * (u*v - v)) ^ intensity`, 1 at the centre
/// and darker toward the edges. The look-dev chain applies it after [`grade_out`], with
/// [`LOOKDEV_VIGNETTE`].
pub fn vignette(uv: [f32; 2], intensity: f32) -> f32 {
    let (u, v) = (uv[0], uv[1]);
    let x = 16.0 * (u * v - u) * (u * v - v);
    x.max(0.0).powf(intensity)
}

/// The time between frames that have no clock of their own (the bench's flight, the tests): a
/// 60 Hz frame, so that what they draw does not depend on how fast the machine is.
pub const NOMINAL_FRAME: f32 = 1.0 / 60.0;

/// What a view's exposure does in a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Metering {
    /// Moves `rate` of the way to what the image meters ([`adaptation_rate`]); 1 sets it at once.
    Adapt(f32),
    /// Stays as it is: the Reference view's, once it has [`REFERENCE_METERED_UP_TO`] samples.
    Hold,
}

impl Metering {
    fn rate(self) -> f32 {
        match self {
            Metering::Adapt(rate) => rate,
            Metering::Hold => 0.0,
        }
    }
}

/// `Post` in `post.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PostUniform {
    sizes: [u32; 4],
    stages: [u32; 4],
    params: [f32; 4],
    sigmas: [f32; 4],
    counts: [u32; 4],
    /// x is 1 when a fixed exposure is set (diagnostic, look-dev sweep), then its value in stops
    /// (log2 of the exposure); z and w unused.
    fixed: [f32; 4],
    /// Look-dev (#469): x is 1 when the light-driven exposure is on, y its base exposure in
    /// stops (log2 in U space), z the pixel trim limit in stops, w unused. All zero by default.
    look: [f32; 4],
    /// Look-dev: x is 1 when the bloom is mixed (not added), y the mix strength, z the chain
    /// (0 plain, 1 AgX + CDL + grade_out, 2 Lottes + grade_out), w the CDL power. All zero by
    /// default.
    look2: [f32; 4],
    /// Look-dev: x the CDL saturation, y the grade_out teal boost, z the grade_out gain, w the
    /// vignette intensity. All zero by default.
    look3: [f32; 4],
}

/// The images of the passes at one size, which a view of that size owns: the exposure's partial
/// sums, and the bloom's quarter-size images.
pub(crate) struct Scratch {
    size: (u32, u32),
    quarter: (u32, u32),
    /// One partial sum for each workgroup of the exposure's first pass.
    partials: wgpu::Buffer,
    partial_count: u32,
    down: Plane,
    blurred: [Plane; 3],
    bloom: Plane,
}

impl Scratch {
    /// The bloom image (`Rgba16Float`) and its size.
    pub fn bloom(&self) -> (&Plane, (u32, u32)) {
        (&self.bloom, self.quarter)
    }

    pub fn new(device: &wgpu::Device, size: (u32, u32)) -> Self {
        let quarter = (
            size.0.div_ceil(BLOOM_DOWN).max(1),
            size.1.div_ceil(BLOOM_DOWN).max(1),
        );
        let partial_count = size.0.div_ceil(EXPOSURE_TILE) * size.1.div_ceil(EXPOSURE_TILE);
        let plane = |label: &str| Plane::new(device, label, quarter, HDR_FORMAT);
        Self {
            size,
            quarter,
            partials: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("exposure partial sums"),
                size: u64::from(partial_count.max(1)) * 4,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            }),
            partial_count,
            down: plane("bloom down"),
            blurred: [
                plane("bloom blur 0"),
                plane("bloom blur 1"),
                plane("bloom blur 2"),
            ],
            bloom: plane("bloom"),
        }
    }
}

/// Which view an image is of. Each keeps an exposure of its own: the Reference view's is metered
/// on the still view it accumulates, and Primary, when the camera moves again, goes on adapting
/// from what it showed before, not from the Reference's metering of a view that has gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Exposed {
    Primary,
    Reference,
}

/// The samples after which the Reference view holds the exposure it has metered. The mean of fewer
/// is too noisy to meter (its dark pixels read as a dark scene and push the exposure up), and the
/// exposure that settles is the one of a view that has enough for the metering to be steady; from
/// there on the image converges at the exposure it has, as a settled view should.
pub const REFERENCE_METERED_UP_TO: u32 = 16;

/// The passes, and the exposure each view keeps from frame to frame.
pub(crate) struct Post {
    uniform: wgpu::Buffer,
    /// The exposure's state of each view ([`Exposed`]; `exposure_state` in `post.wgsl`): in stops,
    /// as an exposure, and whether it has been set.
    states: [wgpu::Buffer; 2],
    sampler: wgpu::Sampler,
    exposure: Pipeline,
    adapt: Pipeline,
    down: Pipeline,
    blur_h: Pipeline,
    blur_v: Pipeline,
    tone: Pipeline,
    /// How dark the sky is, 0 to 1: it lowers the grey the exposure aims at ([`grey_share`]).
    night_level: f32,
}

/// A compute pipeline and the layout of its one bind group.
struct Pipeline {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl Post {
    /// Says how dark the sky is, for the frames that follow.
    pub fn set_night_level(&mut self, level: f32) {
        self.night_level = level;
    }

    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post"),
            source: wgpu::ShaderSource::Wgsl(shaders::POST.into()),
        });
        let uniform = layout_entry(0, buffer_binding(wgpu::BufferBindingType::Uniform));
        let texture = |binding, filterable| {
            layout_entry(
                binding,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            )
        };
        let storage = |binding, format| layout_entry(binding, storage_texture(format));
        let buffer = |binding| {
            layout_entry(
                binding,
                buffer_binding(wgpu::BufferBindingType::Storage { read_only: false }),
            )
        };
        let pipeline = |name: &str, entries: &[wgpu::BindGroupLayoutEntry]| {
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(name),
                entries,
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(name),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            });
            Pipeline { pipeline, layout }
        };
        let hdr = HDR_FORMAT;
        Self {
            uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("post"),
                size: size_of::<PostUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            states: ["primary exposure state", "reference exposure state"].map(|label| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: 16,
                    usage: wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::COPY_SRC
                        | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            }),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("bloom"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            exposure: pipeline("exposure", &[uniform, texture(1, false), buffer(2)]),
            adapt: pipeline("exposure_adapt", &[uniform, buffer(2), buffer(3)]),
            down: pipeline("bloom_down", &[uniform, texture(1, false), storage(4, hdr)]),
            blur_h: pipeline(
                "bloom_h",
                &[
                    uniform,
                    texture(5, false),
                    storage(6, hdr),
                    storage(7, hdr),
                    storage(8, hdr),
                ],
            ),
            blur_v: pipeline(
                "bloom_v",
                &[
                    uniform,
                    texture(9, false),
                    texture(10, false),
                    texture(11, false),
                    storage(12, hdr),
                ],
            ),
            tone: pipeline(
                "tone",
                &[
                    uniform,
                    texture(1, false),
                    buffer(3),
                    texture(13, true),
                    layout_entry(
                        14,
                        wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    ),
                    storage(15, wgpu::TextureFormat::Rgba8Unorm),
                ],
            ),
            night_level: 0.0,
        }
    }

    /// The buffer that holds the exposure of `view` (`[stops, exposure, set]`, as `f32`s).
    pub fn state(&self, view: Exposed) -> &wgpu::Buffer {
        &self.states[view as usize]
    }

    /// Records the passes that turn the linear image `hdr` (of the size `scratch` is for) into the
    /// 8-bit image `shown`, each timed by `profiler`.
    ///
    /// `passthrough` says that `hdr` holds a debug view's colours (already encoded): they are
    /// copied as they are. `view` says whose exposure it is. `exposure` is what the exposure does
    /// this frame ([`Metering`]). `fixed_stops` is a diagnostic fixed exposure in stops (log2 of
    /// the exposure; the look-dev glow sweep), overriding auto-exposure while set. The uniforms
    /// are written when this is called.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        hdr: &Plane,
        scratch: &Scratch,
        shown: &Plane,
        stages: Stages,
        passthrough: bool,
        view: Exposed,
        exposure: Metering,
        fixed_stops: Option<f32>,
        look_dev: Option<LookDev>,
    ) {
        let (width, height) = scratch.size;
        let sigmas = bloom_sigmas(width).map(|s| s / BLOOM_DOWN as f32);
        let (look, look2, look3) = match look_dev {
            Some(dev) => {
                let chain = match dev.chain {
                    LookChain::Plain => 0.0,
                    LookChain::AgxCdl => 1.0,
                    LookChain::Lottes => 2.0,
                };
                (
                    [
                        f32::from(dev.light_ev100.is_some()),
                        dev.light_ev100.map(exposure_stops_for_ev100).unwrap_or(0.0),
                        LOOKDEV_TRIM_STOPS,
                        0.0,
                    ],
                    [
                        f32::from(dev.bloom_mix),
                        LOOKDEV_BLOOM_MIX,
                        chain,
                        LOOKDEV_CDL_POWER,
                    ],
                    [
                        LOOKDEV_CDL_SATURATION,
                        LOOKDEV_GRADE_TEAL,
                        LOOKDEV_GRADE_GAIN,
                        LOOKDEV_VIGNETTE,
                    ],
                )
            }
            None => ([0.0; 4], [0.0; 4], [0.0; 4]),
        };
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&PostUniform {
                sizes: [width, height, scratch.quarter.0, scratch.quarter.1],
                stages: [
                    // 0 is off, else the curve's number from 1.
                    if stages.tone {
                        stages.curve as u32 + 1
                    } else {
                        0
                    },
                    u32::from(stages.exposure),
                    u32::from(stages.bloom),
                    u32::from(passthrough),
                ],
                params: [
                    BLOOM_STRENGTH,
                    exposure.rate().clamp(0.0, 1.0),
                    f32::from(matches!(exposure, Metering::Hold)),
                    NEUTRAL_DESAT_KEPT,
                ],
                sigmas: [
                    sigmas[0],
                    sigmas[1],
                    sigmas[2],
                    grey_share(self.night_level),
                ],
                counts: [
                    scratch.partial_count,
                    u32::from(view == Exposed::Reference),
                    0,
                    0,
                ],
                fixed: match fixed_stops {
                    Some(stops) => [1.0, stops, 0.0, 0.0],
                    None => [0.0; 4],
                },
                look,
                look2,
                look3,
            }),
        );
        let group = |pipeline: &Pipeline, entries: &[wgpu::BindGroupEntry<'_>]| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("post"),
                layout: &pipeline.layout,
                entries,
            })
        };
        let state = &self.states[view as usize];
        if !stages.exposure || passthrough {
            // Nothing meters with the stage off or while a debug view is shown, and what the state
            // holds goes stale (the Reference view could hold, from 16 samples of another view, an
            // exposure it never metered): it is metered afresh at the next lit frame.
            queue.write_buffer(state, 0, &[0u8; 16]);
        }
        let buffer = buffer_entry;
        let view = plane_entry;
        let uniform = buffer(0, &self.uniform);
        let mut run = |name: &str,
                       pipeline: &Pipeline,
                       group: wgpu::BindGroup,
                       size: (u32, u32),
                       tile: u32| {
            let mut pass = profiler.compute_pass(encoder, name);
            pass.set_pipeline(&pipeline.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(tile), size.1.div_ceil(tile), 1);
        };
        // A debug view's colours are what they are: nothing to expose or blur.
        if !passthrough {
            if stages.exposure {
                run(
                    "exposure",
                    &self.exposure,
                    group(
                        &self.exposure,
                        &[uniform.clone(), view(1, hdr), buffer(2, &scratch.partials)],
                    ),
                    scratch.size,
                    EXPOSURE_TILE,
                );
                // One workgroup, which sums the partial sums.
                run(
                    "exposure_adapt",
                    &self.adapt,
                    group(
                        &self.adapt,
                        &[
                            uniform.clone(),
                            buffer(2, &scratch.partials),
                            buffer(3, state),
                        ],
                    ),
                    (256, 1),
                    256,
                );
            }
            if stages.bloom {
                run(
                    "bloom_down",
                    &self.down,
                    group(
                        &self.down,
                        &[uniform.clone(), view(1, hdr), view(4, &scratch.down)],
                    ),
                    scratch.quarter,
                    8,
                );
                run(
                    "bloom_h",
                    &self.blur_h,
                    group(
                        &self.blur_h,
                        &[
                            uniform.clone(),
                            view(5, &scratch.down),
                            view(6, &scratch.blurred[0]),
                            view(7, &scratch.blurred[1]),
                            view(8, &scratch.blurred[2]),
                        ],
                    ),
                    scratch.quarter,
                    8,
                );
                run(
                    "bloom_v",
                    &self.blur_v,
                    group(
                        &self.blur_v,
                        &[
                            uniform.clone(),
                            view(9, &scratch.blurred[0]),
                            view(10, &scratch.blurred[1]),
                            view(11, &scratch.blurred[2]),
                            view(12, &scratch.bloom),
                        ],
                    ),
                    scratch.quarter,
                    8,
                );
            }
        }
        run(
            "tone",
            &self.tone,
            group(
                &self.tone,
                &[
                    uniform,
                    view(1, hdr),
                    buffer(3, state),
                    view(13, &scratch.bloom),
                    wgpu::BindGroupEntry {
                        binding: 14,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    view(15, shown),
                ],
            ),
            scratch.size,
            8,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bloom_sigmas_are_the_prototypes_scaled_by_the_width_over_640() {
        // The source is the prototype's `width / 640`; the owner picked from a 1280-wide sheet.
        assert_eq!(bloom_sigmas(640), [2.5, 7.0, 18.0]);
        assert_eq!(bloom_sigmas(1280), [5.0, 14.0, 36.0]);
        assert_eq!(bloom_sigmas(2560), [10.0, 28.0, 72.0]);
    }

    #[test]
    fn the_exposure_aims_lower_the_darker_the_sky() {
        assert_eq!(grey_share(0.0), 1.0);
        assert_eq!(grey_share(1.0), NIGHT_GREY_SHARE);
        assert!(grey_share(0.5) < 1.0 && grey_share(0.5) > NIGHT_GREY_SHARE);
        assert_eq!(grey_share(-3.0), 1.0, "clamped");
        assert_eq!(grey_share(9.0), NIGHT_GREY_SHARE, "clamped");
    }

    #[test]
    fn the_exposure_puts_the_mean_at_middle_grey_within_minus_three_and_plus_five_stops() {
        // A scene whose log-average luminance is 0.36 is brought down by a stop.
        assert!((settled_exposure(0.36f32.ln()) - 0.5).abs() < 1e-6);
        assert_eq!(
            settled_exposure(1e-6f32.ln()),
            32.0,
            "a dark scene: +5 stops"
        );
        assert_eq!(
            settled_exposure(1e3f32.ln()),
            0.125,
            "a bright one: -3 stops"
        );
    }

    #[test]
    fn the_exposure_adapts_by_one_minus_e_to_the_minus_dt_over_tau() {
        assert_eq!(adaptation_rate(0.0), 0.0);
        assert!((adaptation_rate(ADAPTATION_TAU) - (1.0 - (-1.0f32).exp())).abs() < 1e-6);
        assert!(adaptation_rate(1.0 / 60.0) < adaptation_rate(1.0 / 30.0));
        assert!(adaptation_rate(1e6) > 0.999_999);
        assert_eq!(adaptation_rate(-1.0), 0.0, "time does not run backwards");
    }

    #[test]
    fn the_tone_curve_is_the_identity_less_its_toe_until_it_rolls_off_towards_one() {
        // Khronos PBR Neutral: below the start of the shoulder, the colour less the toe's offset.
        let c = neutral([0.3, 0.3, 0.3]);
        assert!(c.iter().all(|&x| (x - 0.26).abs() < 1e-6), "{c:?}");
        // Black stays black.
        assert_eq!(neutral([0.0; 3]), [0.0; 3]);
        // Monotone, and never over 1, however bright.
        let mut last = 0.0;
        for i in 0..200 {
            let v = neutral([i as f32 * 0.5; 3])[0];
            assert!(v >= last && v <= 1.0, "{i}: {v}");
            last = v;
        }
        assert!(neutral([1000.0; 3])[0] > 0.99);
        // Very bright colours desaturate towards white.
        let hot = neutral([40.0, 10.0, 2.0]);
        let cool = neutral([4.0, 1.0, 0.2]);
        assert!(hot[2] / hot[0] > cool[2] / cool[0]);
    }

    #[test]
    fn the_agx_like_curve_is_the_prototypes_at_a_few_inputs() {
        // The prototype's `agx` (bench/lookdev/post.rs of proto-148-lookdev), evaluated apart in
        // double precision.
        let cases: [([f32; 3], [f32; 3]); 6] = [
            ([0.18; 3], [0.49668, 0.49674, 0.49675]),
            ([1.0, 0.5, 0.2], [0.80099, 0.68350, 0.53879]),
            ([0.02, 0.05, 0.2], [0.20344, 0.29617, 0.52947]),
            ([8.0, 2.0, 0.5], [0.99131, 0.88655, 0.75717]),
            ([0.0; 3], [0.0; 3]),
            ([100.0; 3], [0.99841, 0.99863, 0.99864]),
        ];
        for (input, want) in cases {
            let got = agx(input);
            for c in 0..3 {
                assert!(
                    (got[c] - want[c]).abs() < 2e-4,
                    "{input:?}: {got:?} is not {want:?}"
                );
            }
        }
        // It is the encoded image itself: the curve's result is what ToneCurve shows.
        assert_eq!(ToneCurve::Agx.apply([1.0, 0.5, 0.2]), agx([1.0, 0.5, 0.2]));
    }

    #[test]
    fn the_desaturating_curve_takes_colour_toward_luminance_in_linear_light_and_keeps_grey() {
        let c = [0.6, 0.3, 0.1];
        let luminance = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let d = desaturate(c, 0.5);
        for i in 0..3 {
            assert!((d[i] - (luminance + (c[i] - luminance) * 0.5)).abs() < 1e-6);
        }
        // The luminance does not move, nothing moves at 1, everything is grey at 0, and grey stays.
        let l = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        assert!((l(d) - luminance).abs() < 1e-6);
        for (a, b) in desaturate(c, 1.0).into_iter().zip(c) {
            assert!((a - b).abs() < 1e-6);
        }
        let grey = desaturate(c, 0.0);
        assert!(grey.iter().all(|x| (x - luminance).abs() < 1e-6));
        assert_eq!(desaturate([0.4; 3], 0.3), [0.4; 3]);
        // The curve is Neutral's, then that, then sRGB: less colourful than Neutral, same order.
        let shown = ToneCurve::NeutralDesat.apply([0.9, 0.4, 0.1]);
        let plain = ToneCurve::Neutral.apply([0.9, 0.4, 0.1]);
        assert!(shown[0] - shown[2] < plain[0] - plain[2]);
        assert!(shown[0] > shown[1] && shown[1] > shown[2]);
        let want = desaturate(neutral([0.9, 0.4, 0.1]), NEUTRAL_DESAT_KEPT)
            .map(|x| crate::srgb_encode(x.clamp(0.0, 1.0)));
        assert_eq!(shown, want);
    }

    #[test]
    fn the_default_stages_are_agx_like_with_smooth_normals_and_the_face_bias() {
        let stages = Stages::default();
        assert_eq!(
            (stages.curve, stages.normal_bias, stages.smooth_normals),
            (ToneCurve::Agx, NormalBias::Face, true)
        );
        assert_eq!(NormalBias::Face.weight(), 0.25);
        assert_eq!(NormalBias::None.weight(), 0.0);
        for curve in ToneCurve::ALL {
            assert_eq!(ToneCurve::from_slug(curve.slug()), Some(curve));
        }
    }

    #[test]
    fn the_light_ev100_is_about_15_6_at_noon_and_clamps_night_and_midday() {
        // Full white sun overhead with no sky: L_ref = 0.18 * 4.87 U * 7200 cd/m2 = 6311 cd/m2,
        // EV100 = log2(6311 * 100 / 12.5) = 15.62.
        let raw = ev100_from_light(4.87, 0.0, 1.0);
        assert!((raw - 15.62).abs() < 0.02, "{raw}");
        // At noon 60 degrees elevation with a sky of 0.9 U (about 18% of the sun), ~15.7.
        let raw = ev100_from_light(4.87, 0.9, 60f32.to_radians().sin());
        assert!((raw - 15.70).abs() < 0.03, "{raw}");
        // The +0.5 EV compensation is a decrease of EV100 (more exposure).
        assert!((compensate_ev100(raw) - (raw - 0.5)).abs() < 1e-6);
        assert_eq!(compensate_ev100(-10.0), LOOKDEV_EV100_MIN);
        assert_eq!(compensate_ev100(30.0), LOOKDEV_EV100_MAX);
        // A sun below the horizon contributes nothing; only the sky does.
        assert!(ev100_from_light(4.87, 0.0, -0.2) < -20.0);
        assert!(ev100_from_light(4.87, 0.5, -0.2) > ev100_from_light(4.87, 0.0, -0.2));
    }

    #[test]
    fn the_ev100_unit_conversion_exposes_the_noon_scene_at_physical_scale() {
        // Fixed EV100 15: exposure = 1 / (1.2 * 2^15) in cd-space; in U-space (1 U = 7200 cd/m2)
        // exposure_U = 7200 / (1.2 * 2^15) = 0.1831, stops = -2.449.
        let stops = exposure_stops_for_ev100(15.0);
        assert!((stops - (-2.449_254)).abs() < 1e-4, "{stops}");
        let exposure = stops.exp2();
        assert!((exposure - 0.183_105).abs() < 1e-4, "{exposure}");
        // The sunlit white at noon is 4.87 U, and a sunlit 18% grey card facing the sun is 0.18
        // of that: 0.89 white and 0.16 grey before the tone curve, near middle grey 0.18.
        let white = 4.87 * exposure;
        let grey = 0.18 * white;
        assert!((white - 0.891_7).abs() < 0.005, "{white}");
        assert!((grey - 0.160_5).abs() < 0.005, "{grey}");
        assert!(grey > 0.14 && grey < 0.19);
        // The old cd-space formula applied to U-space light gave 1.24e-4, about 1475x too dark.
        let old_exposure = -(15.0f32 + 1.2f32.log2());
        let old_grey = 0.18 * 4.87 * old_exposure.exp2();
        assert!(old_grey < 0.001 && grey / old_grey > 1000.0);
    }

    #[test]
    fn lottes_puts_the_midpoint_at_mid_out_and_hits_white_at_hdr_max() {
        let mid = lottes([0.26; 3]);
        for x in mid {
            assert!((x - 0.32).abs() < 1e-5, "{mid:?}");
        }
        let white = lottes([8.0; 3]);
        for x in white {
            assert!((x - 1.0).abs() < 1e-5, "{white:?}");
        }
        assert_eq!(lottes([0.0; 3]), [0.0; 3]);
        let mut last = 0.0;
        for i in 0..200 {
            let v = lottes([i as f32 * 0.1; 3])[0];
            assert!(v >= last && v <= 1.0, "{i}: {v}");
            last = v;
        }
        // The C chain: Lottes and grade_out in linear display space, then the sRGB encode of
        // Photon's framebuffer (the renderer's `shown` is display-encoded), at mid-grey 0.18.
        let graded = grade_out(lottes([0.18; 3]));
        let shown = crate::srgb_encode(graded[0] * vignette([0.5, 0.5], LOOKDEV_VIGNETTE));
        assert!((shown - 0.516).abs() < 0.01, "{shown}");
    }

    #[test]
    fn the_cdl_takes_power_then_saturation_about_luminance() {
        // Grey only sees the power: 0.5^1.2 = 0.435275.
        let grey = cdl([0.5; 3]);
        let want = 0.5f32.powf(LOOKDEV_CDL_POWER);
        for x in grey {
            assert!((x - want).abs() < 1e-6, "{grey:?}");
        }
        // Saturation scales the distance from Rec.709 luminance of the powered colour.
        let c = [0.6f32, 0.4, 0.4];
        let p = c.map(|x| x.powf(LOOKDEV_CDL_POWER));
        let l = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
        let got = cdl(c);
        for i in 0..3 {
            let want = l + (p[i] - l) * LOOKDEV_CDL_SATURATION;
            assert!((got[i] - want).abs() < 1e-6, "{got:?}");
        }
        // Clamped to 0..1.
        assert!(
            cdl([1.0, 0.0, 0.0])
                .iter()
                .all(|&x| (0.0..=1.0).contains(&x))
        );
    }

    #[test]
    fn grade_out_keeps_grey_at_the_fixed_point_and_boosts_teal_in_sqrt_space() {
        // 0.25 is fixed: sqrt(0.25) = 0.5, where Photon's symmetric gain is 0.5, and grey has no
        // hue to boost, so squaring returns 0.25.
        let grey = grade_out([0.25; 3]);
        for x in grey {
            assert!((x - 0.25).abs() < 1e-5, "{grey:?}");
        }
        // A teal at hue 210 degrees in sqrt space: [0.0625, 0.25, 0.5625] has sqrt [0.25, 0.5,
        // 0.75], hue 210, S 0.5, L 0.5. Evaluated apart in double precision.
        let teal = grade_out([0.0625, 0.25, 0.5625]);
        let want = [0.036_498, 0.224_471, 0.575_346];
        for i in 0..3 {
            assert!((teal[i] - want[i]).abs() < 2e-4, "{teal:?} is not {want:?}");
        }
        // More saturated than the unboosted hue (its red dropped from 0.0583 to 0.0365).
        assert!(teal[0] < 0.05);
        // Warm colours outside the teal range are toned by the gain only: orange at ~26 degrees.
        let warm = grade_out([0.5, 0.2, 0.1]);
        let want = [0.510_989, 0.197_781, 0.095_522];
        for i in 0..3 {
            assert!((warm[i] - want[i]).abs() < 2e-4, "{warm:?} is not {want:?}");
        }
        // A grey above the fixed point gets the S-curve gain: 0.9 -> 0.9105.
        let bright = grade_out([0.9; 3]);
        for x in bright {
            assert!((x - 0.910_506).abs() < 2e-4, "{bright:?}");
        }
        // Everything stays in 0..1.
        for c in [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [1.0, 0.0, 1.0]] {
            assert!(grade_out(c).iter().all(|&x| (0.0..=1.0).contains(&x)));
        }
    }

    #[test]
    fn the_vignette_is_one_at_the_centre_and_falls_toward_the_edges() {
        let centre = vignette([0.5, 0.5], LOOKDEV_VIGNETTE);
        assert!((centre - 1.0).abs() < 1e-6, "{centre}");
        let near = vignette([0.45, 0.45], LOOKDEV_VIGNETTE);
        let edge = vignette([0.05, 0.05], LOOKDEV_VIGNETTE);
        assert!(near < 1.0 && near > edge && edge > 0.0, "{near}, {edge}");
        assert_eq!(vignette([0.0, 0.5], LOOKDEV_VIGNETTE), 0.0);
    }
}
