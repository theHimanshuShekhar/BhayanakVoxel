//! The art direction's display transform (#202, the owner's picks of #148): auto-exposure, bloom
//! and the tone curve, run on the linear HDR image of a view. The CPU side of
//! `shaders/post.wgsl`, which says what each pass does.
//!
//! It runs on both views' images (ADR 0005): Primary's lit image before the upscaler, and the
//! Reference view's mean (as a copy of it, never the accumulation itself) before the copy to the
//! window. It lights nothing and changes nothing a view accumulates, and each stage can be
//! switched off ([`Stages`]), so that the dev can see what it does.
//!
//! The chain is `docs/look.md`'s (#486), and the maths of the approved look sheet (#469):
//! - **Camera exposure:** set by the light ([`crate::camera_exposure`]), trimmed by the pixels'
//!   log-average luminance to middle grey 0.18, adapting in stops with `k = 1 - e^(-dt / tau)`,
//!   tau 2.5 s. Each view has an exposure of its own. The Reference view's still frames use the
//!   settled one (`k = 1`), metered on the mean's 4 x 4 boxes and held from
//!   [`REFERENCE_METERED_UP_TO`] samples.
//! - **Bloom:** [`BLOOM_MIX`] of the image blurred at three scales, mixed into the image. The
//!   Gaussians' standard deviations are `[2.5, 7, 18] * width / 640` pixels of the image they are
//!   of: 5, 14 and 36 px of a 1280-wide image and 10, 28 and 72 px of a 2560-wide one. The blurs are
//!   made at a quarter of the size, so that the widest costs 109 taps and not 433.
//! - **Tone:** the Lottes curve ([`lottes`]), then the Grade ([`grade`], which lifts the shadows by
//!   [`GRADE_LIFT`] wherever daylight reaches) and one sRGB encode.

use bytemuck::{Pod, Zeroable};

use wgpu::util::DeviceExt;

use crate::camera_exposure;
use crate::night;
use crate::profiler::Profiler;
use crate::shaders;
use crate::tracer::{
    Plane, buffer_binding, buffer_entry, layout_entry, plane_entry, storage_texture,
};

/// Format of the linear HDR images that the kernels draw and this transform reads.
pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// How much of the image the bloom takes the place of.
pub const BLOOM_MIX: f32 = 0.03;
/// The bloom's three Gaussians, as standard deviations in pixels of an image 640 wide.
pub const BLOOM_SIGMAS: [f32; 3] = [2.5, 7.0, 18.0];
/// The width that [`BLOOM_SIGMAS`] are for.
pub const BLOOM_WIDTH: f32 = 640.0;
/// How much smaller than the image the blurs are made, along each axis.
const BLOOM_DOWN: u32 = 4;

/// The grey that auto-exposure puts the scene's mean at.
pub const MIDDLE_GREY: f32 = 0.18;
/// The time constant of the exposure's adaptation, in seconds.
pub const ADAPTATION_TAU: f32 = 2.5;

/// The workgroup size of the exposure's first pass, in each direction (`exposure` in `post.wgsl`).
const EXPOSURE_TILE: u32 = 16;

/// The stages of the art direction that can be switched off, for comparison. All on is the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stages {
    /// The tone curve and the Grade. Off, light above 1 is white, as before #202.
    pub tone: bool,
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
            normal_bias: NormalBias::Face,
            exposure: true,
            bloom: true,
            smooth_normals: true,
        }
    }
}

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

/// The standard deviations, in pixels of an image `width` wide, of the bloom's three blurs.
pub fn bloom_sigmas(width: u32) -> [f32; 3] {
    BLOOM_SIGMAS.map(|s| s * width as f32 / BLOOM_WIDTH)
}

/// The share of the way to the settled exposure that `dt` seconds covers: `1 - e^(-dt / tau)`.
pub fn adaptation_rate(dt: f32) -> f32 {
    1.0 - (-dt.max(0.0) / ADAPTATION_TAU).exp()
}

/// The Lottes curve's contrast, shoulder, the most light it holds, and the grey it takes to what
/// grey (the look sheet's, #469).
pub const LOTTES_A: f32 = 1.5;
pub const LOTTES_D: f32 = 0.91;
pub const LOTTES_HDR_MAX: f32 = 8.0;
pub const LOTTES_MID_IN: f32 = 0.26;
pub const LOTTES_MID_OUT: f32 = 0.32;

/// How much more saturated the Grade makes the hues of skies and water, the hue (degrees) and how
/// far from it that reaches.
pub const GRADE_TEAL: f32 = 0.10;
pub const GRADE_TEAL_HUE: f32 = 210.0;
pub const GRADE_TEAL_HUE_HALF_WIDTH: f32 = 20.0;
/// The Grade's gain: darks a little darker and lights a little lighter, the middle where it was.
pub const GRADE_GAIN: f32 = 1.05;
/// How much the corners are darkened.
pub const GRADE_VIGNETTE: f32 = 0.05;
/// The shadow lift, applied last in square-root space: `v + LIFT * (1 - v)^4`, so that it is all but
/// gone by the middle tones. It is the daylight's, faded out with the sky share: an unlit cave stays
/// black (#486).
pub const GRADE_LIFT: f32 = 0.03;
/// The shadow lift the full night adds to [`GRADE_LIFT`], outdoors: a trunk that stands against
/// the Moon reads as a dark trunk and not as a hole in the picture (#490).
pub const NIGHT_LIFT: f32 = 0.04;

/// The shadow lift of each channel: `daylight` of it, with `night` of the night's
/// ([`night::grade_weight`]), `muted` of which is as silver-blue as [`NIGHT_COOL`].
pub fn shadow_lift(daylight: f32, night: f32, muted: f32) -> [f32; 3] {
    NIGHT_COOL.map(|c| daylight * (GRADE_LIFT + NIGHT_LIFT * (night + muted * (c.sqrt() - 1.0))))
}

/// How much of the shadow lift there is with the camera `height` metres above the ground, under
/// air `top_height` metres high: all of it on the ground, none from the top of the air up, where
/// nothing scatters light into the dark and space is black.
pub fn lift_in_the_air(height: f32, top_height: f32) -> f32 {
    let x = (height / top_height).clamp(0.0, 1.0);
    1.0 - x * x * (3.0 - 2.0 * x)
}

// The Golden hour's values are this ticket's first choice and want approval by eye. They are all
// here, and `post.wgsl`'s constants are kept to them by a test.
/// The Golden hour's white balance: what the light in the camera is multiplied by.
pub const GOLDEN_BALANCE: [f32; 3] = [0.98, 1.0, 0.95];
/// The Golden hour's slope: what the graded image is multiplied by, in square-root space. With the
/// balance it makes the Golden hour clearly warm, rock in shade included, and no brighter: fitted to
/// the look picked from mock-ups (#486).
pub const GOLDEN_SLOPE: [f32; 3] = [1.175, 0.99, 0.81];
/// The sun's elevations, in degrees, between which the Golden hour is in full, and those at which
/// it has gone: from [`GOLDEN_FULL_DEGREES`] it fades out upwards to [`GOLDEN_NONE_ABOVE_DEGREES`]
/// (noon is exactly neutral), and downwards from the horizon to [`GOLDEN_NONE_BELOW_DEGREES`].
pub const GOLDEN_FULL_DEGREES: [f32; 2] = [0.0, 10.0];
pub const GOLDEN_NONE_BELOW_DEGREES: f32 = -6.0;
pub const GOLDEN_NONE_ABOVE_DEGREES: f32 = 30.0;

/// How much of the Golden hour there is with the sun `elevation_degrees` over the horizon, 0 to 1.
pub fn golden_hour(elevation_degrees: f32) -> f32 {
    let [from, to] = GOLDEN_FULL_DEGREES;
    smoothstep(GOLDEN_NONE_BELOW_DEGREES, from, elevation_degrees)
        * (1.0 - smoothstep(to, GOLDEN_NONE_ABOVE_DEGREES, elevation_degrees))
}

/// How far the sky's light on land is mixed toward its own luminance by day (#651): a surface lit
/// by the blue sky alone, shaded rock above all, then reads as rock and not as water. None up to
/// the Golden hour's full elevation, all of it from where the Golden hour has gone, so dusk and
/// night keep their colours.
pub const CALM_SKY: f32 = 0.65;

pub fn calm_sky(elevation_degrees: f32) -> f32 {
    CALM_SKY
        * smoothstep(
            GOLDEN_FULL_DEGREES[1],
            GOLDEN_NONE_ABOVE_DEGREES,
            elevation_degrees,
        )
}

fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Lottes's curve on each channel of a linear colour (the CPU twin of `lottes` in `post.wgsl`):
/// linear display light, 0 to 1.
pub fn lottes(colour: [f32; 3]) -> [f32; 3] {
    let (a, ad) = (LOTTES_A, LOTTES_A * LOTTES_D);
    let (max_a, max_ad) = (LOTTES_HDR_MAX.powf(a), LOTTES_HDR_MAX.powf(ad));
    let (mid_a, mid_ad) = (LOTTES_MID_IN.powf(a), LOTTES_MID_IN.powf(ad));
    let denom = (max_ad - mid_ad) * LOTTES_MID_OUT;
    let b = (max_a * LOTTES_MID_OUT - mid_a) / denom;
    let c = (max_ad * mid_a - max_a * mid_ad * LOTTES_MID_OUT) / denom;
    colour.map(|x| {
        let x = x.max(1e-10);
        (x.powf(a) / (x.powf(ad) * b + c)).clamp(0.0, 1.0)
    })
}

/// Hue (0 to 1), saturation and value.
fn rgb_to_hsv([r, g, b]: [f32; 3]) -> [f32; 3] {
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
    let d = q[0] - q[3].min(q[1]);
    [
        (q[2] + (q[3] - q[1]) / (6.0 * d + 1e-6)).abs(),
        d / (q[0] + 1e-6),
        q[0],
    ]
}

fn hsv_to_rgb([h, s, v]: [f32; 3]) -> [f32; 3] {
    let (s, v) = (s.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
    [1.0, 2.0 / 3.0, 1.0 / 3.0].map(|k| {
        let p = ((h + k).fract() * 6.0 - 3.0).abs();
        v * (1.0 - s + (p - 1.0).clamp(0.0, 1.0) * s)
    })
}

/// The Grade on a linear display colour, with `golden` of the Golden hour and `daylight` of the
/// shadow lift ([`crate::camera_exposure::daylight_weight`]; 1 in the open), the CPU twin of `grade`
/// in `post.wgsl`. With no Golden hour, a grey stays grey: nothing is tinted.
pub fn grade(colour: [f32; 3], golden: f32, daylight: f32) -> [f32; 3] {
    lifted_grade(colour, golden, shadow_lift(daylight, 0.0, 0.0))
}

fn lifted_grade(colour: [f32; 3], golden: f32, lift: [f32; 3]) -> [f32; 3] {
    let rgb: [f32; 3] = std::array::from_fn(|c| {
        (colour[c].clamp(0.0, 1.0).sqrt() * (1.0 + (GOLDEN_SLOPE[c] - 1.0) * golden)).min(1.0)
    });
    let mut hsv = rgb_to_hsv(rgb);
    if hsv[1] >= 1e-2 && hsv[2] >= 1e-2 {
        let wrapped =
            ((hsv[0] * 360.0 - GRADE_TEAL_HUE + 180.0) / 360.0).rem_euclid(1.0) * 360.0 - 180.0;
        let d = wrapped.abs() / GRADE_TEAL_HUE_HALF_WIDTH;
        if d <= 1.0 {
            hsv[1] *= 1.0 + GRADE_TEAL * (1.0 - d * d * (3.0 - 2.0 * d));
        }
    }
    let gain = |x: f32| {
        if x < 0.5 {
            0.5 * (2.0 * x).max(0.0).powf(GRADE_GAIN)
        } else {
            1.0 - 0.5 * (2.0 * (1.0 - x)).max(0.0).powf(GRADE_GAIN)
        }
    };
    let rgb = hsv_to_rgb(hsv);
    std::array::from_fn(|c| {
        let g = gain(rgb[c]);
        let lifted = g + lift[c] * (1.0 - g).powi(4);
        (lifted * lifted).clamp(0.0, 1.0)
    })
}

/// How much the image is darkened at (u, v), each 0 to 1.
pub fn vignette(u: f32, v: f32) -> f32 {
    (16.0 * (u * v - u) * (u * v - v))
        .max(0.0)
        .powf(GRADE_VIGNETTE)
}

/// How silver-blue a dim thing is seen (luminance 1), and the linear, exposed luminances between
/// which a thing stops being dim: moonlit ground is far under the first, the ground a few metres
/// from a lamp over the second.
pub const NIGHT_COOL: [f32; 3] = [0.83, 1.01, 1.40];
pub const NIGHT_DIM: [f32; 2] = [0.04, 0.25];
/// [`NIGHT_COOL`] and [`NIGHT_DIM`] for land where all the night's light is the Moon's: bluer, as
/// the air reddens the Moon's light first, and reaching the ground under a high full Moon. The sky
/// and the stars do not take them.
pub const MOONLIT_COOL: [f32; 3] = [0.64, 1.015, 1.92];
pub const MOONLIT_DIM: [f32; 2] = [0.3, 0.9];

/// The night Grade's ground on a linear, exposed `colour`, `weight` of it (the CPU twin of
/// `night_mute` in `post.wgsl`): dim things go toward a silver-blue of their own luminance, as eyes
/// see by a Moon, and lit things keep their colour. Nothing is done at weight 0, and black stays
/// black.
pub fn night_mute(colour: [f32; 3], weight: f32, moonlit: f32) -> [f32; 3] {
    let y = 0.2126 * colour[0] + 0.7152 * colour[1] + 0.0722 * colour[2];
    let toward = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let dim: [f32; 2] =
        std::array::from_fn(|i| toward(NIGHT_DIM[i], MOONLIT_DIM[i], moonlit.clamp(0.0, 1.0)));
    let k = weight * (1.0 - smoothstep(dim[0], dim[1], y));
    std::array::from_fn(|c| {
        toward(
            colour[c],
            y * toward(NIGHT_COOL[c], MOONLIT_COOL[c], moonlit),
            k,
        )
    })
}

/// What the display chain shows of a linear, exposed `colour` at (u, v) of the image ([`night_mute`]
/// comes before it, and is nothing by day), with
/// `golden` of the Golden hour and `daylight` of the shadow lift (the CPU twin of `tone` in
/// `post.wgsl`), as 0..1 encoded values.
pub fn display(colour: [f32; 3], golden: f32, daylight: f32, (u, v): (f32, f32)) -> [f32; 3] {
    let balanced =
        std::array::from_fn(|c| colour[c].max(0.0) * (1.0 + (GOLDEN_BALANCE[c] - 1.0) * golden));
    let dark = vignette(u, v);
    grade(lottes(balanced), golden, daylight)
        .map(|x| crate::srgb_encode((x * dark).clamp(0.0, 1.0)))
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
    camera: [f32; 4],
    light: [f32; 4],
    dusk: [f32; 4],
}

/// How far the evening has to be for the highlights to close the camera in full ([`night::dusk`]).
const HIGHLIGHTS_FULL_AT_DUSK: f32 = 0.3;

/// The bins of the histogram of the bright pixels that `post.wgsl` meters (`HIGHLIGHT_BINS`).
const HIGHLIGHT_BINS: u64 = 32;

/// The light the camera is in, for the frames that follow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CameraLight {
    /// The EV100 of the light outdoors ([`camera_exposure::outdoor_ev100`]), or none for a look with
    /// no atmosphere, whose light is in no physical unit: the pixels alone meter it, within
    /// [`METERED_ALONE_STOPS`].
    pub ev100: Option<f32>,
    /// [`CameraLight::ev100`] with no twilight fade ([`crate::night::twilight`]): what a running
    /// clock's light is watched for a jump by ([`crate::light_watch`]).
    pub unfaded_ev100: Option<f32>,
    /// What the light asks in precision ([`camera_exposure::light_precision`]).
    pub precision: f32,
    /// How much of the night Grade there is ([`night::grade_weight`]).
    pub night: f32,
    /// The night Grade's strength and the night limit ([`night::NightLook`]).
    pub look: night::NightLook,
    /// The Moon's share of the night's light ([`camera_exposure::moon_share`]) times the look's
    /// `moon_tint`, coming in with the night and gone from space: how far the land's tint goes
    /// toward the moonlit one.
    pub moonlit: f32,
    /// How far the evening is from day to night ([`night::dusk`]), 0 by day.
    pub dusk: f32,
    /// How many stops the light outdoors is above the night's own
    /// ([`camera_exposure::stops_above_night`]).
    pub above_night: f32,
    /// How much of the Golden hour there is ([`golden_hour`]).
    pub golden: f32,
    /// How far the sky's light on land is mixed toward its own luminance ([`calm_sky`]).
    pub calm_sky: f32,
    /// How far the pixels may open the camera past the setting, in stops
    /// ([`camera_exposure::trim_up_stops`]).
    pub trim_up: f32,
    /// How far they may close it below the setting ([`camera_exposure::trim_down_stops`]).
    pub trim_down: f32,
    /// How much of the shadow lift there is at the camera's height ([`lift_in_the_air`]), and how
    /// much black pixels count in the metering.
    pub lift: f32,
    /// The stops of pre-exposure the frame's half-float images are stored at
    /// ([`camera_exposure::pre_exposure_stops`]).
    pub pre_exposure: u32,
}

impl Default for CameraLight {
    /// A clear noon.
    fn default() -> Self {
        Self {
            ev100: Some(14.85),
            unfaded_ev100: Some(14.85),
            precision: 1.0,
            night: 0.0,
            look: night::NightLook::default(),
            moonlit: 0.0,
            dusk: 0.0,
            above_night: 0.0,
            golden: 0.0,
            calm_sky: 0.0,
            trim_up: camera_exposure::TRIM_UP_STOPS,
            trim_down: camera_exposure::TRIM_DOWN_STOPS,
            lift: 1.0,
            pre_exposure: 0,
        }
    }
}

/// The stops the exposure can take with no physical light to start from.
const METERED_ALONE_STOPS: [f32; 2] = [-3.0, 5.0];

impl CameraLight {
    /// How far the pixels may close the camera below the setting, in stops (the uniform's
    /// `params.w`).
    fn trim_down(&self) -> f32 {
        match self.ev100 {
            Some(_) => self.trim_down,
            None => {
                let [low, high] = METERED_ALONE_STOPS;
                (high - low) / 2.0
            }
        }
    }

    /// The uniform's `dusk`: how far the evening is, the stops that show what is there now as
    /// bright as the night will, and how much the highlights close the camera.
    fn evening(&self) -> [f32; 4] {
        if self.ev100.is_none() {
            return [0.0; 4];
        }
        let night = camera_exposure::exposure_stops_for_ev100(self.look.limit_ev100);
        let x = (self.dusk / HIGHLIGHTS_FULL_AT_DUSK).clamp(0.0, 1.0);
        [
            self.dusk,
            night - self.above_night,
            x * x * (3.0 - 2.0 * x),
            0.0,
        ]
    }

    /// The uniform's `camera`: the stops the light outdoors asks for, the night limit's, the
    /// brightest light's and how far the pixels may open past the setting (`post.wgsl` narrows
    /// them by the sky share).
    fn window(&self) -> [f32; 4] {
        match self.ev100 {
            Some(ev100) => [
                camera_exposure::exposure_stops_for_ev100(ev100),
                camera_exposure::exposure_stops_for_ev100(self.look.limit_ev100),
                camera_exposure::exposure_stops_for_ev100(camera_exposure::EV100_CEILING),
                self.trim_up,
            ],
            None => {
                let [low, high] = METERED_ALONE_STOPS;
                [(low + high) / 2.0, high, low, (high - low) / 2.0]
            }
        }
    }
}

/// The images of the passes at one size, which a view of that size owns: the exposure's partial
/// sums, and the bloom's quarter-size images.
pub(crate) struct Scratch {
    size: (u32, u32),
    quarter: (u32, u32),
    /// One partial sum for each workgroup of the exposure's first pass.
    partials: wgpu::Buffer,
    partial_count: u32,
    /// The histogram of the bright pixels, which the second pass empties.
    highlights: wgpu::Buffer,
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
                size: u64::from(partial_count.max(1)) * 8,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            }),
            partial_count,
            highlights: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("exposure highlights"),
                // A count and a sum for each bin.
                size: HIGHLIGHT_BINS * 2 * 4,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            }),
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
/// there on the image converges at the exposure it has, as a settled view should. A sunlit view is
/// steady within a few samples, but a cave that only a far mouth lights is mostly black for
/// hundreds: the crystal cave at noon opened 1.5 stops too far when it was held from 16, and is
/// within 0.05 stops of its converged mean from 1024 (#490).
pub const REFERENCE_METERED_UP_TO: u32 = 1024;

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
    /// The light the camera is in.
    light: CameraLight,
    /// The share of the sky the camera sees, which the tracer's probe writes (`sky_probe.wgsl`):
    /// all of it until it has.
    sky_share: wgpu::Buffer,
}

/// A compute pipeline and the layout of its one bind group.
struct Pipeline {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl Post {
    /// Says what light the camera is in, for the frames that follow.
    pub fn set_light(&mut self, light: CameraLight) {
        self.light = light;
    }

    /// The light last given to [`Post::set_light`].
    pub fn light(&self) -> CameraLight {
        self.light
    }

    /// The buffer of the sky's share that the camera sees (its first `f32`).
    pub fn sky_share(&self) -> &wgpu::Buffer {
        &self.sky_share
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
        let read = |binding| {
            layout_entry(
                binding,
                buffer_binding(wgpu::BufferBindingType::Storage { read_only: true }),
            )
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
            exposure: pipeline(
                "exposure",
                &[uniform, texture(1, false), buffer(2), read(16), buffer(17)],
            ),
            adapt: pipeline(
                "exposure_adapt",
                &[uniform, buffer(2), buffer(3), read(16), buffer(17)],
            ),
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
                    read(16),
                ],
            ),
            light: CameraLight::default(),
            // All sky until the probe has looked.
            sky_share: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("sky share"),
                contents: bytemuck::cast_slice(&[1.0f32, 0.0, 0.0, 0.0]),
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
            }),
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
    /// this frame ([`Metering`]). The uniforms are written when this is called.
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
        // The stops of pre-exposure that `hdr` holds its light at.
        pre_exposure: u32,
    ) {
        let (width, height) = scratch.size;
        let sigmas = bloom_sigmas(width).map(|s| s / BLOOM_DOWN as f32);
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&PostUniform {
                sizes: [width, height, scratch.quarter.0, scratch.quarter.1],
                stages: [
                    u32::from(stages.tone),
                    u32::from(stages.exposure),
                    u32::from(stages.bloom),
                    u32::from(passthrough),
                ],
                params: [
                    BLOOM_MIX,
                    exposure.rate().clamp(0.0, 1.0),
                    f32::from(matches!(exposure, Metering::Hold)),
                    self.light.trim_down(),
                ],
                sigmas: [sigmas[0], sigmas[1], sigmas[2], self.light.lift],
                counts: [
                    scratch.partial_count,
                    u32::from(view == Exposed::Reference),
                    // What a read of `hdr` is multiplied by to be light again (an f32's bits).
                    camera_exposure::pre_exposure_scale(pre_exposure)
                        .recip()
                        .to_bits(),
                    0,
                ],
                camera: self.light.window(),
                light: [
                    self.light.night * self.light.look.mute,
                    self.light.night,
                    camera_exposure::OPEN_SKY_SHARE,
                    self.light.golden,
                ],
                dusk: {
                    let mut dusk = self.light.evening();
                    dusk[3] = self.light.moonlit;
                    dusk
                },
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
                        &[
                            uniform.clone(),
                            view(1, hdr),
                            buffer(2, &scratch.partials),
                            buffer(16, &self.sky_share),
                            buffer(17, &scratch.highlights),
                        ],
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
                            buffer(16, &self.sky_share),
                            buffer(17, &scratch.highlights),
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
                    buffer(16, &self.sky_share),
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
    fn the_shadow_lift_is_whole_on_the_ground_and_gone_where_the_air_ends() {
        let top = 31_250.0;
        assert_eq!(lift_in_the_air(-50.0, top), 1.0);
        assert_eq!(lift_in_the_air(0.0, top), 1.0);
        // The highest peaks keep all but a few hundredths of it.
        assert!(lift_in_the_air(3_000.0, top) > 0.95);
        assert_eq!(lift_in_the_air(top, top), 0.0);
        assert_eq!(lift_in_the_air(80_000.0, top), 0.0);
        let mut before = 1.0;
        for step in 1..=100 {
            let now = lift_in_the_air(top * step as f32 / 100.0, top);
            assert!(now < before && before - now < 0.02, "{before} to {now}");
            before = now;
        }
    }

    /// The bits of `v` as a 16-bit float: 0, a normal one, or not a number.
    fn half_bits(v: f32) -> u16 {
        if v.is_nan() {
            0x7e00
        } else if v == 0.0 {
            0
        } else {
            ((v.to_bits() >> 13) - ((127 - 15) << 10)) as u16
        }
    }

    /// The stops metered on 64 x 64 pixels in the open under `light`: of each 16 in a row, the first
    /// `black` are black (every other one is not a number), and the rest grey of `lit`.
    fn metered(light: CameraLight, black: usize, lit: f32, view: Exposed) -> f32 {
        let pixel = |k: usize| match (k % 16 < black, k % 2) {
            (true, 0) => 0.0,
            (true, _) => f32::NAN,
            (false, _) => lit,
        };
        metered_frame(light, pixel, view)
    }

    /// The stops metered on a 64 x 64 frame of greys, `pixel` by its place, in the open, stored at
    /// `light`'s pre-exposure as the game stores them.
    fn metered_frame(light: CameraLight, pixel: impl Fn(usize) -> f32, view: Exposed) -> f32 {
        const SIZE: (u32, u32) = (64, 64);
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .unwrap();
        let hdr = Plane::new(&device, "hdr", SIZE, HDR_FORMAT);
        let pixels: Vec<u16> = (0..SIZE.0 as usize * SIZE.1 as usize)
            .flat_map(|k| {
                let value = pixel(k) * camera_exposure::pre_exposure_scale(light.pre_exposure);
                [value, value, value, 1.0].map(half_bits)
            })
            .collect();
        queue.write_texture(
            hdr.texture.as_image_copy(),
            bytemuck::cast_slice(&pixels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIZE.0 * 8),
                rows_per_image: None,
            },
            hdr.texture.size(),
        );
        let shown = Plane::new(&device, "shown", SIZE, wgpu::TextureFormat::Rgba8Unorm);
        let scratch = Scratch::new(&device, SIZE);
        let mut post = Post::new(&device);
        post.set_light(light);
        let mut encoder = device.create_command_encoder(&Default::default());
        post.encode(
            &device,
            &queue,
            &mut Profiler::new(&device, &queue),
            &mut encoder,
            &hdr,
            &scratch,
            &shown,
            Stages {
                exposure: true,
                ..Stages::NONE
            },
            false,
            view,
            Metering::Adapt(1.0),
            light.pre_exposure,
        );
        let bytes = crate::read_buffer(&device, &queue, encoder, post.state(view), 16);
        f32::from_le_bytes(bytes[..4].try_into().unwrap())
    }

    #[test]
    fn black_pixels_open_the_camera_a_little_on_the_ground_and_not_at_all_in_space() {
        let noon = CameraLight::default();
        let [setting, _, _, up] = noon.window();
        let sunlit = 0.18 * (-setting).exp2();
        let near = |got: f32, want: f32| assert!((got - want).abs() < 0.02, "{got}, not {want}");
        near(metered(noon, 0, sunlit, Exposed::Primary), setting);
        near(metered(noon, 16, sunlit, Exposed::Primary), setting + up);
        // A quarter black: each asks for the most there is and three stops, so together for 2.
        near(metered(noon, 4, sunlit, Exposed::Primary), setting + 2.0);
        near(metered(noon, 4, 0.0, Exposed::Reference), setting + up);

        // Space over the dawn: the sunlit face on a sixteenth of the picture.
        let dawn = CameraLight {
            ev100: Some(5.0),
            unfaded_ev100: Some(5.0),
            trim_down: camera_exposure::trim_down_stops(5.0, 0.0),
            lift: 0.0,
            ..noon
        };
        near(metered(dawn, 15, sunlit, Exposed::Primary), setting);
        // Nothing but space: all the way open.
        near(
            metered(dawn, 16, 0.0, Exposed::Primary),
            dawn.window()[0] + up,
        );
    }

    /// A light of EV100 `ev100` with the evening `dusk` of the way to night and `above_night` stops
    /// over the night's own.
    fn evening(ev100: f32, dusk: f32, above_night: f32) -> CameraLight {
        CameraLight {
            ev100: Some(ev100),
            unfaded_ev100: Some(ev100),
            dusk,
            above_night,
            trim_up: camera_exposure::TRIM_UP_NIGHT_STOPS,
            // A night's light is too dim for half floats as it is.
            pre_exposure: camera_exposure::PRE_EXPOSURE_MAX_STOPS,
            ..CameraLight::default()
        }
    }

    #[test]
    fn the_evening_goes_from_the_days_exposure_to_what_the_night_will_show() {
        let near = |got: f32, want: f32| assert!((got - want).abs() < 0.02, "{got}, not {want}");
        let night = camera_exposure::exposure_stops_for_ev100(camera_exposure::NIGHT_LIMIT_EV100);
        let [setting, ..] = evening(5.0, 0.0, 0.0).window();
        // A grey ground, which the camera of the day puts at middle grey.
        let lit = 0.18 * (-setting).exp2();
        let at = |dusk| metered(evening(5.0, dusk, 10.0), 0, lit, Exposed::Primary);
        near(at(0.0), setting);
        // By night the same ground will be ten stops darker, at the night limit's exposure: the
        // camera goes there evenly, not following the light down in between.
        near(at(0.5), (setting + night - 10.0) / 2.0);
        near(at(1.0), night - 10.0);
        // The night itself is as it was: the camera is at its limit.
        let dark = 0.18 * (-night - 2.0).exp2();
        let limit = camera_exposure::NIGHT_LIMIT_EV100;
        near(
            metered(evening(limit, 1.0, 0.0), 0, dark, Exposed::Primary),
            night,
        );
    }

    #[test]
    fn a_lamp_closes_the_camera_after_dusk_and_not_by_day() {
        let night = camera_exposure::exposure_stops_for_ev100(camera_exposure::NIGHT_LIMIT_EV100);
        let limit = camera_exposure::NIGHT_LIMIT_EV100;
        let grey = 0.18 * (-night).exp2();
        // One pixel in sixteen is `over` times the ground: the lamp's.
        let with_lamp = |dusk, over: f32| {
            let pixel = move |k: usize| {
                if k.is_multiple_of(16) {
                    grey * over
                } else {
                    grey
                }
            };
            metered_frame(evening(limit, dusk, 0.0), pixel, Exposed::Primary)
        };
        let open = with_lamp(0.0, 100.0);
        assert!(
            (open - (night - 100.0f32.log2() / 16.0)).abs() < 0.02,
            "{open}"
        );
        // Closed until the lamp's pixels are at twice the light that shows as middle grey's.
        let held = with_lamp(1.0, 100.0);
        let want = night - (100.0f32 * 0.18 / 2.0).log2();
        assert!((held - want).abs() < 0.05, "{held}, not {want}");
        // No further than six stops under the limit's exposure.
        let glare = with_lamp(1.0, 50_000.0);
        assert!((glare - (night - 6.0)).abs() < 0.05, "{glare}");
        // Nothing bright: nothing changes.
        assert_eq!(with_lamp(1.0, 1.0), with_lamp(0.0, 1.0));
    }

    #[test]
    fn the_bloom_sigmas_are_the_prototypes_scaled_by_the_width_over_640() {
        // The source is the prototype's `width / 640`; the owner picked from a 1280-wide sheet.
        assert_eq!(bloom_sigmas(640), [2.5, 7.0, 18.0]);
        assert_eq!(bloom_sigmas(1280), [5.0, 14.0, 36.0]);
        assert_eq!(bloom_sigmas(2560), [10.0, 28.0, 72.0]);
    }

    #[test]
    fn the_night_grade_mutes_dim_things_only_and_keeps_black_black() {
        let green = [0.006, 0.012, 0.004];
        assert_eq!(night_mute(green, 0.0, 0.0), green, "noon: nothing");
        let luminance = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let dim = night_mute(green, 0.65, 0.0);
        assert!(dim[2] > dim[0], "dim green goes silver-blue: {dim:?}");
        assert!(
            (luminance(dim) / luminance(green) - 1.0).abs() < 0.01,
            "{dim:?}"
        );
        let lamp_lit = [0.6, 0.4, 0.15];
        assert_eq!(
            night_mute(lamp_lit, 1.0, 0.0),
            lamp_lit,
            "lit things keep colour"
        );
        let lamp_face = [1.6, 1.2, 0.9];
        assert_eq!(night_mute(lamp_face, 1.0, 1.0), lamp_face, "nor by a Moon");
        assert_eq!(night_mute([0.0; 3], 1.0, 1.0), [0.0; 3]);
    }

    #[test]
    fn the_moon_tints_bright_land_blue_and_a_new_one_leaves_it() {
        // Land under a high full Moon, grey-brown as the air makes the Moon's light.
        let land = [0.22, 0.2, 0.18];
        let new = night_mute(land, 0.65, 0.0);
        let full = night_mute(land, night::moonlit_mute(0.65, 1.0), 1.0);
        assert!(new[2] < new[0], "no Moon: too bright to tint: {new:?}");
        assert!(full[2] > 1.5 * full[0], "{full:?}");
        let luminance = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        assert!((luminance(full) / luminance(land) - 1.0).abs() < 0.01);
    }

    #[test]
    fn the_night_lifts_what_the_moon_does_not_light_off_black() {
        // The linear display light of a trunk's shadow side under a full Moon, before any lift.
        let trunk = [2.0e-4; 3];
        assert_eq!(shadow_lift(1.0, 0.0, 0.0), [GRADE_LIFT; 3], "noon");
        assert_eq!(shadow_lift(0.0, 1.0, 0.65), [0.0; 3], "a cave");
        let code = |lift| lifted_grade(trunk, 0.0, lift).map(|x| crate::srgb_encode(x) * 255.0);
        let dusk = code(shadow_lift(1.0, 0.0, 0.0));
        let night = code(shadow_lift(1.0, 1.0, 0.65));
        assert!(dusk[1] < 8.0, "black without the night's lift: {dusk:?}");
        assert!(night[1] > 12.0 && night[1] < 30.0, "{night:?}");
        assert!(night[2] > night[0], "silver-blue: {night:?}");
    }

    #[test]
    fn the_exposure_adapts_by_its_time_constant() {
        assert_eq!(adaptation_rate(0.0), 0.0);
        assert!((adaptation_rate(ADAPTATION_TAU) - (1.0 - (-1.0f32).exp())).abs() < 1e-6);
        assert!(adaptation_rate(100.0) > 0.999);
    }

    #[test]
    fn lottes_takes_its_mid_grey_and_its_most_light_where_it_says() {
        let at = |x: f32| lottes([x; 3])[0];
        assert!((at(LOTTES_MID_IN) - LOTTES_MID_OUT).abs() < 1e-4);
        assert!((at(LOTTES_HDR_MAX) - 1.0).abs() < 1e-4);
        assert!(at(0.0) < 1e-6 && at(100.0) == 1.0);
        assert!((1..200).all(|k| at(k as f32 * 0.05) > at((k - 1) as f32 * 0.05) || k > 159));
    }

    #[test]
    fn the_skys_light_on_land_is_calmed_by_day_and_left_alone_at_dusk_and_night() {
        assert_eq!(calm_sky(60.0), CALM_SKY);
        assert_eq!(calm_sky(GOLDEN_NONE_ABOVE_DEGREES), CALM_SKY);
        for low in [-20.0, -6.0, 0.0, 6.0, GOLDEN_FULL_DEGREES[1]] {
            assert_eq!(calm_sky(low), 0.0);
        }
        assert!(calm_sky(15.0) < calm_sky(25.0));
    }

    #[test]
    fn the_grade_is_neutral_at_noon_and_warm_at_golden_hour_and_gone_at_night() {
        assert_eq!(golden_hour(60.0), 0.0);
        assert_eq!(golden_hour(GOLDEN_NONE_ABOVE_DEGREES), 0.0);
        assert_eq!(golden_hour(6.0), 1.0);
        assert_eq!(golden_hour(-10.0), 0.0);
        for grey in [0.02, 0.18, 0.5, 0.9] {
            let noon = grade([grey; 3], golden_hour(60.0), 1.0);
            assert!((noon[0] - noon[1]).abs() < 1e-6 && (noon[1] - noon[2]).abs() < 1e-6);
            let golden = grade(
                [0, 1, 2].map(|c| grey * GOLDEN_BALANCE[c]),
                golden_hour(6.0),
                1.0,
            );
            assert!(golden[0] > golden[1] && golden[1] > golden[2], "{golden:?}");
        }
        // Skies and water gain colour, leaves do not.
        let saturation = |c: [f32; 3]| rgb_to_hsv(c.map(f32::sqrt))[1];
        let sky = [0.09, 0.25, 0.49];
        let leaf = [0.09, 0.25, 0.04];
        assert!(saturation(grade(sky, 0.0, 1.0)) > saturation(sky) * 1.05);
        assert!(saturation(grade(leaf, 0.0, 1.0)) < saturation(leaf) * 1.1);
    }

    #[test]
    fn the_shader_has_the_same_numbers_as_the_cpu_twin() {
        let shader = shaders::POST;
        let has = |name: &str, value: String| {
            let line = format!("const {name} = {value};");
            assert!(shader.contains(&line), "post.wgsl lacks `{line}`");
        };
        let vec3 = |c: [f32; 3]| format!("vec3<f32>({:?}, {:?}, {:.2})", c[0], c[1], c[2]);
        has("MIDDLE_GREY", format!("{MIDDLE_GREY:?}"));
        has("HIGHLIGHT_BINS", format!("{HIGHLIGHT_BINS}u"));
        has("LOTTES_A", format!("{LOTTES_A:?}"));
        has("LOTTES_D", format!("{LOTTES_D:?}"));
        has("LOTTES_MAX", format!("{LOTTES_HDR_MAX:?}"));
        has("LOTTES_MID_IN", format!("{LOTTES_MID_IN:?}"));
        has("LOTTES_MID_OUT", format!("{LOTTES_MID_OUT:?}"));
        has("TEAL", format!("{GRADE_TEAL:.2}"));
        has("TEAL_HUE", format!("{GRADE_TEAL_HUE:?}"));
        has(
            "TEAL_HUE_HALF_WIDTH",
            format!("{GRADE_TEAL_HUE_HALF_WIDTH:?}"),
        );
        has("GAIN", format!("{GRADE_GAIN:?}"));
        has("VIGNETTE", format!("{GRADE_VIGNETTE:?}"));
        has("LIFT", format!("{GRADE_LIFT:?}"));
        has("NIGHT_LIFT", format!("{NIGHT_LIFT:?}"));
        let [from, to] = camera_exposure::CANOPY_SHARE;
        has("CANOPY_SHARE", format!("vec2<f32>({from:?}, {to:?})"));
        has(
            "CANOPY_MOON_STOPS",
            format!("{:?}", camera_exposure::CANOPY_MOON_STOPS),
        );
        has(
            "CANOPY_GOLDEN_STOPS",
            format!("{:?}", camera_exposure::CANOPY_GOLDEN_STOPS),
        );
        has("GOLDEN_BALANCE", vec3(GOLDEN_BALANCE));
        has("GOLDEN_SLOPE", vec3(GOLDEN_SLOPE));
        has("NIGHT_COOL", vec3(NIGHT_COOL));
        has("MOONLIT_COOL", vec3(MOONLIT_COOL));
        has(
            "MOONLIT_DIM",
            format!("vec2<f32>({:?}, {:?})", MOONLIT_DIM[0], MOONLIT_DIM[1]),
        );
        has("MOONLIT_MUTE", format!("{:?}", night::MOONLIT_MUTE));
        has(
            "NIGHT_DIM",
            format!("vec2<f32>({:?}, {:?})", NIGHT_DIM[0], NIGHT_DIM[1]),
        );
    }
}
