//! The GPU side of tracing: the packed scene in buffers, and the compute pipelines over it.
//! Windowed and offscreen rendering share this, so the golden image test exercises the same
//! code path the window does.

use std::collections::HashSet;

use brick_store::{BrickCoord, WaterEntry};
use bytemuck::{Pod, Zeroable};
use materials::MaterialTable;
use wgpu::util::DeviceExt;

use crate::accumulation::Accumulator;
use crate::atmosphere::{AtmosphereTables, AtmosphereView};
use crate::batch::max_samples;
use crate::camera::{Camera, CameraUniform};
use crate::camera_exposure::{self, Outdoors};
use crate::cloud_control::{self, CloudControl, CloudQuality};
use crate::clouds::{CloudTier, CloudView, Clouds, Counters, Weather, WeatherOverride};
use crate::daylight::Night;
use crate::debug_view::DebugView;
use crate::denoise::{self, Denoise, SAMPLES_FORMAT};
use crate::emitters::{
    Applied, EmitterIndex, Emitters, INLINE_BOXES, emissive_materials, rank_again,
};
use crate::gi::{GiRays, GiReach};
use crate::gpu_materials;
use crate::light_watch::{Light, LightWatch};
use crate::look::{Look, LookUniform};
use crate::paging::{ScenePaging, ShaderPages};
use crate::post::{self, CameraLight, Exposed, HDR_FORMAT, Metering, Post, Scratch, Stages};
use crate::profiler::Profiler;
use crate::reference::{Hit, Ray};
use crate::scene::{MAX_LEVELS, Part, REGION_WORDS, Scene, SceneUpdate, UploadCost, spare_words};
use crate::specular::SpecularTier;
use crate::still::{Cuts, Plan, Still};
use crate::sun::{Sun, SunUniform};
use crate::upscale::{History, Resolution, SHARPENING, UpscalePass};
use crate::water::WaterTier;
use crate::{Result, shaders};

/// Format of the traced image that the upscaler and the copy to the window read: display-encoded
/// values (Lottes and the Grade, or the plain sRGB curve with the transform off), in a
/// plain unorm texture. The kernels draw linear light in [`HDR_FORMAT`]
/// images, and the display transform (`post.wgsl`) turns those into this.
pub const IMAGE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Format of the G-buffer: four words a pixel, written in one store (see `primary.wgsl`). The
/// first is the distance to the hit, as the bits of an f32 (-1 for no hit). The second has the
/// albedo of the hit's surface in its first three bytes, encoded like the image, and the face
/// that was hit in the last (0 for no hit, else 1 + 2 * axis + 1 if it points along the positive
/// direction). The normals are along the axes, so a byte holds them exactly. The third is the
/// water entry of the brick the hit is in (`Hit.water`: `NO_WATER` for none, which is also what a
/// miss has), which the lit image reads to shade water (#368); the fourth is the hit's level
/// (`Hit.level`, 0 for a miss), which the smooth normals read their window at (#433).
pub const GBUFFER_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Uint;

/// Format of what primary visibility writes beside the G-buffer: the absolute Voxel that was hit
/// (three i32s as bits) and its Material, four words a pixel, zeros where nothing was hit.
pub const SURFACE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Uint;

/// Format of the smooth normals (`shade.wgsl`): a unit vector, and 1 in w where there is one.
pub const NORMALS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The format of the sun's light at each hit (`sun_weights` in `shade.wgsl`): one float a pixel.
pub const SUN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

/// The format of the incident light that Primary's GI finds at each hit (`gi_light` in `gi.wgsl`):
/// linear light, three half floats a pixel (and one unused).
pub const GI_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The slots of Primary's radiance cache, a power of two, and the words of a slot (`cache.wgsl`
/// holds the layout; keep `CACHE_SLOTS` and `SLOT_WORDS` there in step): 48 MiB of storage
/// buffer for a table that a frame fills a tenth of at most.
pub const GI_CACHE_SLOTS: u64 = 1 << 19;
pub const GI_SLOT_WORDS: u64 = 24;

/// The frames after an Edit (or a change of the sun) in which the cache forgets faster, in the cells
/// of the boost's box (`frame.gi.y`, `frame.boost_min` and `boost_max`): half a second at 60 Hz,
/// which is the time that the lit result has to settle in after a dig.
const GI_BOOST_FRAMES: u32 = 30;
/// The frames after a jump of the light (#509) in which a pixel's own bounce light of an earlier
/// frame may be from before it: the lattice comes round every pixel in four.
const STALE_OWN_LIGHT_FRAMES: u32 = 3;
/// How far round the regions an Edit wrote the boost reaches, in Voxels: the light that an Edit lets
/// in or shuts out changes the cells about it most (two regions, 6.4 m).
const GI_BOOST_MARGIN: i32 = 128;
/// The most that the box of cells which forget fast may grow to along an axis, in Voxels (100 m),
/// by Edits that come while another is settling: past it one of the two boxes is kept, the one near
/// the camera (the newest if both or neither are), so that a stream of Edits (a server's, round the
/// world) does not make the whole world forget fast ([`merged_boost_box`]).
const GI_BOOST_MAX_EXTENT: i32 = 2048;
/// How near an Edit's box must be to the camera, in Voxels (200 m), for the upscaler to keep a short
/// history for it (`edit_settling`): the history cap is for the whole image, so an Edit that is
/// not near what the camera sees does not take it.
const EDIT_SETTLING_REACH: f64 = 4096.0;
/// A box that holds every Voxel, for a change of the sun.
const EVERYWHERE: ([i32; 3], [i32; 3]) = ([i32::MIN / 2; 3], [i32::MAX / 2; 3]);

/// Format of the upscaler's history: encoded colour, and in alpha the frames it has been through.
pub const HISTORY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Format of the upscaler's history depth: the forward distance of the history pixel's surface
/// from its camera, in Voxels, or 0 where it was sky. R32Float; read and written as one texel.
pub const HISTORY_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

/// Where `shade_pass` reads the light that it lights the image with (the denoiser's result, or the
/// frame's samples as they are when it is off): a texture of [`SAMPLES_FORMAT`], the incident light
/// in xyz and the sun's weight in w (`denoised_light` in `shade.wgsl`).
const DENOISED_BINDING: u32 = 23;
/// The water's two images (`water_pass`, #369): read by the lit image's pass, written by the water's.
const WATER_ALBEDO_BINDING: u32 = 24;
const WATER_MIRROR_BINDING: u32 = 25;
const WATER_ALBEDO_OUT_BINDING: u32 = 26;
const WATER_MIRROR_OUT_BINDING: u32 = 27;
/// The traced glossy reflection (the `specular` pass writes it, `shade_pass` reads it, #404).
const GLOSSY_OUT_BINDING: u32 = 32;
const GLOSSY_BINDING: u32 = 31;

/// How `shadows` weighs the light of each of a pixel's shadow rays (ADR 0005, "Sun and shadows").
/// The two agree in expectation where the surface faces the sun squarely, and differ by the change of
/// the cosine over the sun's disc at a penumbra and where the surface is nearly edge-on to the sun,
/// which is where #52's miss was. `PerSample` is the default (the 4090 of #55 measured the sun view's
/// settled FLIP at 0.021 with it and the denoiser, against 0.055 with the centre cosine); the
/// bench's `--shadow-weight` chooses, and reports both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum ShadowWeight {
    /// The cosine at the disc's centre, however many of the rays see the sun: no noise on a lit
    /// surface, and a bias in the penumbra (#52's, shipped on 2026-11-17, and the default until #55).
    CentreCosine = 0,
    /// Each ray weighed by its own cosine over the disc's mean cosine, as the Reference weighs its
    /// samples: unbiased, and noisier where a surface is edge-on to the sun, which the denoiser
    /// takes (#55). The default.
    #[default]
    PerSample = 1,
}

impl ShadowWeight {
    pub const ALL: [ShadowWeight; 2] = [Self::CentreCosine, Self::PerSample];

    pub fn name(self) -> &'static str {
        match self {
            Self::CentreCosine => "centre-cosine",
            Self::PerSample => "per-sample",
        }
    }
}

/// `Level` in `trace.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LevelHeader {
    occupied_first: [i32; 3],
    table_mask: u32,
    occupied_end: [i32; 3],
    table_base: u32,
    hole_first: [i32; 3],
    pad0: u32,
    hole_end: [i32; 3],
    pad1: u32,
}

/// `SceneHeader` in `trace.wgsl`: the number of levels, then the first `level_count` of the
/// levels.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct SceneHeader {
    level_count: u32,
    bound_radius: f32,
    pad0: [u32; 2],
    bound_centre: [i32; 3],
    pad1: u32,
    levels: [LevelHeader; MAX_LEVELS],
}

impl SceneHeader {
    fn new(scene: &Scene) -> Self {
        let mut header = SceneHeader::zeroed();
        header.level_count = scene.walked_levels() as u32;
        if let (Some(bound), Some(radius)) = (scene.bound, scene.clip_radius()) {
            header.bound_radius = radius;
            header.bound_centre = bound.centre;
        }
        for (level, (slot, l)) in header.levels.iter_mut().zip(&scene.levels).enumerate() {
            let (hole_first, hole_end) = scene.hole(level);
            *slot = LevelHeader {
                occupied_first: l.occupied_first,
                table_mask: l.table_mask,
                occupied_end: l.occupied_end,
                table_base: l.table_base,
                hole_first,
                pad0: 0,
                hole_end,
                pad1: 0,
            };
        }
        header
    }
}

/// Seeds the reference path tracer's random numbers: a given view, sun and sample count always
/// give the same image.
pub const RNG_SEED: u32 = 0xB4A7_A9AC;

/// How many shadow rays a pixel of Primary casts towards the sun's disc by default (#52): the
/// owner's choice after the 4090 measured one ray's noise in the wide penumbrae at FLIP 0.074
/// against a target of 0.05. Two rays measured 0.062 there: what is left of the miss is mostly the
/// centre-cosine weight's bias, not noise (ADR 0005). The bench's `--shadow-rays` and
/// [`Tracer::set_shadow_rays`] change it.
pub const DEFAULT_SHADOW_RAYS: u32 = 2;

/// The most shadow rays a pixel can be asked for, for the bench's comparisons and not a setting for
/// a game. The shader's loop has no bound of its own: this is the clamp in
/// [`Tracer::set_shadow_rays`], which cuts a count to 1 through this.
pub const MAX_SHADOW_RAYS: u32 = 16;

/// How the Reference view is built. The default is the player's: Owen-scrambled Sobol sample
/// positions, the colour variation Primary has, and the estimator of ADR 0005. A test that needs
/// something else builds the pipeline with it (see [`Tracer::set_reference_options`]); nothing
/// else does, and the shader the player runs has no branch for any of it, because they are
/// pipeline constants.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReferenceOptions {
    /// Every Voxel has its Material's base colour, with none of the variation Primary draws, so
    /// that a scene has an answer worked out from the Material table alone.
    pub flat_colours: bool,
    /// Hashed random numbers for the sample positions, in every dimension: white noise, the plain
    /// Monte Carlo baseline.
    pub white_noise: bool,
    /// A fault put into the estimator, to show that a test of it can fail.
    pub fault: Fault,
    /// The sun counts wherever it faces the surface, with no shadow ray: the estimator without
    /// its visibility. The bench's sun-and-sky view runs it beside the real one to find which
    /// pixels have a shadow's edge in them.
    pub no_shadow_rays: bool,
    /// How the atmosphere's sky is estimated (#53).
    pub sky: SkyEstimator,
    /// Haze on the bounce rays, as an upper bound of it: for the test that measures what ADR 0005's
    /// leaving it off is worth (#53). Never on in a view that is shown.
    pub bounce_haze: bool,
    /// How the emissive Voxels are estimated (#54).
    pub emitters: EmitterEstimator,
}

/// How the Reference estimates the light of emissive Voxels on a surface. The player's view is
/// [`EmitterEstimator::Both`]; the other two are for the test that shows that the weights of the two
/// estimators add up to 1, which is that all three have the same expected value (where every
/// emitter is in the tree).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmitterEstimator {
    /// One emitter chosen by importance-sampling the light tree and a direction over the solid
    /// angle it covers, and the bounce ray that finds an emitter, weighed against each other
    /// (multiple importance sampling).
    #[default]
    Both,
    /// The bounce rays alone.
    BounceOnly,
    /// The emitters' own samples alone (an emitter that the tree does not hold is still found by
    /// the bounce ray that hits it).
    SamplesOnly,
}

/// How the Reference estimates the light of the atmosphere's sky on a surface. The player's view
/// is [`SkyEstimator::Both`]; the other two are for the test that shows that the weights of the two
/// estimators add up to 1, which is that all three have the same expected value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkyEstimator {
    /// A direction of the sky chosen in proportion to its brightness, and the bounce ray that
    /// escapes, weighed against each other (multiple importance sampling).
    #[default]
    Both,
    /// The bounce rays alone: the sky is what the ones that escape find.
    BounceOnly,
    /// The sky's own samples alone.
    SkySamplesOnly,
}

/// A fault that a test puts into the Reference view's estimator, to show that the tests that
/// guard it fail when it is wrong. The player's view has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fault {
    #[default]
    None,
    /// The estimator that ADR 0005 replaced: no roulette, and a path stops after its fifth
    /// surface (the fixed 4-bounce cut).
    FourBounceCut,
    /// The roulette without the rescale of the paths that go on.
    NoRescale,
    /// A depth cap of 190 surfaces in place of 256.
    ShortCap,
    /// The sky counted in full by both of its estimators: the weights add up to 2, not 1.
    SkyDoubleCount,
    /// The emissive Voxels counted in full by both of theirs.
    EmitterDoubleCount,
}

impl ReferenceOptions {
    /// The pipeline constants these are, as `pathtrace.wgsl` declares them.
    fn constants(self) -> [(&'static str, f64); 7] {
        [
            ("NO_SHADOW_RAYS", f64::from(u8::from(self.no_shadow_rays))),
            ("FLAT_COLOURS", f64::from(u8::from(self.flat_colours))),
            ("WHITE_NOISE", f64::from(u8::from(self.white_noise))),
            (
                "FAULT",
                match self.fault {
                    Fault::None => 0.0,
                    Fault::FourBounceCut => 1.0,
                    Fault::NoRescale => 2.0,
                    Fault::ShortCap => 3.0,
                    Fault::SkyDoubleCount => 4.0,
                    Fault::EmitterDoubleCount => 5.0,
                },
            ),
            (
                "SKY_MODE",
                match self.sky {
                    SkyEstimator::Both => 0.0,
                    SkyEstimator::BounceOnly => 1.0,
                    SkyEstimator::SkySamplesOnly => 2.0,
                },
            ),
            ("BOUNCE_HAZE", f64::from(u8::from(self.bounce_haze))),
            (
                "EMITTER_MODE",
                match self.emitters {
                    EmitterEstimator::Both => 0.0,
                    EmitterEstimator::BounceOnly => 1.0,
                    EmitterEstimator::SamplesOnly => 2.0,
                },
            ),
        ]
    }
}

/// `Frame` in `common.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct FrameUniform {
    sun: SunUniform,
    /// The sample's index (a batch's first), the random seed, the debug view, then the number of
    /// samples in the batch (0 for a dispatch that has none, and for one is the same as 1).
    params: [u32; 4],
    /// Where in its pixel primary visibility traces; then the height in pixels of the presented
    /// picture ([`Resolution::output`], which the Materials' colour variation fades by, #791), and
    /// one unused.
    jitter: [f32; 4],
    /// The local up of the camera (its `horizon_up`), that the sky is a gradient along, then one
    /// unused.
    look_up: [f32; 4],
    /// The light's palette (see [`Look`]).
    look: LookUniform,
    /// 1 if natural Materials are shaded with smooth computed normals; unused; the weight of the
    /// face's normal that the smooth normal is kept to the face's side with (an f32's bits); 1 if
    /// the sky and the air are the atmosphere's (0: the gradient sky).
    flags: [u32; 4],
    /// The frame of Primary's sun samples; whether the view has GI (0 no, 1 yes, 2 Primary's flat
    /// ambient, see [`Tracer::set_flat_ambient`]); 1 if it has emitted light; the number of shadow
    /// rays a pixel casts.
    light: [u32; 4],
    /// Primary's radiance cache: the frame's number, 1 if an Edit or the sun changed lately (in the
    /// cells of the box below), then how `shadows` weighs each ray (0: the cosine at the disc's
    /// centre, 1: the ray's own cosine, [`ShadowWeight`]), then the foliage shadow-ray depth
    /// ([`leaf_transmission_depth`], #402).
    gi: [u32; 4],
    /// The first Voxel of the box that the cache forgets faster in, and one past its last (the
    /// fourth word of each is unused).
    boost_min: [i32; 4],
    boost_max: [i32; 4],
    /// The moon: its direction, then the cosine of its disc's angular radius.
    moon: [f32; 4],
    /// The colour of the moon's disc (radiance), then 1 if there is a moon.
    moon_disc: [f32; 4],
    /// How visible the stars are, how visible the moon's disc and halo are, then two unused.
    night: [f32; 4],
    /// The rows of the matrix from a world direction to the stars' own (the fourth of each unused).
    star_rows: [[f32; 4]; 3],
    /// The water time in seconds (see [`Tracer::set_water_time`]), then three unused.
    water: [f32; 4],
    /// The wind's velocity in metres a second in the Planet's frame (the water's waves are weighted
    /// by it, `docs/water.md` "The wind"), then the sea's radius in Voxels (the ground level, 0 when
    /// no Planet says), which tells the sea from still water.
    water_wind: [f32; 4],
    /// The water tier's number of wave layers, its reflection mode (0 the sky's tables, 1 traced),
    /// its see-through depth D in metres (the bits of an f32), then one unused.
    water_tier: [u32; 4],
    /// How far Primary's bounce rays look, in Voxels (see [`GiReach`]), then three unused.
    gi_reach: [f32; 4],
    /// The specular tier: 1 if Primary traces the mirror ray of very smooth surfaces, then three
    /// unused.
    specular: [f32; 4],
    /// Pre-exposure ([`camera_exposure::pre_exposure_stops`]): what light is multiplied by when
    /// it is stored in a half-float image, what a read is multiplied by to be light again, the
    /// same for `shade`'s read of the denoiser's result (1 where that plane holds 32-bit floats),
    /// then one unused.
    pre_exposure: [f32; 4],
}

/// The WGSL field names `Frame` has, flattened to one entry each in declaration order, with the
/// byte offset of each field in [`FrameUniform`]. The test in `shaders.rs` holds the WGSL struct to
/// this field by field, so the uniform cannot be written in another order (#406).
#[cfg(test)]
pub(crate) fn frame_wgsl_layout() -> (Vec<(&'static str, usize)>, usize) {
    use std::mem::{offset_of, size_of};
    let look = offset_of!(FrameUniform, look);
    let stars = offset_of!(FrameUniform, star_rows);
    let fields = vec![
        ("sun", offset_of!(FrameUniform, sun)),
        ("params", offset_of!(FrameUniform, params)),
        ("jitter", offset_of!(FrameUniform, jitter)),
        ("look_up", offset_of!(FrameUniform, look_up)),
        ("sun_radiance", look + offset_of!(LookUniform, sun)),
        ("zenith", look + offset_of!(LookUniform, zenith)),
        ("horizon", look + offset_of!(LookUniform, horizon_and_haze)),
        ("flags", offset_of!(FrameUniform, flags)),
        ("light", offset_of!(FrameUniform, light)),
        ("gi", offset_of!(FrameUniform, gi)),
        ("boost_min", offset_of!(FrameUniform, boost_min)),
        ("boost_max", offset_of!(FrameUniform, boost_max)),
        ("moon", offset_of!(FrameUniform, moon)),
        ("moon_disc", offset_of!(FrameUniform, moon_disc)),
        ("night", offset_of!(FrameUniform, night)),
        ("star_x", stars),
        ("star_y", stars + 16),
        ("star_z", stars + 32),
        ("water", offset_of!(FrameUniform, water)),
        ("water_wind", offset_of!(FrameUniform, water_wind)),
        ("water_tier", offset_of!(FrameUniform, water_tier)),
        ("gi_reach", offset_of!(FrameUniform, gi_reach)),
        ("specular", offset_of!(FrameUniform, specular)),
        ("pre_exposure", offset_of!(FrameUniform, pre_exposure)),
    ];
    (fields, size_of::<FrameUniform>())
}

/// The least and the most foliage Voxels a shadow ray crosses before a foliage surface is treated
/// as opaque (`leaf_transmission_depth`, #402): the floor for the low-end machine and the compute
/// tracer, the ceiling for the biggest machines with ray queries. The error of the bound is at
/// most the largest foliage `transmission` (0.30) to the depth: 0.81 % at the floor, 0.0066 % at
/// the ceiling (ADR 0005's bias ledger).
pub const LEAF_TRANSMISSION_DEPTH_FLOOR: u32 = 4;
/// The middle machine's depth, between the floor and the ceiling.
pub const LEAF_TRANSMISSION_DEPTH_MID: u32 = 6;
pub const LEAF_TRANSMISSION_DEPTH_CEILING: u32 = 8;

/// The bounded depth of the leaf-translucency shadow ray (#402) for a machine, from the clouds'
/// [`crate::cloud_cache::MachineClass`] pattern: the low-end profile, the active compute backend
/// or no ray queries at the floor, a mid machine between, and the biggest with the active
/// ray-query backend at the ceiling.
pub fn leaf_transmission_depth(profile: &machine::Profile, active_ray_queries: bool) -> u32 {
    if let Some(depth) = leaf_depth_override() {
        return depth;
    }
    match crate::cloud_cache::MachineClass::of(profile, active_ray_queries) {
        crate::cloud_cache::MachineClass::Floor => LEAF_TRANSMISSION_DEPTH_FLOOR,
        crate::cloud_cache::MachineClass::Mid => LEAF_TRANSMISSION_DEPTH_MID,
        crate::cloud_cache::MachineClass::Big => LEAF_TRANSMISSION_DEPTH_CEILING,
    }
}

/// The environment variable that pins the foliage shadow-ray depth for A/B runs of what the
/// bound costs on a device (each Voxel a hardware shadow ray crosses is one more nearest-hit ray
/// query): a whole number of level-0 Voxels from 1 to [`LEAF_TRANSMISSION_DEPTH_CEILING`].
/// Anything else is warned about and ignored.
pub const ENV_LEAF_DEPTH: &str = "BHAYANAK_LEAF_DEPTH";

/// The depth `BHAYANAK_LEAF_DEPTH` pins, read once.
fn leaf_depth_override() -> Option<u32> {
    static DEPTH: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *DEPTH.get_or_init(|| {
        let text = std::env::var(ENV_LEAF_DEPTH).ok()?;
        let parsed = parse_leaf_depth(&text);
        if parsed.is_none() {
            eprintln!(
                "warning: {ENV_LEAF_DEPTH}={text:?} is not a whole number from 1 to {LEAF_TRANSMISSION_DEPTH_CEILING}; ignored"
            );
        }
        parsed
    })
}

fn parse_leaf_depth(text: &str) -> Option<u32> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|depth| (1..=LEAF_TRANSMISSION_DEPTH_CEILING).contains(depth))
}

/// The period of the water's animation, in seconds, that the water time is wrapped to (docs/water.md,
/// "The water time", where P was open): the animation's cycles are chosen to divide it (a whole number
/// of them in P, a power of two of seconds), so the wrap is not seen. An f32 keeps a millisecond to
/// about 16 000 s, so 4096 s keeps the flow's phase exact enough for a session of any length.
pub const WATER_PERIOD: f64 = 4096.0;

/// The water time that the shaders get for `seconds` of the shown clock: in f64 wrapped to
/// [`WATER_PERIOD`], then an f32.
pub fn wrapped_water_time(seconds: f64) -> f32 {
    seconds.rem_euclid(WATER_PERIOD) as f32
}

/// Where primary visibility traces when nothing moves it: the centre of the pixel.
const CENTRE: [f32; 2] = [0.5; 2];

/// A texture and a view of all of it.
pub struct Plane {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
}

impl Plane {
    /// A 2D texture of `format` that kernels can write and read, and that can be copied from.
    pub(crate) fn new(
        device: &wgpu::Device,
        label: &str,
        (width, height): (u32, u32),
        format: wgpu::TextureFormat,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Self { texture, view }
    }
}

/// A bind group entry for a texture view that is not a [`Plane`]'s.
fn view_entry(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}

/// A bind group entry for the whole of `plane`.
pub(crate) fn plane_entry(binding: u32, plane: &Plane) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(&plane.view),
    }
}

/// A bind group entry for the whole of `buffer`.
pub(crate) fn buffer_entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}

/// A texture of `format` that a kernel writes.
pub(crate) fn storage_texture(format: wgpu::TextureFormat) -> wgpu::BindingType {
    wgpu::BindingType::StorageTexture {
        access: wgpu::StorageTextureAccess::WriteOnly,
        format,
        view_dimension: wgpu::TextureViewDimension::D2,
    }
}

/// What the kernels draw into.
///
/// At the traced (internal) resolution, primary visibility writes the G-buffer for the passes after
/// it (the distance to the hit, its face normal and its albedo) and the hit's Voxel and Material;
/// the smooth normals and the lit image, as linear light, are drawn from those; and the display
/// transform (`post.wgsl`) makes the encoded lit image, which the upscaler reads.
///
/// The reference path tracer draws an image of its own, with the float buffer that holds its
/// running mean, one `vec4<f32>` per pixel. Where that is traced is the target's *reference
/// size*: the traced resolution for [`Target::new`] (what the bench's flight times, and the tests
/// use: the cost of a sample is a unit that the budgets are written in), and the output
/// resolution for [`Target::with_full_reference`], which is how the window draws it (ADR 0005:
/// the Reference view traces at full output resolution, whatever Primary's render scale is). It
/// anti-aliases itself, so it needs no upscaling.
///
/// At the output resolution is the image that is presented, which the upscaler builds from the
/// lit image and from its own history (two images, which take turns).
pub struct Target {
    resolution: Resolution,
    /// The lit image as linear light, and the display transform's images for it.
    lit_hdr: Plane,
    lit_scratch: Scratch,
    lit: Plane,
    gbuffer: Plane,
    surface: Plane,
    normals: Plane,
    /// The sun's light at each hit (`shadows`), read by the lit image's pass.
    sun_weights: Plane,
    /// The light from the bounce, the sky and the emitters at each hit (`gi_trace`), read by the lit
    /// image's pass.
    gi_light: Plane,
    /// The water's albedo seen through it and the traced mirror's light (`water_pass`, #369), read by
    /// the lit image's pass at the pixels that are water.
    water_albedo: Plane,
    water_mirror: Plane,
    /// The traced glossy reflection of polished surfaces (the `specular` pass, #404), read by the lit
    /// image's pass.
    glossy: Plane,
    /// The denoiser's samples, history and results (`denoise.rs`).
    denoise: denoise::Buffers,
    reference_size: (u32, u32),
    /// The reference path tracer's mean as linear light, and the display transform's images for it.
    reference_hdr: Plane,
    reference_scratch: Scratch,
    reference: Plane,
    accum: wgpu::Buffer,
    image: Plane,
    history: [Plane; 2],
    /// The depth of the surface each history pixel is of, for the upscaler's disocclusion test.
    history_depth: [Plane; 2],
}

impl Target {
    /// A target whose Reference view is traced at the traced (internal) resolution.
    pub fn new(device: &wgpu::Device, resolution: Resolution) -> Self {
        Self::build(device, resolution, resolution.internal)
    }

    /// A target whose Reference view is traced at the output resolution, as the window's is.
    pub fn with_full_reference(device: &wgpu::Device, resolution: Resolution) -> Self {
        Self::build(device, resolution, resolution.output)
    }

    fn build(device: &wgpu::Device, resolution: Resolution, reference_size: (u32, u32)) -> Self {
        let Resolution { internal, output } = resolution;
        let accum = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("accumulation"),
            size: u64::from(reference_size.0) * u64::from(reference_size.1) * 16,
            // COPY_SRC so that the bench's convergence phase can read the float mean back.
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        Self {
            resolution,
            lit_hdr: Plane::new(device, "lit image (linear)", internal, HDR_FORMAT),
            lit_scratch: Scratch::new(device, internal),
            lit: Plane::new(device, "lit image", internal, IMAGE_FORMAT),
            gbuffer: Plane::new(device, "G-buffer", internal, GBUFFER_FORMAT),
            surface: Plane::new(device, "surface", internal, SURFACE_FORMAT),
            normals: Plane::new(device, "smooth normals", internal, NORMALS_FORMAT),
            sun_weights: Plane::new(device, "sun weights", internal, SUN_FORMAT),
            gi_light: Plane::new(device, "gi light", internal, GI_FORMAT),
            water_albedo: Plane::new(device, "water albedo", internal, GI_FORMAT),
            water_mirror: Plane::new(device, "water mirror", internal, GI_FORMAT),
            glossy: Plane::new(device, "glossy reflection", internal, GI_FORMAT),
            denoise: denoise::Buffers::new(device, internal),
            reference_size,
            reference_hdr: Plane::new(
                device,
                "reference image (linear)",
                reference_size,
                HDR_FORMAT,
            ),
            reference_scratch: Scratch::new(device, reference_size),
            reference: Plane::new(device, "reference image", reference_size, IMAGE_FORMAT),
            accum,
            image: Plane::new(device, "upscaled image", output, IMAGE_FORMAT),
            history: [0, 1]
                .map(|i| Plane::new(device, &format!("history {i}"), output, HISTORY_FORMAT)),
            history_depth: [0, 1].map(|i| {
                Plane::new(
                    device,
                    &format!("history depth {i}"),
                    output,
                    HISTORY_DEPTH_FORMAT,
                )
            }),
        }
    }

    pub fn resolution(&self) -> Resolution {
        self.resolution
    }

    /// The lit image, drawn by primary visibility and the passes after it and encoded for display
    /// by the display transform, at the internal resolution.
    pub fn lit(&self) -> &Plane {
        &self.lit
    }

    /// Primary's lit image as linear light, before the display transform (`Rgba16Float`), and the
    /// bloom that the transform made of it, at a quarter of the size. For tests.
    pub(crate) fn lit_hdr_and_bloom(&self) -> (&Plane, (&Plane, (u32, u32))) {
        (&self.lit_hdr, self.lit_scratch.bloom())
    }

    /// The image of the reference path tracer: the mean so far, through the display transform and
    /// encoded for display, at [`Target::reference_size`].
    pub fn reference(&self) -> &Plane {
        &self.reference
    }

    /// The size the reference path tracer traces at, and of its image and its running mean.
    pub fn reference_size(&self) -> (u32, u32) {
        self.reference_size
    }

    /// The Reference's mean before the display transform.
    pub(crate) fn reference_hdr(&self) -> &Plane {
        &self.reference_hdr
    }

    /// The most samples one dispatch of the reference path tracer may take at this size
    /// ([`max_samples`]).
    pub fn max_batch(&self) -> u32 {
        max_samples(pixels(self.reference_size))
    }

    /// The image that the upscaler builds, at the output resolution.
    pub fn image(&self) -> &Plane {
        &self.image
    }

    /// The G-buffer (`GBUFFER_FORMAT`): the distance to the first hit, its albedo and the face of
    /// its normal.
    pub fn gbuffer(&self) -> &Plane {
        &self.gbuffer
    }

    /// The smooth normals that the `normals` pass wrote (`NORMALS_FORMAT`): xyz is the normal and
    /// w is 1 where there was a hit. For tests that check the shipped G-buffer path (#433).
    pub(crate) fn shading_normals(&self) -> &Plane {
        &self.normals
    }

    /// The reference path tracer's running mean: one `vec4<f32>` a pixel (the fourth is 1), rows
    /// from the top, at the reference size.
    pub(crate) fn accum(&self) -> &wgpu::Buffer {
        &self.accum
    }

    /// The upscaler's history image `which` (0 or 1).
    pub(crate) fn history(&self, which: usize) -> &Plane {
        &self.history[which]
    }

    /// The depth of the surface the upscaler's history `which` is of.
    pub(crate) fn history_depth(&self, which: usize) -> &Plane {
        &self.history_depth[which]
    }
}

/// Everything that decides what the reference image looks like, bar the scene (a new scene is a
/// new `Tracer`). Accumulation restarts when any of it changes.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    camera: Camera,
    sun: Sun,
    /// The moon, the night sky's floor and the stars (#203): what the sky is besides the sun. A
    /// running clock moves them as it moves the sun, so a view is not Still while it does.
    night: Night,
    /// How many times thicker the air's Mie layer is than a clear day's ([`Tracer::haze`]).
    haze: f32,
    /// The size the reference image is traced at.
    size: (u32, u32),
    /// The height of the presented picture, which the colour variation fades by (#791).
    output_height: u32,
}

impl View {
    /// The view of `camera` and `sun` (with the `night`'s sky, through air whose Mie layer is
    /// `haze` times as thick) into the reference image of `target`.
    pub(crate) fn new(
        camera: &Camera,
        sun: &Sun,
        night: &Night,
        haze: f32,
        target: &Target,
    ) -> Self {
        Self {
            camera: *camera,
            sun: *sun,
            night: *night,
            haze,
            size: target.reference_size,
            output_height: target.resolution.output.1,
        }
    }
}

/// The light that casts the shadows of a frame, which is **the sun while it is the stronger and the
/// moon when it is not** (#203): the shaders have one directional light (`frame.sun` and
/// `frame.sun_radiance`), so the moon costs no second shadow ray and no second sun-sample of the
/// radiance cache.
///
/// The two lights are not crossfaded (that would be two shadows); the light that is going out is
/// **faded to nothing before the other takes over**: the key's radiance is its light times
/// `smoothstep(0, KEY_FADE, how far it is ahead of the other light)`, which is 0 where the two are
/// equal, the point at which the key changes hands. So the shadows turn from one direction to the
/// other while there is no key light, and each light rises from nothing once it is ahead: the
/// key's radiance is continuous through the swap, and the sky and the cache's bounce light (which
/// do not read the key) go on through it.
#[derive(Clone, Copy, Debug)]
pub struct KeyLight {
    /// The direction and the angular size of the light.
    pub light: Sun,
    /// Its radiance on a surface that faces it (`look.rs`'s `sun`), after the fade.
    pub radiance: [f32; 3],
    /// Whether the key is the moon.
    pub is_moon: bool,
}

/// How far ahead of the other light (in luminance; a full moon's on the ground is some 2.8e-5 at
/// most and a low sun's a few hundredths at 0.8 degrees) a key light must be to be at its full
/// radiance: the twilight window of the swap. Divided by the night's precision (1024 at the night
/// limit) it is about 5e-7, so a risen moon is at its full light. It is not limited to the swap: a
/// moon low enough to be under that with the sun still down is dimmed by it too, as a low sun is.
///
/// It is set in the day's light: at night it is divided by the light's precision
/// ([`camera_exposure::light_precision`], #490), as everything that is in U and not relative to the
/// light is.
pub const KEY_FADE: f32 = 0.0005;

/// What the key's radiance is multiplied by where it is `ahead` of the other light (in luminance),
/// in the light of `ev100`: [`KEY_FADE`] following the pre-exposure scale.
fn key_fade(ahead: f32, ev100: Option<f32>) -> f32 {
    smoothstep(ahead * camera_exposure::light_precision(ev100) / KEY_FADE)
}

fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// What the player and a test say of the clouds' quality (#337).
#[derive(Clone, Copy, Debug)]
struct CloudSettings {
    quality: CloudQuality,
    target_hz: f64,
    /// A profile for the ladder in place of the machine's (tests and tools).
    profile: Option<machine::Profile>,
    /// A synthetic time of the cloud passes and of a frame (tests of the controller).
    load_ms: Option<f64>,
    frame_s: Option<f64>,
}

impl Default for CloudSettings {
    fn default() -> Self {
        Self {
            quality: CloudQuality::Auto,
            target_hz: cloud_control::DEFAULT_TARGET_HZ,
            profile: None,
            load_ms: None,
            frame_s: None,
        }
    }
}

/// The clouds' controller, made the first time the tier is asked, and the clock of its frames.
#[derive(Default)]
struct CloudState {
    settings: CloudSettings,
    control: Option<CloudControl>,
    last_frame: Option<std::time::Instant>,
    /// The internal resolution of the view the clouds are drawn over: the march's images are held to
    /// the machine's budget for them at it ([`crate::clouds::march_image_budget`]).
    internal: Option<(u32, u32)>,
}

pub struct Tracer {
    scene: SceneBuffers,
    scene_layout: wgpu::BindGroupLayout,
    /// The device's brick page layout and scene budget (#438).
    paging: ScenePaging,
    /// How many brick pages the tracing shaders declare and branch over: the pages the scene has
    /// made, never fewer than 1 and never more than `paging.pages` (the bind group layout always
    /// has every page's binding). A scene in one page reads the brick buffer directly. The
    /// pipelines are made again when the scene grows into a new page ([`Tracer::follow_pages`]).
    shader_pages: u32,
    /// The Reference's pipeline constants, kept for the pipelines to be made again.
    reference_options: ReferenceOptions,
    /// The stops of pre-exposure that the last batch wrote the Reference's image at.
    reference_pre_exposure: u32,
    /// [`crate::fnv1a`] of the packed Material table.
    materials_hash: u64,
    /// The pre-exposure that a test holds the frames to ([`Tracer::pin_pre_exposure`]).
    pre_exposure_pin: Option<u32>,
    camera_buffer: wgpu::Buffer,
    frame_buffer: wgpu::Buffer,
    /// The Material table (see [`gpu_materials`]), which nothing changes after the upload.
    materials: wgpu::Buffer,
    /// The emissive Voxels of the scene as lights (see [`crate::emitters`]): each Material's
    /// emission weight, the emitters of the scene as they were last found, and their buffer.
    emissive: Vec<f32>,
    emitters: Emitters,
    emitter_buffer: wgpu::Buffer,
    camera_layout: wgpu::BindGroupLayout,
    primary: wgpu::ComputePipeline,
    reference: wgpu::ComputePipeline,
    /// The smooth normals, and the lit image drawn from the G-buffer and them (`shade.wgsl`), each
    /// with the layout of its own bind group.
    normals_layout: wgpu::BindGroupLayout,
    normals: wgpu::ComputePipeline,
    shadows_layout: wgpu::BindGroupLayout,
    shadows: wgpu::ComputePipeline,
    mist_sun_layout: wgpu::BindGroupLayout,
    mist_sun: wgpu::ComputePipeline,
    /// What `mist_sun` reads (the falls' feet and mist sizes) and what it writes.
    mist_feet: wgpu::Buffer,
    mist_sun_shares: wgpu::Texture,
    gi_layout: wgpu::BindGroupLayout,
    gi: wgpu::ComputePipeline,
    gi_resolve_layout: wgpu::BindGroupLayout,
    gi_resolve: wgpu::ComputePipeline,
    /// Primary's radiance cache (`cache.wgsl`): a hash table in world space of the light on the
    /// faces of the world, which `gi_trace` fills and reads.
    gi_cache: wgpu::Buffer,
    /// The number of the frame of Primary being drawn (from 1), which the cache ages by.
    gi_frame: u32,
    /// How many more frames the cache forgets fast in, after an Edit or the sun changed, and in
    /// which cells (the first Voxel and one past the last, of level 0).
    gi_boost: u32,
    /// Frames left in which the upscaler keeps a short history, after an Edit (not a new sun, which
    /// starts the history over anyway).
    edit_settling: u32,
    gi_boost_box: ([i32; 3], [i32; 3]),
    /// Where the camera of the frame last drawn was (an Edit's box is judged by its nearness).
    camera_position: [f64; 3],
    /// The emitters of level 0 by region, which an update of the scene takes in region by region.
    emitter_index: EmitterIndex,
    /// The light tree being built on its own thread, from the index as it was (see
    /// [`Tracer::refresh_emitters`]), and whether the index has changed since.
    emitter_job: Option<std::thread::JoinHandle<(Emitters, wgpu::Buffer)>>,
    emitters_stale: bool,
    /// Whether a big tree is built beside the frame thread (the game) or on it (renders that
    /// must be a function of the scene alone).
    emitters_in_background: bool,
    /// Whether the scene has more emitters than the budget, and the camera that the tree last
    /// built ranked them from (`None`: none had drawn yet), and the camera last drawn from.
    emitters_over_budget: bool,
    emitters_ranked_from: Option<[f64; 3]>,
    emitters_drawn_from: Option<[f64; 3]>,
    /// Whether Primary's light has the flat ambient of before #54 in place of its GI (see
    /// [`Tracer::set_flat_ambient`]).
    flat_ambient: bool,
    /// The frame's samples of the two noisy signals at every pixel (`gi_samples`), and the denoiser
    /// that works on them (`denoise.rs`).
    samples_layout: wgpu::BindGroupLayout,
    samples: wgpu::ComputePipeline,
    denoise_pass: denoise::Pass,
    denoise: Denoise,
    /// The history image the denoiser wrote in the last frame of Primary that had one (the last
    /// frame's result is in it, see `Buffers::result`), none for a frame that had no history.
    denoise_written: Option<usize>,
    shade_layout: wgpu::BindGroupLayout,
    shade: wgpu::ComputePipeline,
    water_layout: wgpu::BindGroupLayout,
    water: wgpu::ComputePipeline,
    specular_layout: wgpu::BindGroupLayout,
    specular: wgpu::ComputePipeline,
    /// The display transform and the exposure it keeps from frame to frame.
    post: Post,
    /// The pass that measures how much of the sky reaches the camera (#486), and its view.
    sky_probe_layout: wgpu::BindGroupLayout,
    sky_probe: wgpu::ComputePipeline,
    sky_probe_view: wgpu::Buffer,
    /// Counts the sun's changes that were asked for ([`Tracer::sun_changed`]), and the count the
    /// upscaler's history has seen: a frame after a new one starts the history over, so that no
    /// shadow of the old sun is carried into the new (#52). A signal and not a comparison of the
    /// sun's value: the game's sun follows the camera's local up (`Sun::local`), so its direction
    /// moves a little in f32 on every frame the camera moves, and a comparison would reset the
    /// history of every frame of a walk.
    sun_epoch: u64,
    /// The last frame's light and the drops of what a jump of it made stale (#509).
    light_watch: LightWatch,
    light_drops: u64,
    /// Frames from here in which a pixel's own light of an earlier frame is from before a jump of
    /// the light (#509): `gi.wgsl` shows none of it.
    own_light_stale: u32,
    /// The world clock said it jumped since the last upscaled frame ([`Tracer::clock_jumped`]).
    clock_jumped: bool,
    /// Off only for a test's control of what stale light looks like ([`Tracer::set_jump_drop`]).
    jump_drop: bool,
    history_sun_epoch: u64,
    /// The night look's variants ([`crate::night::NightLook`]).
    night_look: crate::night::NightLook,
    /// The sky besides the sun (#203): the moon, the night floor and the stars; and whether the
    /// last frame's key light was the moon (see [`KeyLight`]).
    night: Night,
    key_is_moon: bool,
    /// How many times thicker the air's Mie layer is: the dawn haze of the sky that was set
    /// ([`Tracer::set_dawn_haze`]) and the Weather's humidity ([`Tracer::set_humid_haze`]). 1 is
    /// clear.
    dawn_haze: f32,
    humid_haze: f32,
    /// The water time in seconds, in the frame uniform (see [`Tracer::set_water_time`]).
    water_time: f32,
    /// A tier that a caller pinned ([`Tracer::set_water_tier`]: goldens and tests); none draws at
    /// the machine's ([`Tracer::water_tier`]).
    water_pin: Option<WaterTier>,
    /// A bounce reach that a caller pinned ([`Tracer::set_gi_reach`]: goldens and tests); none draws
    /// at the machine's ([`Tracer::gi_reach`]).
    gi_reach_pin: Option<GiReach>,
    /// Bounce rays that a caller pinned ([`Tracer::pin_gi_rays`]: goldens, tests and tools); none
    /// draws what the controller says (`step_gi_rays`).
    gi_rays_pin: Option<GiRays>,
    /// The rays of the frame being encoded: what its uniforms say and its `gi` pass dispatches.
    gi_rays: GiRays,
    gi_rays_control: Option<cloud_control::Controller<GiRays>>,
    gi_rays_clock: Option<std::time::Instant>,
    /// A wind the look-dev set, in metres a second ([`Tracer::set_water_wind`]); none reads the
    /// Weather's.
    water_wind: Option<[f32; 3]>,
    /// A tier that a caller pinned ([`Tracer::set_specular_tier`]: goldens and tests); none draws
    /// at the machine's ([`Tracer::specular_tier`]).
    specular_pin: Option<SpecularTier>,
    /// Whether the view has neither GI nor emitters (see [`Tracer::set_sun_and_sky_only`]).
    sun_and_sky_only: bool,
    /// The shadow rays a pixel casts (see [`Tracer::set_shadow_rays`]).
    shadow_rays: u32,
    /// How each ray's light is weighed (see [`Tracer::set_shadow_weight`]).
    shadow_weight: ShadowWeight,
    /// The atmosphere's tables, and the height of the Planet's ground along the up: 0 in a world
    /// that is not a Planet (the camera's height is then its height above y = 0 along its
    /// up), the Planet's radius over the Planet ([`Tracer::set_ground_level`]).
    atmosphere: AtmosphereTables,
    ground_level: f64,
    /// The Planet's radius in metres for the air's scaling ([`Tracer::set_planet_radius`]), if it
    /// was set: the air's own ground radius is the home 100 km otherwise.
    air_radius_m: Option<f64>,
    /// The Weather the clouds draw (#335): clear until something sets it, and then no pass runs.
    weather: Weather,
    /// The feet of the falls near the camera (#371), in metres from the Planet's centre, nearest
    /// first: the mist the cloud pass draws at each foot, which also runs the pass under a clear
    /// sky. Empty when no fall is near.
    falls: Vec<([f32; 3], [f32; 3])>,
    /// A foliage shadow-ray depth a caller pinned ([`Tracer::set_leaf_transmission_depth`]: tests);
    /// none reads the machine's ([`leaf_transmission_depth`]).
    leaf_transmission_depth_pin: Option<u32>,
    /// A tier that a caller pinned ([`Tracer::set_cloud_tier`]: goldens and tests); none draws at
    /// the machine's ([`Tracer::cloud_tier`]).
    cloud_pin: Option<CloudTier>,
    /// The adaptive quality of the clouds (#337): the player's cap, the machine's target rate, and
    /// the controller that steps the tier by the measured time of the passes. An unpinned tier is
    /// the controller's ([`Tracer::cloud_tier`]).
    cloud_state: std::sync::Mutex<CloudState>,
    /// Whether the adapter has ray queries, which the machine's tier reads (the profile only says
    /// they are allowed): set by whoever made the device ([`Tracer::set_adapter_ray_queries`]).
    adapter_ray_queries: bool,
    /// Whether the cloud pass counts steps and history rejections (not for timing).
    cloud_counters: bool,
    /// Set by the frame's encode when the clouds draw: where the camera and the key light are.
    cloud_view: Option<CloudView>,
    /// A hard edge for the cloud shadow map's fill to draw in place of the clouds (tests only).
    cloud_test_edge: Option<(f32, f32)>,
    clouds: std::sync::Mutex<Option<Box<Clouds>>>,
    /// A reset of the accumulation came before the cloud pass was made: it starts as a reset one
    /// ([`Clouds::reset`]).
    clouds_reset: std::sync::atomic::AtomicBool,
    /// What the lit image's kernels bind for the cloud shadow map when there is none this frame: a
    /// uniform of zeros (no map: a place is lit) and a texel (#336).
    unshadowed: (wgpu::Buffer, wgpu::TextureView),
    /// The light's palette, and which stages of the art direction are on.
    look: Look,
    stages: Stages,
    /// The time of the last frame of [`Tracer::encode_frame`], for how far the exposure adapts.
    last_frame_at: Option<std::time::Duration>,
    upscale: UpscalePass,
    /// How strongly the upscaled image is sharpened ([`Tracer::set_sharpening`]).
    sharpening: f32,
    /// Decides what each frame of [`Tracer::encode_frame`] draws.
    still: Still<(View, u64)>,
    /// Counts what changes the Planet or the images, which the key of `still` cannot see.
    scene_epoch: u64,
    /// The cuts of Still views so far (#217), and the last frame's view and epoch, to tell what a
    /// cut was of.
    cuts: Cuts,
    last_key: Option<(View, u64)>,
    history: History,
    accumulator: Accumulator<View>,
    /// The reference's random seed: [`RNG_SEED`] unless [`Tracer::set_seed`] changed it.
    seed: u32,
    debug_view: DebugView,
    /// Bytes of the Planet that have been written to the GPU, creating its buffers included.
    uploaded: u64,
    /// Copies that the last [`Tracer::update_scene`] made into the scene's buffers (each a copy on
    /// the GPU with a barrier of its own); 0 for a rebuild, which makes new buffers.
    last_writes: u32,
    /// Bytes of the buffers that the last [`Tracer::update_scene`] copied on the GPU into bigger
    /// ones (a buffer that grew), which the host wrote none of.
    last_grown: u64,
    /// How long the last [`Tracer::update_scene`] spent making the buffers that grew (making them
    /// and recording the copies), on the host.
    last_grow_time: std::time::Duration,
    /// The host's time in the last scene update's submit of its copies (and the belt's recall).
    last_upload_submit: std::time::Duration,
    /// Of that, the `Queue::submit` alone (not the belt's finish and recall).
    last_queue_submit: std::time::Duration,
    /// The host's time in the last scene update's emitter index (`update_emitters`).
    last_emitters: std::time::Duration,
    /// The most bytes of GPU memory the scene's buffers have taken while a buffer grew: what they
    /// held before, and the new buffers made, with the old buffer and the new one both there while
    /// the copy into the bigger one is made. 0 if none has grown.
    peak_growth_bytes: u64,
    /// The same for a rebuild (new buffers for all of the scene, made while the old scene still
    /// exists): what the old held, and what the new does. 0 if there has been none.
    peak_rebuild_bytes: u64,
    /// The staging memory that patches of rings are written through: a few big chunks, handed back
    /// by the GPU and used again, instead of a staging buffer for each write.
    belt: TrackedBelt,
    /// The hardware ray-tracing backend (#50), if the device runs it: its acceleration structures
    /// and the layout of its bind group. `None` is the compute backend, the default.
    hw: Option<Hardware>,
    /// The probe's layout and pipeline, made at the first [`Tracer::trace_rays`] and kept for the
    /// next: a test traces hundreds of sets of rays. [`Tracer::follow_pages`] drops them with the
    /// rest of the pipelines.
    probe_pipeline: Option<(wgpu::BindGroupLayout, wgpu::ComputePipeline)>,
}

/// The hardware backend's state: see [`crate::hw`].
struct Hardware {
    scene: crate::hw::HwScene,
    layout: HwLayout,
}

/// What the pipelines need of the hardware backend: its bind group's layout (group 2), and whether
/// shadow rays end at the first hit (see [`crate::RtBackend::Hardware`]).
#[derive(Clone)]
struct HwLayout {
    layout: wgpu::BindGroupLayout,
    any_hit_shadows: bool,
}

/// The size of a chunk of the staging belt, in bytes: a patch is written to a few of them.
const BELT_CHUNK: u64 = 4 << 20;

/// The chunks the staging belt has before the first scene update: a chunk is a device allocation
/// of [`BELT_CHUNK`] bytes (2 to 3 ms on the 4090's driver and on lavapipe), and the belt makes
/// one when it has none that the GPU is done with. The first Edit of a context that had not
/// uploaded much, or whose earlier uploads the GPU still held, paid for that in its frame (#236: the
/// first hardware Edit by the ground was 5.7 ms, 3.2 of them in the write, and compute's 1.9 with
/// 0.4). Three are one in use, one the GPU has, and one to spare; a belt that needs more keeps them.
const BELT_WARM_CHUNKS: usize = 3;

/// A [`wgpu::util::StagingBelt`] that keeps the total size of the chunks it has made, so that the
/// bench can report the staging memory (the belt does not expose its chunks). A chunk is kept by
/// the belt until it is dropped, so counting each buffer once is its size.
struct TrackedBelt {
    inner: wgpu::util::StagingBelt,
    chunks: HashSet<wgpu::Buffer>,
    bytes: u64,
}

impl TrackedBelt {
    fn new(device: wgpu::Device, chunk_size: u64) -> Self {
        Self {
            inner: wgpu::util::StagingBelt::new(device, chunk_size),
            chunks: HashSet::new(),
            bytes: 0,
        }
    }

    fn allocate(
        &mut self,
        size: wgpu::BufferSize,
        alignment: wgpu::BufferSize,
    ) -> wgpu::BufferSlice<'_> {
        let Self {
            inner,
            chunks,
            bytes,
        } = self;
        let slice = inner.allocate(size, alignment);
        let buffer = slice.buffer().clone();
        if chunks.insert(buffer.clone()) {
            *bytes += buffer.size();
        }
        slice
    }

    fn write_buffer(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Buffer,
        offset: u64,
        size: wgpu::BufferSize,
    ) -> wgpu::BufferViewMut {
        let alignment = wgpu::BufferSize::new(4).expect("a word");
        let slice = self.allocate(size, alignment);
        encoder.copy_buffer_to_buffer(slice.buffer(), slice.offset(), target, offset, size.get());
        slice
            .get_mapped_range_mut()
            .expect("a mapped staging belt slice")
    }

    fn finish(&mut self) {
        self.inner.finish();
    }

    fn recall(&mut self) {
        self.inner.recall();
    }

    fn bytes(&self) -> u64 {
        self.bytes
    }
}

/// Gives `belt` [`BELT_WARM_CHUNKS`] chunks that are free to be written to.
fn warm_belt(device: &wgpu::Device, belt: &mut TrackedBelt) {
    let size = wgpu::BufferSize::new(BELT_CHUNK).expect("a chunk is not empty");
    let align = wgpu::BufferSize::new(4).expect("a word");
    // A request of a whole chunk fills the one it is given, so that the next makes another.
    for _ in 0..BELT_WARM_CHUNKS {
        belt.allocate(size, align);
    }
    belt.finish();
    belt.recall();
    // A chunk is free for the belt once the device has told it so, which it does when it is
    // polled: without this the first write would find none, and make one.
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
}

/// Where the emitters' buffer is bound, in group 1 of the kernels that sample them (`emitters` in
/// `emitters.wgsl`).
pub(crate) const EMITTERS_BINDING: u32 = 18;

/// The radiance cache's table, for tests (`Offscreen::read_radiance_cache`).
pub(crate) fn radiance_cache_buffer(tracer: &Tracer) -> &wgpu::Buffer {
    &tracer.gi_cache
}

/// Where the radiance cache is bound (`gi_cache` in `cache.wgsl`).
const GI_CACHE_BINDING: u32 = 19;

/// The GPU buffer for `emitters`.
fn emitter_buffer(device: &wgpu::Device, emitters: &Emitters) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("emitters"),
        contents: bytemuck::cast_slice(&emitters.words),
        usage: wgpu::BufferUsages::STORAGE,
    })
}

pub(crate) fn layout_entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    }
}

pub(crate) fn buffer_binding(ty: wgpu::BufferBindingType) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty,
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

pub(crate) const STORAGE_READ: wgpu::BufferBindingType =
    wgpu::BufferBindingType::Storage { read_only: true };
const STORAGE_WRITE: wgpu::BufferBindingType =
    wgpu::BufferBindingType::Storage { read_only: false };

/// What differs between the two passes that trace reflection rays ([`Tracer::dispatch_water`],
/// [`Tracer::dispatch_specular`]): the name it is timed by, its layout and pipeline, the images it
/// writes, and whether it traces at all.
struct ReflectionPass<'a> {
    name: &'static str,
    layout: &'a wgpu::BindGroupLayout,
    pipeline: &'a wgpu::ComputePipeline,
    outputs: &'a [wgpu::BindGroupEntry<'a>],
    traces: bool,
}

/// The bind group layouts of the passes that trace the Planet.
struct PassLayouts<'a> {
    camera: &'a wgpu::BindGroupLayout,
    scene: &'a wgpu::BindGroupLayout,
    normals: &'a wgpu::BindGroupLayout,
    shadows: &'a wgpu::BindGroupLayout,
    mist_sun: &'a wgpu::BindGroupLayout,
    gi: &'a wgpu::BindGroupLayout,
    gi_resolve: &'a wgpu::BindGroupLayout,
    samples: &'a wgpu::BindGroupLayout,
    shade: &'a wgpu::BindGroupLayout,
    water: &'a wgpu::BindGroupLayout,
    specular: &'a wgpu::BindGroupLayout,
    sky_probe: &'a wgpu::BindGroupLayout,
}

/// The pipelines that read the Planet's bricks, made for `pages` of brick pages in the shaders.
struct PassPipelines {
    primary: wgpu::ComputePipeline,
    reference: wgpu::ComputePipeline,
    normals: wgpu::ComputePipeline,
    shadows: wgpu::ComputePipeline,
    mist_sun: wgpu::ComputePipeline,
    gi: wgpu::ComputePipeline,
    gi_resolve: wgpu::ComputePipeline,
    samples: wgpu::ComputePipeline,
    shade: wgpu::ComputePipeline,
    water: wgpu::ComputePipeline,
    specular: wgpu::ComputePipeline,
    sky_probe: wgpu::ComputePipeline,
}

impl PassPipelines {
    fn build(
        device: &wgpu::Device,
        layouts: &PassLayouts,
        hw: Option<&HwLayout>,
        reference: ReferenceOptions,
        pages: &ShaderPages,
    ) -> Self {
        let make = |label, source, entry, group_1, constants: &[(&str, f64)]| {
            compute_pipeline(
                device,
                label,
                source,
                entry,
                group_1,
                layouts.scene,
                hw,
                constants,
                pages,
            )
        };
        Self {
            primary: make("primary", shaders::PRIMARY, "primary", layouts.camera, &[]),
            reference: make(
                "reference",
                shaders::PATHTRACE,
                "reference",
                layouts.camera,
                &reference.constants(),
            ),
            normals: make("normals", shaders::SHADE, "normals", layouts.normals, &[]),
            shadows: make("shadows", shaders::SHADE, "shadows", layouts.shadows, &[]),
            mist_sun: make(
                "mist sun",
                shaders::SHADE,
                "mist_sun",
                layouts.mist_sun,
                &[],
            ),
            gi: make("gi", shaders::SHADE, "gi_trace", layouts.gi, &[]),
            gi_resolve: make(
                "gi resolve",
                shaders::SHADE,
                "gi_resolve",
                layouts.gi_resolve,
                &[],
            ),
            samples: make(
                "denoise samples",
                shaders::SHADE,
                "gi_samples",
                layouts.samples,
                &[],
            ),
            shade: make("shade", shaders::SHADE, "shade_pass", layouts.shade, &[]),
            water: make("water", shaders::SHADE, "water_pass", layouts.water, &[]),
            specular: make(
                "specular",
                shaders::SHADE,
                "specular",
                layouts.specular,
                &[],
            ),
            sky_probe: make(
                "sky probe",
                shaders::SKY_PROBE,
                "sky_probe",
                layouts.sky_probe,
                &[],
            ),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_pipeline(
    device: &wgpu::Device,
    label: &str,
    source: &str,
    entry_point: &str,
    group_1: &wgpu::BindGroupLayout,
    group_0: &wgpu::BindGroupLayout,
    hw: Option<&HwLayout>,
    constants: &[(&str, f64)],
    pages: &ShaderPages,
) -> wgpu::ComputePipeline {
    let source = shaders::paged(source, pages.page_shift, pages.pages);
    // The hardware backend replaces the module's walk of the Planet with ray queries (group 2).
    let source = match hw {
        Some(hw) => shaders::hardware(&source, hw.any_hit_shadows),
        None => source,
    };
    // lavapipe alone (#712).
    let source = if device.adapter_info().driver == "llvmpipe" {
        shaders::llvmpipe(&source, entry_point).into_owned()
    } else {
        source
    };
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(group_0), Some(group_1), hw.map(|h| &h.layout)],
        immediate_size: 0,
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        module: &module,
        entry_point: Some(entry_point),
        compilation_options: wgpu::PipelineCompilationOptions {
            constants,
            ..Default::default()
        },
        cache: None,
    })
}

/// What the scene's storage buffers are for: read by the walk, written to, and copied from when
/// one grows into a bigger buffer.
const STORAGE_USAGE: wgpu::BufferUsages = wgpu::BufferUsages::STORAGE
    .union(wgpu::BufferUsages::COPY_DST)
    .union(wgpu::BufferUsages::COPY_SRC);

/// The most bytes that one `write_buffer` of a rebuild carries.
const REBUILD_WRITE: usize = 64 << 20;

/// A storage buffer holding `words`, with room for `spare` more words (as far as the device's
/// limit allows), padded to a non-empty size as bindings must be. Returns it and its size in
/// words. It can be written to with `COPY_DST`.
///
/// Only the first `filled` words are written; the rest are zero, as `words` has them (the buffers
/// of rings are made roomy, and half of what a rebuild would write is zeros). With a `queue` and a
/// long tail of zeros the buffer is made unmapped, which the GPU clears by itself, and the words
/// are written through the queue, so the host copies `filled` words and not all. Without one, it
/// is made mapped (which is cleared on the host), and still only `filled` are copied.
fn storage_buffer(
    device: &wgpu::Device,
    queue: Option<&wgpu::Queue>,
    label: &str,
    words: &[u32],
    filled: usize,
    spare: usize,
) -> Result<(wgpu::Buffer, usize)> {
    let limit = device.limits().max_storage_buffer_binding_size;
    if words.len() as u64 * 4 > limit {
        return Err(format!(
            "{label} needs {} bytes, more than the device's {limit} limit",
            words.len() * 4
        )
        .into());
    }
    let filled = filled.min(words.len());
    let capacity = (words.len() + spare).min((limit / 4) as usize).max(4);
    // A tail of at least half is what writing through the queue is for: it costs a copy of its
    // own for each part.
    let through_queue = queue.filter(|_| filled * 2 <= capacity && filled > 0);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: capacity as u64 * 4,
        usage: STORAGE_USAGE,
        mapped_at_creation: through_queue.is_none(),
    });
    let used: &[u8] = bytemuck::cast_slice(&words[..filled]);
    if let Some(queue) = through_queue {
        for (i, part) in used.chunks(REBUILD_WRITE).enumerate() {
            queue.write_buffer(&buffer, (i * REBUILD_WRITE) as u64, part);
        }
    } else {
        {
            let mut view = buffer
                .get_mapped_range_mut(..)
                .expect("a buffer created mapped");
            view.slice(..used.len()).copy_from_slice(used);
        }
        buffer.unmap();
    }
    Ok((buffer, capacity))
}

/// Writes `words` to `buffer`, starting at word `at`, and returns the bytes written.
fn write_words(queue: &wgpu::Queue, buffer: &wgpu::Buffer, words: &[u32], at: usize) -> u64 {
    queue.write_buffer(buffer, at as u64 * 4, bytemuck::cast_slice(words));
    words.len() as u64 * 4
}

/// The bytes that copying `update` to the GPU copy of `scene` writes, worked out on the CPU: what
/// [`Tracer::update_scene`] adds to [`Tracer::uploaded_bytes`], the same on every machine. A
/// rebuild writes all five buffers (the Planet's buffers have no room to spare for rings), and a
/// patch of rings the header, if the levels changed, and the words it lists. A `Patched` update is
/// counted as if it fits the buffers; it is not made for rings, which the bench streams.
pub fn upload_bytes(scene: &Scene, update: &SceneUpdate) -> u64 {
    upload_cost(scene, update).bytes
}

/// What copying `update` to the GPU copy of `scene` costs, worked out on the CPU: the bytes
/// ([`upload_bytes`]) and the copies, each a barrier of its own (0 for a rebuild, which makes new
/// buffers). A buffer that grew is not counted: the GPU copies what it had, and the host writes
/// none of it.
pub fn upload_cost(scene: &Scene, update: &SceneUpdate) -> UploadCost {
    let bytes_only = |bytes| UploadCost { bytes, writes: 0 };
    match update {
        SceneUpdate::Rebuilt => {
            let spare = |len: usize| {
                if scene.is_rings() {
                    0
                } else {
                    spare_words(len)
                }
            };
            let words = |len: usize, spare: usize| (len + spare).max(4) as u64 * 4;
            bytes_only(
                size_of::<SceneHeader>() as u64
                    + words(scene.table.len(), 0)
                    + words(scene.regions.len(), 0)
                    + words(scene.brick_refs.len(), spare(scene.brick_refs.len()))
                    + words(scene.bricks.len(), spare(scene.bricks.len())),
            )
        }
        SceneUpdate::Rings(patch) => patch.cost(),
        SceneUpdate::Patched {
            regions,
            brick_refs_from,
            bricks_from,
        } => {
            let tail = |words: &[u32], from: usize| words.len().saturating_sub(from) as u64 * 4;
            bytes_only(
                regions.len() as u64 * REGION_WORDS as u64 * 4
                    + tail(&scene.brick_refs, *brick_refs_from)
                    + tail(&scene.bricks, *bricks_from),
            )
        }
    }
}

/// The Planet's packed bricks on the GPU. The buffers of an ordinary scene have room to grow,
/// since an Edit appends to `brick_refs` and `bricks` (see [`Scene::update`]); those of rings
/// are as big as the scene's, and one that the scene makes longer is made bigger on its own
/// ([`SceneBuffers::grow`]).
///
/// The bricks are split across `paging.pages` storage buffers, each of `paging.page_words` words
/// (#438). A page is made when the scene first writes into it, at its full page size: a page that
/// fills is followed by a new page rather than the old pages being copied into one bigger buffer.
/// The shaders select the page from the high bits of a brick word offset.
struct SceneBuffers {
    header: wgpu::Buffer,
    table: wgpu::Buffer,
    regions: wgpu::Buffer,
    brick_refs: wgpu::Buffer,
    /// The brick pages made so far; a page not yet needed is `None` and bound to a zero dummy.
    pages: Vec<Option<wgpu::Buffer>>,
    /// Bound to any page that is not made yet, so the bind group is always whole.
    dummy: wgpu::Buffer,
    paging: ScenePaging,
    /// Sizes of `table`, `regions`, `brick_refs` and the words the pages address, in words.
    capacity: [usize; 4],
    /// Bytes of GPU memory in the scene's buffers (the pages made count, not the unused address
    /// space).
    bytes: u64,
    /// How many times each of `table`, `regions`, `brick_refs` and `bricks` (a page added) has
    /// been replaced by a bigger one: a buffer that did not grow has the generation it had. **A
    /// full [`SceneBuffers::new`] (a rebuild) makes all of them again and starts at 0**: a count
    /// of growths is only meaningful between rebuilds.
    generation: [u32; 4],
    group: wgpu::BindGroup,
}

/// The usages of a bricks page: read and written by the shaders, written by the host through the
/// queue, and copied from when a scene is rebuilt.
const PAGE_BYTES_WRITE: usize = REBUILD_WRITE;

fn bricks_page(
    device: &wgpu::Device,
    queue: Option<&wgpu::Queue>,
    label: &str,
    capacity_words: usize,
    filled: Option<&[u32]>,
) -> wgpu::Buffer {
    let size = capacity_words as u64 * 4;
    if let Some(words) = filled {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: STORAGE_USAGE,
            mapped_at_creation: queue.is_none(),
        });
        if let Some(queue) = queue {
            for (i, part) in bytemuck::cast_slice::<u32, u8>(words)
                .chunks(PAGE_BYTES_WRITE)
                .enumerate()
            {
                queue.write_buffer(&buffer, (i * PAGE_BYTES_WRITE) as u64, part);
            }
        } else if !words.is_empty() {
            let mut view = buffer
                .get_mapped_range_mut(..)
                .expect("a buffer created mapped");
            view.slice(..words.len() * 4)
                .copy_from_slice(bytemuck::cast_slice(words));
            drop(view);
        }
        if queue.is_none() {
            buffer.unmap();
        }
        buffer
    } else {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: STORAGE_USAGE,
            mapped_at_creation: false,
        })
    }
}

/// The words the pages must address (`required`) and the words they reserve (`reserved`) for
/// `scene`: a ring scene's own length for both; a flat scene's own length (and `end`, the last
/// word an update writes) for the required space, and the old single buffer's room
/// (`spare_words`) as well for the reserve, capped at the page address space for room but never
/// silently dropping scene words. An over-size scene is an `Err`: its bricks would read past the
/// last page as air or another brick.
fn bricks_layout(scene: &Scene, paging: ScenePaging, end: usize) -> Result<(usize, usize, bool)> {
    if scene.bricks.len() > paging.bricks_words {
        return Err(format!(
            "the scene's bricks need {} words, more than the device's {} words in {} pages",
            scene.bricks.len(),
            paging.bricks_words,
            paging.pages
        )
        .into());
    }
    if end > paging.bricks_words {
        return Err(format!(
            "the scene's bricks need {end} words, more than the device's {} words in {} pages",
            paging.bricks_words, paging.pages
        )
        .into());
    }
    let rings = scene.is_rings();
    let required = if rings {
        scene.bricks.len()
    } else {
        scene.bricks.len().max(end)
    };
    let reserved = if rings {
        scene.bricks.len()
    } else {
        (scene.bricks.len() + spare_words(scene.bricks.len()))
            .max(required)
            .min(paging.bricks_words)
    };
    Ok((required, reserved, rings))
}

/// How many pages `words` need at `paging`'s page size.
fn pages_for(words: usize, paging: ScenePaging) -> usize {
    if words == 0 {
        0
    } else {
        (words - 1) / paging.page_words + 1
    }
}

impl SceneBuffers {
    fn new(
        device: &wgpu::Device,
        queue: Option<&wgpu::Queue>,
        layout: &wgpu::BindGroupLayout,
        scene: &Scene,
        paging: ScenePaging,
    ) -> Result<Self> {
        if scene.bricks_page_words() > paging.page_words {
            return Err(format!(
                "the scene is laid out for pages of {} words, more than the device's {} words",
                scene.bricks_page_words(),
                paging.page_words
            )
            .into());
        }
        let header = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("scene header"),
            contents: bytemuck::bytes_of(&SceneHeader::new(scene)),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let spare = |len| {
            if scene.is_rings() {
                0
            } else {
                spare_words(len)
            }
        };
        let (refs_filled, bricks_filled) = scene.filled_words();
        let (table, table_capacity) = storage_buffer(
            device,
            queue,
            "region table",
            &scene.table,
            scene.table.len(),
            0,
        )?;
        let (regions, regions_capacity) = storage_buffer(
            device,
            queue,
            "regions",
            &scene.regions,
            scene.regions.len(),
            0,
        )?;
        let (brick_refs, refs_capacity) = storage_buffer(
            device,
            queue,
            "brick refs",
            &scene.brick_refs,
            refs_filled,
            spare(scene.brick_refs.len()),
        )?;
        let dummy = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bricks dummy page"),
            size: 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // A ring scene's pages are made at the device page size: a page that fills is followed by
        // a new page, with no old page copied. A flat scene (the patch bench and tests) is packed
        // in the old single buffer's room (`spare_words`), so its small scenes stay small pages.
        let (_, total, rings) = bricks_layout(scene, paging, scene.bricks.len())?;
        let needed_pages = pages_for(total, paging);
        if needed_pages > paging.pages as usize {
            return Err(format!(
                "the scene's bricks need {needed_pages} pages, more than the device's {}",
                paging.pages
            )
            .into());
        }
        let mut pages: Vec<Option<wgpu::Buffer>> = (0..paging.pages).map(|_| None).collect();
        for (i, slot) in pages.iter_mut().take(needed_pages).enumerate() {
            let start = i * paging.page_words;
            let capacity = if rings {
                paging.page_words
            } else {
                (total - start).min(paging.page_words)
            };
            let end = (start + capacity).min(bricks_filled);
            let filled = if start < end {
                &scene.bricks[start..end]
            } else {
                &[]
            };
            *slot = Some(bricks_page(
                device,
                queue,
                "bricks page",
                capacity,
                Some(filled),
            ));
        }
        let group = Self::bind(
            device,
            layout,
            &header,
            &table,
            &regions,
            &brick_refs,
            &pages,
            &dummy,
            paging.pages,
        );
        let mut buffers = Self {
            group,
            header,
            table,
            regions,
            brick_refs,
            pages,
            dummy,
            paging,
            capacity: [
                table_capacity,
                regions_capacity,
                refs_capacity,
                paging.bricks_words,
            ],
            bytes: 0,
            generation: [0; 4],
        };
        buffers.bytes = buffers.measure();
        Ok(buffers)
    }

    #[allow(clippy::too_many_arguments)]
    fn bind(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        header: &wgpu::Buffer,
        table: &wgpu::Buffer,
        regions: &wgpu::Buffer,
        brick_refs: &wgpu::Buffer,
        pages: &[Option<wgpu::Buffer>],
        dummy: &wgpu::Buffer,
        page_count: u32,
    ) -> wgpu::BindGroup {
        let mut entries: Vec<wgpu::BindGroupEntry> = [header, table, regions, brick_refs]
            .into_iter()
            .enumerate()
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding: binding as u32,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        for page in 0..page_count {
            let buffer = pages
                .get(page as usize)
                .and_then(|p| p.as_ref())
                .unwrap_or(dummy);
            entries.push(wgpu::BindGroupEntry {
                binding: 4 + page,
                resource: buffer.as_entire_binding(),
            });
        }
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene"),
            layout,
            entries: &entries,
        })
    }

    fn rebuild_group(&mut self, device: &wgpu::Device, layout: &wgpu::BindGroupLayout) {
        self.group = Self::bind(
            device,
            layout,
            &self.header,
            &self.table,
            &self.regions,
            &self.brick_refs,
            &self.pages,
            &self.dummy,
            self.paging.pages,
        );
    }

    /// How many pages from the first the scene has made (1 at least): the pages the shaders must
    /// choose between. Pages are made in order, so this is one past the last one made.
    fn pages_made(&self) -> u32 {
        self.pages
            .iter()
            .rposition(|page| page.is_some())
            .map_or(1, |last| last as u32 + 1)
    }

    fn measure(&self) -> u64 {
        [&self.header, &self.table, &self.regions, &self.brick_refs]
            .iter()
            .map(|buffer| buffer.size())
            .sum::<u64>()
            + self.dummy.size()
            + self
                .pages
                .iter()
                .flatten()
                .map(|buffer| buffer.size())
                .sum::<u64>()
    }

    /// Makes sure the pages that cover the scene's bricks (at least the first `end` words) are
    /// made, and grow a page whose capacity is too small for its share. A page that grows copies
    /// only itself, never the older pages; a page that is added has no old words to copy. Returns
    /// whether any page changed, and the bytes copied on the GPU, and adds the new buffers' bytes
    /// to `peak_extra`.
    fn ensure_pages(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        end: usize,
        peak_extra: &mut u64,
    ) -> Result<(bool, u64)> {
        let (required, reserved, rings) = bricks_layout(scene, self.paging, end)?;
        let need = pages_for(required, self.paging);
        if need > self.paging.pages as usize {
            return Err(format!(
                "the scene's bricks need {need} pages, more than the device's {}",
                self.paging.pages
            )
            .into());
        }
        let mut changed = false;
        let mut copied = 0;
        for i in 0..need {
            let start = i * self.paging.page_words;
            let capacity = if rings {
                self.paging.page_words
            } else {
                (reserved - start).min(self.paging.page_words)
            };
            let required_capacity = if rings {
                self.paging.page_words
            } else {
                (required - start).min(self.paging.page_words)
            };
            let size = required_capacity as u64 * 4;
            match &mut self.pages[i] {
                None => {
                    let page = bricks_page(device, None, "bricks page", capacity, None);
                    *peak_extra += page.size();
                    self.pages[i] = Some(page);
                    changed = true;
                }
                Some(old) if old.size() < size => {
                    let bigger = bricks_page(device, None, "bricks page", capacity, None);
                    if old.size() > 0 {
                        encoder.copy_buffer_to_buffer(old, 0, &bigger, 0, old.size());
                        copied += old.size();
                    }
                    *peak_extra += bigger.size();
                    self.pages[i] = Some(bigger);
                    changed = true;
                }
                Some(_) => {}
            }
        }
        if changed {
            self.generation[3] += 1;
        }
        Ok((changed, copied))
    }

    /// Replaces the scene's buffers with `scene` for a rebuild, reusing the existing page buffers
    /// when they are big enough: a ring page is a fixed device page size, so a rebuild does not
    /// hold two full sets of pages (#438). The new words are written through `queue`. Returns the
    /// bytes of the buffers made besides the old ones (for the rebuild peak).
    fn rebuild(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        scene: &Scene,
    ) -> Result<u64> {
        let paging = self.paging;
        let (_, total, rings) = bricks_layout(scene, paging, scene.bricks.len())?;
        let needed_pages = pages_for(total, paging);
        if needed_pages > paging.pages as usize {
            return Err(format!(
                "the scene's bricks need {needed_pages} pages, more than the device's {}",
                paging.pages
            )
            .into());
        }
        let header = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("scene header"),
            contents: bytemuck::bytes_of(&SceneHeader::new(scene)),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let spare = |len| {
            if scene.is_rings() {
                0
            } else {
                spare_words(len)
            }
        };
        let (refs_filled, bricks_filled) = scene.filled_words();
        let (table, table_capacity) = storage_buffer(
            device,
            Some(queue),
            "region table",
            &scene.table,
            scene.table.len(),
            0,
        )?;
        let (regions, regions_capacity) = storage_buffer(
            device,
            Some(queue),
            "regions",
            &scene.regions,
            scene.regions.len(),
            0,
        )?;
        let (brick_refs, refs_capacity) = storage_buffer(
            device,
            Some(queue),
            "brick refs",
            &scene.brick_refs,
            refs_filled,
            spare(scene.brick_refs.len()),
        )?;
        let mut extra = header.size() + table.size() + regions.size() + brick_refs.size();
        let mut old_pages: Vec<Option<wgpu::Buffer>> = std::mem::take(&mut self.pages);
        let mut pages: Vec<Option<wgpu::Buffer>> = (0..paging.pages).map(|_| None).collect();
        for (i, slot) in pages.iter_mut().enumerate() {
            if i >= needed_pages {
                continue;
            }
            let start = i * paging.page_words;
            let capacity = if rings {
                paging.page_words
            } else {
                (total - start).min(paging.page_words)
            };
            let wanted = capacity as u64 * 4;
            let old = old_pages.get_mut(i).and_then(|page| page.take());
            let page = match old {
                Some(old) if old.size() >= wanted => old,
                _ => {
                    let page = bricks_page(device, None, "bricks page", capacity, None);
                    extra += page.size();
                    page
                }
            };
            let end = (start + capacity).min(bricks_filled);
            if start < end {
                let bytes: &[u8] = bytemuck::cast_slice(&scene.bricks[start..end]);
                for (chunk, part) in bytes.chunks(PAGE_BYTES_WRITE).enumerate() {
                    queue.write_buffer(&page, (chunk * PAGE_BYTES_WRITE) as u64, part);
                }
            }
            *slot = Some(page);
        }
        self.header = header;
        self.table = table;
        self.regions = regions;
        self.brick_refs = brick_refs;
        self.pages = pages;
        self.capacity = [
            table_capacity,
            regions_capacity,
            refs_capacity,
            paging.bricks_words,
        ];
        self.generation = [0; 4];
        self.rebuild_group(device, layout);
        self.bytes = self.measure();
        Ok(extra)
    }

    /// Makes each unpaged buffer that is shorter than the scene's (`table`, `regions`,
    /// `brick_refs`) a new one of the scene's length, and copies what it had into it with
    /// `encoder`: on the GPU, the host writes none of it. The buffers that did not grow are the
    /// same buffers. Returns the bytes copied; the bind group is made again if any buffer was
    /// replaced. `peak_extra` is added the bytes of the new buffers, which exist along with the
    /// old ones until the copy is done. The bricks are paged and are grown by
    /// [`SceneBuffers::ensure_pages`], without copying old pages.
    fn grow(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        peak_extra: &mut u64,
    ) -> Result<u64> {
        let limit = device
            .limits()
            .max_storage_buffer_binding_size
            .min(device.limits().max_buffer_size);
        let mut copied = 0;
        for (i, (label, len)) in [
            ("region table", scene.table.len()),
            ("regions", scene.regions.len()),
            ("brick refs", scene.brick_refs.len()),
        ]
        .into_iter()
        .enumerate()
        {
            if len <= self.capacity[i] {
                continue;
            }
            if len as u64 * 4 > limit {
                return Err(format!(
                    "{label} needs {} bytes, more than the device's {limit} limit",
                    len * 4
                )
                .into());
            }
            let bigger = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: len as u64 * 4,
                usage: STORAGE_USAGE,
                mapped_at_creation: false,
            });
            let old = match i {
                0 => &mut self.table,
                1 => &mut self.regions,
                _ => &mut self.brick_refs,
            };
            encoder.copy_buffer_to_buffer(old, 0, &bigger, 0, old.size());
            copied += old.size();
            // Until the copy is done, which the GPU does after this is submitted, both exist.
            *peak_extra += bigger.size();
            *old = bigger;
            self.capacity[i] = len;
            self.generation[i] += 1;
        }
        if copied > 0 {
            self.rebuild_group(device, layout);
            self.bytes = self.measure();
        }
        Ok(copied)
    }
}

impl Tracer {
    /// Uploads `scene` and the built-in Material table, and builds the pipelines.
    pub fn new(device: &wgpu::Device, scene: &Scene) -> Result<Self> {
        Self::with_materials(device, scene, MaterialTable::built_in())
    }

    /// Replaces the Planet being drawn with `scene`: what the window does when the Planet it is
    /// loading is ready. The tracer is rebuilt, and **keeps the settings of the one it replaces**:
    /// the Planet's ground level (without it the camera is in space in the atmosphere's eyes, and
    /// the sky is black and the sun unattenuated, #203), the look, the stages, the night, the debug
    /// view, the seed and the rest of what a caller set on it. The new Planet counts as the sun
    /// jumping ([`Tracer::sun_changed`]), as it starts the views and the caches over.
    ///
    /// **It keeps the ray backend too** (#50): a tracer on the hardware backend is rebuilt on the
    /// hardware backend, with the same shadow-ray variant, its acceleration structures made for
    /// `scene` with the frame starting at `camera` (Voxels of level 0; the camera that was last
    /// drawn from). The built-in Materials are the new tracer's, as they were.
    pub fn replace_scene(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        camera: [f64; 3],
    ) -> Result<()> {
        self.switch_backend(device, queue, scene, camera, self.backend())
    }

    /// A tracer for `scene` on the ray backend `backend` (#50), with the built-in Materials: the
    /// hardware ones need a device with ray queries ([`crate::choose_backend`]), and `camera` is
    /// where their frame starts.
    pub fn on_backend(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        camera: [f64; 3],
        backend: crate::RtBackend,
    ) -> Result<Self> {
        if backend.is_hardware() {
            Self::hardware(
                device,
                queue,
                scene,
                None,
                camera,
                backend == crate::RtBackend::Hardware,
            )
        } else {
            Self::with_materials_on_queue(device, queue, scene, MaterialTable::built_in())
        }
    }

    /// Which ray backend this tracer runs (see [`crate::RtBackend`]).
    pub fn backend(&self) -> crate::RtBackend {
        match &self.hw {
            None => crate::RtBackend::Compute,
            Some(hw) if hw.layout.any_hit_shadows => crate::RtBackend::Hardware,
            Some(_) => crate::RtBackend::HardwareNearest,
        }
    }

    /// Rebuilds the tracer for `scene` on `backend`, keeping every setting that
    /// [`Tracer::replace_scene`] keeps: what the player's change of the ray backend does (#50). A
    /// hardware `backend` needs a device with ray queries ([`crate::choose_backend`]). If it fails,
    /// the tracer is as it was.
    pub fn switch_backend(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        camera: [f64; 3],
        backend: crate::RtBackend,
    ) -> Result<()> {
        let mut next = Self::on_backend(device, queue, scene, camera, backend)?;
        next.debug_view = self.debug_view;
        next.ground_level = self.ground_level;
        next.air_radius_m = self.air_radius_m;
        next.weather = self.weather;
        next.falls = self.falls.clone();
        // The tier is not copied: it is the machine's again, read from the adapter's answer that
        // the new tracer is told, unless a caller pinned one.
        next.leaf_transmission_depth_pin = self.leaf_transmission_depth_pin;
        next.cloud_pin = self.cloud_pin;
        next.gi_reach_pin = self.gi_reach_pin;
        next.gi_rays_pin = self.gi_rays_pin;
        // The player's cap and the machine's rate are kept; the controller starts again from the
        // top of the new tracer's ladder.
        next.cloud_state = std::sync::Mutex::new(CloudState {
            settings: self.cloud_state.lock().unwrap().settings,
            ..CloudState::default()
        });
        next.adapter_ray_queries = self.adapter_ray_queries;
        next.cloud_counters = self.cloud_counters;
        next.look = self.look;
        next.stages = self.stages;
        next.sun_and_sky_only = self.sun_and_sky_only;
        next.flat_ambient = self.flat_ambient;
        next.shadow_rays = self.shadow_rays;
        next.seed = self.seed;
        next.set_night(self.night);
        next.dawn_haze = self.dawn_haze;
        next.humid_haze = self.humid_haze;
        next.key_is_moon = self.key_is_moon;
        // Never back to a count the old tracer's readers have seen.
        next.sun_epoch = self.sun_epoch;
        next.sun_changed();
        *self = next;
        Ok(())
    }

    /// [`Tracer::with_materials`] with the built-in table and the hardware backend (#50) on: the
    /// device must have `EXPERIMENTAL_RAY_QUERY` (see [`crate::choose_backend`]). `camera` is where
    /// the acceleration structures' frame starts; with `any_hit_shadows` a shadow ray ends at the
    /// first hit instead of looking for the nearest.
    pub fn hardware(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        table: Option<&MaterialTable>,
        camera: [f64; 3],
        any_hit_shadows: bool,
    ) -> Result<Self> {
        Self::build(
            device,
            Some(queue),
            scene,
            table.unwrap_or(MaterialTable::built_in()),
            Some((queue, camera, any_hit_shadows)),
        )
    }

    /// Like [`Tracer::new`], with the Material table `table`: for tests of lighting that need
    /// Materials of an albedo or an emission that the shipped table does not have.
    pub fn with_materials(
        device: &wgpu::Device,
        scene: &Scene,
        table: &MaterialTable,
    ) -> Result<Self> {
        Self::build(device, None, scene, table, None)
    }

    /// [`Tracer::with_materials`] with a queue to upload the scene's initial buffers through,
    /// rather than wgpu's mapped-at-creation staging copy of the whole buffer.
    pub(crate) fn with_materials_on_queue(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        table: &MaterialTable,
    ) -> Result<Self> {
        Self::build(device, Some(queue), scene, table, None)
    }

    /// [`Tracer::with_materials`] with a forced page layout (tests of paging, #438).
    pub(crate) fn with_materials_paged(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        table: &MaterialTable,
        paging: ScenePaging,
    ) -> Result<Self> {
        Self::build_paged(device, Some(queue), scene, table, None, Some(paging))
    }

    /// [`Tracer::on_backend`] with a forced page layout (for tests that force a tiny page size,
    /// #438). The scene must be laid out for the same or a smaller page.
    #[doc(hidden)]
    pub(crate) fn on_backend_paged(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        camera: [f64; 3],
        backend: crate::RtBackend,
        paging: ScenePaging,
    ) -> Result<Self> {
        let hardware =
            backend
                .is_hardware()
                .then_some((queue, camera, backend == crate::RtBackend::Hardware));
        Self::build_paged(
            device,
            Some(queue),
            scene,
            MaterialTable::built_in(),
            hardware,
            Some(paging),
        )
    }

    /// The constructor of all of them: with `hardware`, the queue and the camera, the hardware
    /// backend.
    fn build(
        device: &wgpu::Device,
        queue: Option<&wgpu::Queue>,
        scene: &Scene,
        table: &MaterialTable,
        hardware: Option<(&wgpu::Queue, [f64; 3], bool)>,
    ) -> Result<Self> {
        Self::build_paged(device, queue, scene, table, hardware, None)
    }

    fn build_paged(
        device: &wgpu::Device,
        queue: Option<&wgpu::Queue>,
        scene: &Scene,
        table: &MaterialTable,
        hardware: Option<(&wgpu::Queue, [f64; 3], bool)>,
        paging: Option<ScenePaging>,
    ) -> Result<Self> {
        let paging = paging
            .unwrap_or_else(|| ScenePaging::for_device(&machine::profile(), &device.limits()));
        let hw_layout = hardware.map(|(_, _, any_hit_shadows)| HwLayout {
            layout: crate::hw::bind_group_layout(device),
            any_hit_shadows,
        });
        let mut scene_entries = vec![
            layout_entry(0, buffer_binding(wgpu::BufferBindingType::Uniform)),
            layout_entry(1, buffer_binding(STORAGE_READ)),
            layout_entry(2, buffer_binding(STORAGE_READ)),
            layout_entry(3, buffer_binding(STORAGE_READ)),
        ];
        for page in 0..paging.pages {
            scene_entries.push(layout_entry(4 + page, buffer_binding(STORAGE_READ)));
        }
        let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene"),
            entries: &scene_entries,
        });
        let scene_buffers = SceneBuffers::new(device, queue, &scene_layout, scene, paging)?;
        // The hardware backend makes its boxes on the GPU, from the scene's buffers.
        let hw = match (hardware, &hw_layout) {
            (Some((queue, camera, _)), Some(hw)) => Some(Hardware {
                scene: crate::hw::HwScene::new(
                    device,
                    queue,
                    hw.layout.clone(),
                    &scene_layout,
                    &scene_buffers.group,
                    scene,
                    camera,
                    paging,
                )?,
                layout: hw.clone(),
            }),
            _ => None,
        };
        let scene_bytes = scene_buffers.bytes;
        let mut belt = TrackedBelt::new(device.clone(), BELT_CHUNK);
        warm_belt(device, &mut belt);

        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("camera, image, accumulation, materials and G-buffer"),
            entries: &[
                layout_entry(0, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(1, storage_texture(HDR_FORMAT)),
                layout_entry(2, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(
                    3,
                    buffer_binding(wgpu::BufferBindingType::Storage { read_only: false }),
                ),
                layout_entry(4, buffer_binding(STORAGE_READ)),
                layout_entry(5, storage_texture(GBUFFER_FORMAT)),
                layout_entry(6, storage_texture(SURFACE_FORMAT)),
                layout_entry(EMITTERS_BINDING, buffer_binding(STORAGE_READ)),
            ]
            .into_iter()
            .chain(AtmosphereTables::layout_entries())
            .collect::<Vec<_>>(),
        });
        let texture = |binding, sample_type| {
            layout_entry(
                binding,
                wgpu::BindingType::Texture {
                    sample_type,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            )
        };
        let uint = wgpu::TextureSampleType::Uint;
        let normals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("smooth normals"),
            entries: &[
                layout_entry(2, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(4, buffer_binding(STORAGE_READ)),
                texture(5, uint),
                texture(6, uint),
                layout_entry(7, storage_texture(NORMALS_FORMAT)),
            ],
        });
        let loaded = wgpu::TextureSampleType::Float { filterable: false };
        let shadows_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sun shadows"),
            entries: &[
                layout_entry(0, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(2, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(4, buffer_binding(STORAGE_READ)),
                texture(5, uint),
                texture(6, uint),
                texture(8, loaded),
                layout_entry(9, storage_texture(SUN_FORMAT)),
            ],
        });
        let mist_sun_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mist sun"),
            entries: &[
                layout_entry(2, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(4, buffer_binding(STORAGE_READ)),
                layout_entry(40, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(41, storage_texture(wgpu::TextureFormat::Rgba32Float)),
            ],
        });
        let mist_feet = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mist feet"),
            size: size_of::<[[[f32; 4]; brick_store::MAX_FALLS]; 2]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mist_sun_shares = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mist sun"),
            size: wgpu::Extent3d {
                width: brick_store::MAX_FALLS as u32,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let gi_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gi"),
            entries: &[
                layout_entry(0, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(2, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(4, buffer_binding(STORAGE_READ)),
                texture(5, uint),
                texture(6, uint),
                texture(8, loaded),
                texture(10, loaded),
                layout_entry(EMITTERS_BINDING, buffer_binding(STORAGE_READ)),
                layout_entry(GI_CACHE_BINDING, buffer_binding(STORAGE_WRITE)),
                layout_entry(20, storage_texture(GI_FORMAT)),
            ]
            .into_iter()
            .chain(AtmosphereTables::layout_entries())
            .chain(crate::clouds::shadow_layout_entries())
            .collect::<Vec<_>>(),
        });
        let gi_resolve_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gi resolve"),
            entries: &[
                layout_entry(2, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(GI_CACHE_BINDING, buffer_binding(STORAGE_WRITE)),
            ],
        });
        let shade_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shade"),
            entries: &[
                layout_entry(0, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(1, storage_texture(HDR_FORMAT)),
                layout_entry(2, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(4, buffer_binding(STORAGE_READ)),
                texture(5, uint),
                texture(6, uint),
                texture(8, loaded),
                layout_entry(EMITTERS_BINDING, buffer_binding(STORAGE_READ)),
                layout_entry(GI_CACHE_BINDING, buffer_binding(STORAGE_WRITE)),
                texture(DENOISED_BINDING, loaded),
                texture(WATER_ALBEDO_BINDING, loaded),
                texture(WATER_MIRROR_BINDING, loaded),
                texture(GLOSSY_BINDING, loaded),
            ]
            .into_iter()
            .chain(AtmosphereTables::layout_entries())
            .chain(crate::clouds::shadow_layout_entries())
            .collect::<Vec<_>>(),
        });
        // The two passes that trace reflection rays, `water` (#369) and `specular` (#404): the
        // camera's rays through the G-buffer, the radiance cache and the emitters (a ray's landing is
        // lit as a bounce's is), the air and the clouds' shadows, and the images each writes.
        let reflection_layout = |label, outputs: &[u32]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &[
                    layout_entry(0, buffer_binding(wgpu::BufferBindingType::Uniform)),
                    layout_entry(2, buffer_binding(wgpu::BufferBindingType::Uniform)),
                    layout_entry(4, buffer_binding(STORAGE_READ)),
                    texture(5, uint),
                    texture(6, uint),
                    texture(8, loaded),
                    layout_entry(EMITTERS_BINDING, buffer_binding(STORAGE_READ)),
                    layout_entry(GI_CACHE_BINDING, buffer_binding(STORAGE_WRITE)),
                ]
                .into_iter()
                .chain(
                    outputs
                        .iter()
                        .map(|&binding| layout_entry(binding, storage_texture(GI_FORMAT))),
                )
                .chain(AtmosphereTables::layout_entries())
                .chain(crate::clouds::shadow_layout_entries())
                .collect::<Vec<_>>(),
            })
        };
        let water_layout = reflection_layout(
            "water",
            &[WATER_ALBEDO_OUT_BINDING, WATER_MIRROR_OUT_BINDING],
        );
        let specular_layout = reflection_layout("specular", &[GLOSSY_OUT_BINDING]);
        // The camera's sky share (#486): the camera, its up, the Materials and the share it writes.
        let sky_probe_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky probe"),
            entries: &[
                layout_entry(0, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(1, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(2, buffer_binding(STORAGE_WRITE)),
                layout_entry(4, buffer_binding(STORAGE_READ)),
            ],
        });
        let sky_probe_view = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky probe view"),
            size: size_of::<[f32; 4]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let samples_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("denoise samples"),
            entries: &[
                layout_entry(0, buffer_binding(wgpu::BufferBindingType::Uniform)),
                layout_entry(2, buffer_binding(wgpu::BufferBindingType::Uniform)),
                texture(5, uint),
                texture(6, uint),
                texture(8, loaded),
                texture(10, loaded),
                texture(21, loaded),
                layout_entry(22, storage_texture(SAMPLES_FORMAT)),
            ],
        });
        let packed = gpu_materials::pack(table);
        let materials_hash = crate::reference_mean::fnv1a(bytemuck::cast_slice(&packed));
        let materials = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("materials"),
            contents: bytemuck::cast_slice(&packed),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera"),
            size: size_of::<CameraUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame"),
            size: size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let gi_cache = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("radiance cache"),
            size: GI_CACHE_SLOTS * GI_SLOT_WORDS * 4,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        // The camera's table of the sky's light (#486), built here and not in the first frame.
        camera_exposure::sky_light(0.0, 1.0);
        let shader_pages = scene_buffers.pages_made();
        let pipelines = PassPipelines::build(
            device,
            &PassLayouts {
                camera: &camera_layout,
                scene: &scene_layout,
                normals: &normals_layout,
                shadows: &shadows_layout,
                mist_sun: &mist_sun_layout,
                gi: &gi_layout,
                gi_resolve: &gi_resolve_layout,
                samples: &samples_layout,
                shade: &shade_layout,
                water: &water_layout,
                specular: &specular_layout,
                sky_probe: &sky_probe_layout,
            },
            hw_layout.as_ref(),
            ReferenceOptions::default(),
            &paging.shader_pages(shader_pages),
        );

        let emissive = emissive_materials(table);
        let emitting = std::time::Instant::now();
        let emitter_index = EmitterIndex::scan(scene, &emissive);
        let emitters = emitter_index.emitters();
        let last_emitters = emitting.elapsed();
        let emitter_buffer = emitter_buffer(device, &emitters);
        let emitters_over_budget = emitter_index.boxes() > emitter_index.budget().boxes;
        Ok(Self {
            scene: scene_buffers,
            scene_layout,
            paging,
            camera_buffer,
            frame_buffer,
            materials,
            materials_hash,
            emissive,
            emitters,
            emitter_buffer,
            shader_pages,
            probe_pipeline: None,
            reference_options: ReferenceOptions::default(),
            reference_pre_exposure: 0,
            pre_exposure_pin: None,
            camera_layout,
            primary: pipelines.primary,
            reference: pipelines.reference,
            normals_layout,
            normals: pipelines.normals,
            shadows_layout,
            shadows: pipelines.shadows,
            mist_sun_layout,
            mist_sun: pipelines.mist_sun,
            mist_feet,
            mist_sun_shares,
            gi_layout,
            gi: pipelines.gi,
            gi_resolve_layout,
            gi_resolve: pipelines.gi_resolve,
            gi_cache,
            gi_frame: 0,
            gi_boost: 0,
            edit_settling: 0,
            gi_boost_box: EVERYWHERE,
            camera_position: [0.0; 3],
            emitter_index,
            emitter_job: None,
            emitters_stale: false,
            emitters_in_background: true,
            emitters_over_budget,
            emitters_ranked_from: None,
            emitters_drawn_from: None,
            flat_ambient: false,
            samples_layout,
            samples: pipelines.samples,
            denoise_pass: denoise::Pass::new(device),
            denoise: Denoise::default(),
            denoise_written: None,
            shade_layout,
            shade: pipelines.shade,
            water_layout,
            water: pipelines.water,
            specular_layout,
            specular: pipelines.specular,
            post: Post::new(device),
            sky_probe_layout,
            sky_probe: pipelines.sky_probe,
            sky_probe_view,
            sun_epoch: 0,
            light_watch: LightWatch::default(),
            light_drops: 0,
            own_light_stale: 0,
            clock_jumped: false,
            jump_drop: true,
            history_sun_epoch: 0,
            night: Night::NONE,
            key_is_moon: false,
            dawn_haze: 1.0,
            humid_haze: 1.0,
            water_time: 0.0,
            water_pin: None,
            gi_reach_pin: None,
            gi_rays_pin: None,
            gi_rays: GiRays::FLOOR,
            gi_rays_control: None,
            gi_rays_clock: None,
            water_wind: None,
            specular_pin: None,
            sun_and_sky_only: false,
            shadow_rays: DEFAULT_SHADOW_RAYS,
            shadow_weight: ShadowWeight::default(),
            atmosphere: AtmosphereTables::new(device),
            ground_level: 0.0,
            air_radius_m: None,
            weather: Weather::Clear,
            falls: Vec::new(),
            leaf_transmission_depth_pin: None,
            cloud_pin: None,
            cloud_state: std::sync::Mutex::new(CloudState::default()),
            adapter_ray_queries: false,
            cloud_counters: false,
            cloud_view: None,
            cloud_test_edge: None,
            clouds: std::sync::Mutex::new(None),
            clouds_reset: std::sync::atomic::AtomicBool::new(false),
            unshadowed: crate::clouds::unshadowed(device),
            look: Look::default(),
            night_look: crate::night::NightLook::default(),
            stages: Stages::default(),
            last_frame_at: None,
            upscale: UpscalePass::new(device),
            sharpening: SHARPENING,
            still: Still::new(),
            scene_epoch: 0,
            cuts: Cuts::default(),
            last_key: None,
            history: History::default(),
            accumulator: Accumulator::new(),
            seed: RNG_SEED,
            debug_view: DebugView::default(),
            uploaded: scene_bytes,
            last_writes: 0,
            last_grown: 0,
            last_grow_time: std::time::Duration::ZERO,
            last_upload_submit: std::time::Duration::ZERO,
            last_queue_submit: std::time::Duration::ZERO,
            last_emitters,
            peak_growth_bytes: 0,
            peak_rebuild_bytes: 0,
            belt,
            hw,
        })
    }

    /// Takes in the emitters of the regions that `update` changed, and builds their light tree
    /// again if they are not what they were (see [`Tracer::refresh_emitters`]). This is made on
    /// every update of the scene, so a dig that opens an emitter to the room is seen by the next
    /// frame's samples.
    fn update_emitters(&mut self, device: &wgpu::Device, scene: &Scene, update: &SceneUpdate) {
        let Applied {
            emitters_changed, ..
        } = self.emitter_index.apply(scene, &self.emissive, update);
        self.emitters_stale |= emitters_changed;
        self.refresh_emitters(device);
        // What an update takes in is what a scan of all of level 0 would find, and the tree is that
        // of the index unless one is still being built (a scan is the cost that this avoids; it is
        // checked where it is cheap, which is everywhere but a scene of thousands of boxes).
        debug_assert!(
            self.emitter_index.boxes() > 2048
                || (self.emitter_index == EmitterIndex::scan(scene, &self.emissive)
                    && (self.emitter_job.is_some()
                        || self.emitters_over_budget
                        || self.emitters == self.emitter_index.emitters())),
            "the emitters of an update are not those of the scene"
        );
    }

    /// Takes the light tree that was being built if it is done, and builds one if the emitters have
    /// changed: here if it is small (or background builds are off), on its own thread if not, which
    /// fills the GPU buffer too, so that a frame never waits for either. One build runs at a time, and the tree in use until it is
    /// done is unbiased (see [`crate::emitters`]).
    fn refresh_emitters(&mut self, device: &wgpu::Device) {
        if let Some(job) = self.emitter_job.take() {
            if self.emitters_in_background && !job.is_finished() {
                self.emitter_job = Some(job);
                return;
            }
            (self.emitters, self.emitter_buffer) =
                job.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
        }
        if !std::mem::take(&mut self.emitters_stale) {
            return;
        }
        let snapshot = self.emitter_index.snapshot();
        let boxes = snapshot.boxes();
        let camera = self.emitters_drawn_from;
        self.emitters_over_budget = boxes > self.emitter_index.budget().boxes;
        self.emitters_ranked_from = camera;
        if self.emitters_in_background && boxes > INLINE_BOXES {
            let device = device.clone();
            self.emitter_job = Some(std::thread::spawn(move || {
                let emitters = snapshot.build(camera);
                let buffer = emitter_buffer(&device, &emitters);
                (emitters, buffer)
            }));
        } else {
            let emitters = snapshot.build(camera);
            if emitters != self.emitters {
                self.emitter_buffer = emitter_buffer(device, &emitters);
                self.emitters = emitters;
            }
        }
    }

    /// For a frame drawn from `camera` (in Voxels): takes in a tree that has been built, and ranks
    /// a scene over its budget again if the camera has moved on.
    fn follow_emitters(&mut self, device: &wgpu::Device, camera: [f64; 3]) {
        self.emitters_drawn_from = Some(camera);
        if self.emitters_over_budget && rank_again(self.emitters_ranked_from, camera) {
            self.emitters_stale = true;
        }
        self.refresh_emitters(device);
    }

    /// Whether a big light tree is built beside the thread that draws (on by default), or on it.
    pub fn set_background_emitters(&mut self, background: bool) {
        self.emitters_in_background = background;
    }

    /// Waits until the tree is that of the emitters as they are now.
    pub fn wait_for_emitters(&mut self, device: &wgpu::Device) {
        let background = std::mem::replace(&mut self.emitters_in_background, false);
        self.refresh_emitters(device);
        self.emitters_in_background = background;
    }

    /// The emitters of the scene as the shaders have them, for tests.
    pub fn emitters(&self) -> &Emitters {
        &self.emitters
    }

    /// Records the primary visibility pass: one ray per pixel of the lit image of `target`, through
    /// the centre of the pixel, from `camera`, lit by `sun`. Nothing carries over from one call
    /// to the next. The passes are timed by `profiler`.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_primary(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        camera: &Camera,
        sun: &Sun,
        target: &Target,
    ) {
        self.gi_frame += 1;
        self.camera_position = camera.position;
        self.follow_emitters(device, camera.position);
        self.follow_hw(
            device,
            queue,
            Some(profiler.frames_begun()),
            camera.position,
        );
        let key = self.settle_key(camera, sun);
        self.note_clouds(camera, &key, target.resolution.internal);
        self.light_camera(camera, sun, &key);
        self.drop_stale_light(encoder, sun);
        self.gi_rays = self.step_gi_rays(profiler);
        // This path runs no denoiser: the frame's uniforms say so (see `write_uniforms`).
        self.denoise_written = None;
        self.write_uniforms(queue, camera, &key, (0, CENTRE, 0), 0, target);
        self.encode_atmosphere(
            device,
            queue,
            profiler,
            encoder,
            camera,
            sun,
            target.resolution.internal,
        );
        // Nothing carries over from one call to the next, the exposure included: it settles at
        // once, on this image. (The radiance cache does: it is the world's, not the image's.)
        self.dispatch_primary(device, queue, profiler, encoder, target, 1.0, None);
        self.gi_boost = self.gi_boost.saturating_sub(1);
        self.own_light_stale = self.own_light_stale.saturating_sub(1);
    }

    /// Records a frame of primary visibility from `camera`, lit by `sun`: the primary pass, one ray
    /// per pixel of the lit image, through a different point of the pixel every frame; then the
    /// upscale pass, which builds the output image from it and from the frames before. Both
    /// passes are timed by `profiler`.
    ///
    /// The uniforms are written when this is called, so each frame must be submitted before the
    /// next is encoded.
    ///
    /// The history starts over for a new `Target`, a new size or scale, or a debug view; not for
    /// what changes in the scene. Ring re-centres, Edits and teleports are left to the clamp to
    /// the new samples and to history that reprojects off the screen: resetting on a ring move
    /// would wipe the history every frame while flying.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_upscaled(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        camera: &Camera,
        sun: &Sun,
        target: &Target,
    ) {
        let rate = post::adaptation_rate(post::NOMINAL_FRAME);
        self.encode_upscaled_adapting(device, queue, profiler, encoder, camera, sun, target, rate);
    }

    /// [`Tracer::encode_upscaled`] with the exposure moving `rate` of the way to its settled value
    /// (1: at once).
    #[allow(clippy::too_many_arguments)]
    pub fn encode_upscaled_at_rate(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        camera: &Camera,
        sun: &Sun,
        target: &Target,
        rate: f32,
    ) {
        self.encode_upscaled_adapting(device, queue, profiler, encoder, camera, sun, target, rate);
    }

    /// [`Tracer::encode_upscaled`], with the exposure moving `rate` of the way to its settled value.
    #[allow(clippy::too_many_arguments)]
    fn encode_upscaled_adapting(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        camera: &Camera,
        sun: &Sun,
        target: &Target,
        rate: f32,
    ) {
        // The key light is settled first: a change of its hands is a new sun (see `KeyLight`).
        let key = self.settle_key(camera, sun);
        self.note_clouds(camera, &key, target.resolution.internal);
        self.light_camera(camera, sun, &key);
        // A jump of the light drops everything of the old one (#509). If it is the clock that
        // jumped, the eye does not adapt from the old time either: the exposure is set at once, as
        // for a first frame.
        let clock_set = self.clock_jumped;
        let dropped = self.drop_stale_light(encoder, sun);
        let rate = if clock_set && dropped { 1.0 } else { rate };
        // A new sun starts the history over, whatever else is the same: the lit image's shadows
        // are the sun's, and nothing of the old sun's is to be carried into the new one.
        if dropped || self.history_sun_epoch != self.sun_epoch {
            self.history.reset();
            self.history_sun_epoch = self.sun_epoch;
        }
        let mut frame = self
            .history
            .begin(target.resolution(), camera, self.debug_view);
        frame.light_settling(self.edit_settling > 0);
        self.gi_frame += 1;
        self.camera_position = camera.position;
        self.follow_emitters(device, camera.position);
        self.follow_hw(
            device,
            queue,
            Some(profiler.frames_begun()),
            camera.position,
        );
        self.denoise_written = Some(frame.write());
        self.gi_rays = self.step_gi_rays(profiler);
        self.write_uniforms(
            queue,
            camera,
            &key,
            (0, frame.jitter(), 0),
            frame.sun_sample(),
            target,
        );
        self.encode_atmosphere(
            device,
            queue,
            profiler,
            encoder,
            camera,
            sun,
            target.resolution.internal,
        );
        // The denoiser's history is the upscaler's: the same cameras, and it starts over with it.
        let denoise = denoise::Frame::new(
            &frame,
            self.stages.smooth_normals,
            (self.gi_boost > 0).then_some(self.gi_boost_box),
            self.post.light().pre_exposure,
            self.post.light().precision,
        );
        self.dispatch_primary(
            device,
            queue,
            profiler,
            encoder,
            target,
            rate,
            Some(&denoise),
        );
        self.gi_boost = self.gi_boost.saturating_sub(1);
        self.own_light_stale = self.own_light_stale.saturating_sub(1);
        self.edit_settling = self.edit_settling.saturating_sub(1);
        self.upscale.encode(
            device,
            queue,
            profiler,
            encoder,
            &frame,
            target,
            self.sharpening,
        );
    }

    /// Records one more sample of the reference path tracer for every pixel of the reference image
    /// of `target`, added to the running mean there. If the camera, the sun or the size of
    /// `target` differs from the last call, the mean starts over.
    ///
    /// The uniforms are written when this is called, so each sample must be submitted before the
    /// next is encoded. The pass is timed by `profiler`.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_reference(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        camera: &Camera,
        sun: &Sun,
        target: &Target,
    ) {
        self.encode_reference_batch(device, queue, profiler, encoder, camera, sun, target, 1);
    }

    /// Records `samples` more samples of the reference path tracer in **one dispatch**, for every
    /// pixel of the reference image of `target`: each pixel takes them one after the other and
    /// adds them to the running mean, which is written once. The accumulation is what the same
    /// number of single samples ([`Tracer::encode_reference`]) would have made, bit for bit.
    /// Returns the samples taken: `samples`, but at least 1 and at most
    /// [`max_samples`] of the image, the hard cap that keeps one dispatch far under the driver's
    /// timeout.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_reference_batch(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        camera: &Camera,
        sun: &Sun,
        target: &Target,
        samples: u32,
    ) -> u32 {
        let samples = batch_of(samples, target.reference_size);
        let view = View::new(camera, sun, &self.night, self.haze(), target);
        let first = self.accumulator.begin_batch(&view, samples);
        self.follow_emitters(device, camera.position);
        self.follow_hw(
            device,
            queue,
            Some(profiler.frames_begun()),
            camera.position,
        );
        let key = self.settle_key(camera, sun);
        self.light_camera(camera, sun, &key);
        self.reference_pre_exposure = self.post.light().pre_exposure;
        self.write_uniforms(queue, camera, &key, (first, CENTRE, samples), 0, target);
        self.encode_atmosphere(
            device,
            queue,
            profiler,
            encoder,
            camera,
            sun,
            target.reference_size,
        );
        // The Reference draws no clouds: the sun-free sky it reads is the one the air made.
        self.restore_clear_sky(device, queue, profiler, encoder);
        self.dispatch(
            device,
            profiler,
            encoder,
            "reference",
            &self.reference,
            target.reference_size,
            &target.reference_hdr.view,
            target,
        );
        self.encode_reference_post(device, queue, profiler, encoder, target, first);
        samples
    }

    /// The Reference view's mean through the display transform, with an exposure of its own. A still
    /// view has nothing to adapt to, so the exposure is set at once to what the mean's boxes
    /// meter, until the view has enough samples for that to be steady (`first` is the index of the
    /// batch's first sample); from then on it is held, and the image converges at one brightness
    /// (the issue: Reference frames use the settled exposure). The accumulation is read, never
    /// written, so this can be run again on the same mean, under other [`Stages`].
    pub fn encode_reference_post(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
        first: u32,
    ) {
        let metering = if first < post::REFERENCE_METERED_UP_TO {
            Metering::Adapt(1.0)
        } else {
            Metering::Hold
        };
        self.post.encode(
            device,
            queue,
            profiler,
            encoder,
            &target.reference_hdr,
            &target.reference_scratch,
            &target.reference,
            self.stages,
            // The Reference has no cache: it shows its lit image for that view.
            !matches!(self.debug_view, DebugView::Lit | DebugView::CacheCells),
            Exposed::Reference,
            metering,
            self.reference_pre_exposure,
        );
    }

    /// Records a frame of a window: the still-frame policy of ADR 0005 (see [`Still`]).
    ///
    /// With `reference` false (Primary mode) it is primary visibility, upscaled. With it true, the
    /// frame is primary visibility too until the view has been still for
    /// [`STILL_FRAMES`](crate::still::STILL_FRAMES) frames, and then a batch of the Reference view,
    /// as many samples in one dispatch as fit the budget ([`crate::batch`]), with the Reference
    /// view starting from sample 0. Any change of the camera, the sun, the size of the image or
    /// the Planet (an Edit, bricks arriving) cuts to primary visibility the same frame.
    ///
    /// `now` is the time on any clock that does not run backwards, for the fade. Returns what was
    /// drawn, for the pass that copies the images to the window to mix them by `fade`.
    ///
    /// The uniforms are written when this is called, so each frame must be submitted before the
    /// next is encoded. The Reference pass is timed by `profiler`, and what the timers say of
    /// earlier frames' batches is taken in here.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        camera: &Camera,
        sun: &Sun,
        target: &Target,
        reference: bool,
        now: std::time::Duration,
    ) -> Plan {
        for (tag, ms) in profiler.take_tagged("reference") {
            self.still.timed(tag, ms);
        }
        // How far the exposure adapts this frame: by the time since the last one.
        let dt = self.last_frame_at.map_or(post::NOMINAL_FRAME, |last| {
            now.saturating_sub(last).as_secs_f32().min(1.0)
        });
        self.last_frame_at = Some(now);
        let key = (
            View::new(camera, sun, &self.night, self.haze(), target),
            self.scene_epoch,
        );
        let was_showing = matches!(self.still.last_plan(), Plan::Reference { .. });
        let plan = self
            .still
            .plan(&key, reference, now, pixels(target.reference_size));
        if was_showing && reference && matches!(plan, Plan::Primary) {
            // A cut, by what changed since the frame before: the view first, so that a camera
            // that moved in the frame of a patch is not counted against the patch.
            match &self.last_key {
                Some((view, _)) if *view != key.0 => self.cuts.view += 1,
                _ => self.cuts.scene += 1,
            }
        }
        self.last_key = Some(key);
        match plan {
            Plan::Primary => {
                self.encode_upscaled_adapting(
                    device,
                    queue,
                    profiler,
                    encoder,
                    camera,
                    sun,
                    target,
                    post::adaptation_rate(dt),
                );
                // Whatever the Reference view had is of a view that has gone: it starts again
                // from sample 0 when the view is next still, not from where it was.
                self.accumulator.reset();
            }
            Plan::Reference { samples, .. } => {
                profiler.tag_frame(self.still.tag());
                self.encode_reference_batch(
                    device, queue, profiler, encoder, camera, sun, target, samples,
                );
            }
        }
        plan
    }

    /// Makes the pipelines again when the scene has grown into a page the shaders do not declare:
    /// a scene in the first page is read with no page branch (`brick_word` of one page is a plain
    /// index), and each page the scene reaches into adds a branch. It never goes back down, so a
    /// scene that shrinks and grows does not make them again and again. Called after every change
    /// of the scene's buffers and before any pass is recorded.
    fn follow_pages(&mut self, device: &wgpu::Device) {
        let made = self.scene.pages_made();
        if made <= self.shader_pages {
            return;
        }
        self.shader_pages = made;
        let pipelines = PassPipelines::build(
            device,
            &PassLayouts {
                camera: &self.camera_layout,
                scene: &self.scene_layout,
                normals: &self.normals_layout,
                shadows: &self.shadows_layout,
                mist_sun: &self.mist_sun_layout,
                gi: &self.gi_layout,
                gi_resolve: &self.gi_resolve_layout,
                samples: &self.samples_layout,
                shade: &self.shade_layout,
                water: &self.water_layout,
                specular: &self.specular_layout,
                sky_probe: &self.sky_probe_layout,
            },
            self.hw.as_ref().map(|h| &h.layout),
            self.reference_options,
            &self.paging.shader_pages(made),
        );
        self.primary = pipelines.primary;
        self.reference = pipelines.reference;
        self.normals = pipelines.normals;
        self.shadows = pipelines.shadows;
        self.mist_sun = pipelines.mist_sun;
        self.gi = pipelines.gi;
        self.gi_resolve = pipelines.gi_resolve;
        self.samples = pipelines.samples;
        self.shade = pipelines.shade;
        self.water = pipelines.water;
        self.specular = pipelines.specular;
        self.sky_probe = pipelines.sky_probe;
        self.probe_pipeline = None;
    }

    /// How many brick pages the tracing shaders declare (see [`Tracer::follow_pages`]).
    pub fn shader_pages(&self) -> u32 {
        self.shader_pages
    }

    /// Brings the GPU copy of the Planet up to date with `scene`, which `update` describes the
    /// change to, and starts the reference image over. Only what changed is written, unless it
    /// no longer fits in the buffers, when all of `scene` is uploaded again.
    pub fn update_scene(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        update: &SceneUpdate,
    ) -> Result<()> {
        self.update_scene_buffers(device, queue, scene, update)?;
        self.follow_pages(device);
        if let Some(hw) = &mut self.hw {
            hw.scene
                .update(device, queue, &self.scene.group, scene, update);
        }
        Ok(())
    }

    /// What the last [`Tracer::update_scene`] or frame did to the hardware backend's acceleration
    /// structures, if it has them.
    pub fn hardware_update(&self) -> Option<&crate::hw::HwUpdate> {
        self.hw.as_ref().map(|h| h.scene.last_update())
    }

    /// Every update of the hardware backend's acceleration structures since the last call, oldest
    /// first (empty on the compute backend).
    pub fn take_hardware_updates(&mut self) -> Vec<crate::hw::HwUpdate> {
        self.hw
            .as_mut()
            .map_or_else(Vec::new, |h| h.scene.take_log())
    }

    /// What the updates of the hardware backend's acceleration structures since the last call cost
    /// the frame thread, whichever call made them (zero on the compute backend).
    pub fn take_hardware_cost(&mut self) -> std::time::Duration {
        self.hw
            .as_mut()
            .map_or(std::time::Duration::ZERO, |h| h.scene.take_cost())
    }

    /// How many groups of the hardware backend's acceleration structures are stale and wait for
    /// the budget of a later update (0 on the compute backend).
    pub fn hardware_pending(&self) -> usize {
        self.hw.as_ref().map_or(0, |h| h.scene.pending())
    }

    /// Whether the hardware backend times its builds apart when it waits (see
    /// [`crate::hw::HwScene::times_builds`]); false on the compute backend.
    pub fn hardware_times_builds(&self) -> bool {
        self.hw.as_ref().is_some_and(|h| h.scene.times_builds())
    }

    /// Builds every group of the hardware backend's acceleration structures that is stale, at
    /// once, whatever the budget (a no-op on the compute backend): for tests and for the
    /// benchmark's settle.
    pub fn settle_hardware(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if let Some(hw) = &mut self.hw {
            hw.scene.flush(device, queue, &self.scene.group);
        }
    }

    /// Changes how the hardware backend's BLASes are made of the scene's cells and builds them all
    /// again at once ([`crate::hw::Grouping`]; a no-op on the compute backend).
    pub fn set_hardware_grouping(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &crate::Scene,
        grouping: crate::hw::Grouping,
    ) {
        if let Some(hw) = &mut self.hw {
            hw.scene.set_grouping(grouping, scene);
            hw.scene.flush(device, queue, &self.scene.group);
        }
    }

    /// How the hardware backend's cells go into BLASes (the default on the compute backend).
    pub fn hardware_grouping(&self) -> crate::hw::Grouping {
        self.hw
            .as_ref()
            .map_or_else(Default::default, |h| h.scene.grouping())
    }

    /// The instances of the hardware backend's TLAS (0 on the compute backend).
    pub fn hardware_instances(&self) -> u32 {
        self.hw.as_ref().map_or(0, |h| h.scene.instances())
    }

    /// Sets the most BLASes a frame of the hardware backend builds of the groups that may wait.
    pub fn set_hardware_blas_budget(&mut self, blas: u32) {
        if let Some(hw) = &mut self.hw {
            hw.scene.set_blas_budget(blas);
        }
    }

    /// Sets the most boxes an update of the hardware backend builds (see [`crate::hw::BUILD_BUDGET`]).
    pub fn set_hardware_budget(&mut self, boxes: u64) {
        if let Some(hw) = &mut self.hw {
            hw.scene.set_budget(boxes);
        }
    }

    /// Whether the hardware backend's updates wait for the GPU, so that their time is the
    /// builds' own (see [`crate::hw::HwScene::set_wait`]).
    pub fn set_hardware_wait(&mut self, wait: bool) {
        if let Some(hw) = &mut self.hw {
            hw.scene.set_wait(wait);
        }
    }

    /// The groups of the hardware backend that are built, and the boxes each was built from.
    pub fn hardware_groups(&self) -> std::collections::BTreeMap<crate::hw::GroupKey, u32> {
        self.hw
            .as_ref()
            .map_or_else(Default::default, |h| h.scene.built())
    }

    /// The boxes of every built group of the hardware backend as the GPU has them (waits).
    pub fn hardware_boxes(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> std::collections::BTreeMap<crate::hw::GroupKey, Vec<[u32; 8]>> {
        self.hw
            .as_ref()
            .map_or_else(Default::default, |h| h.scene.read_boxes(device, queue))
    }

    /// The boxes that the GPU's box pass makes for `jobs` (level, group, box count) from the
    /// scene as the GPU has it, read back: needs no ray queries (waits). For the test that holds
    /// the pass to `hw::group_prims`.
    pub fn box_pass_boxes(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        jobs: &[(u8, [i32; 3], u32)],
    ) -> Vec<Vec<[u32; 8]>> {
        self.box_pass_boxes_chunked(device, queue, jobs, usize::MAX)
    }

    /// [`Tracer::box_pass_boxes`] with `chunk` jobs to a dispatch.
    pub fn box_pass_boxes_chunked(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        jobs: &[(u8, [i32; 3], u32)],
        chunk: usize,
    ) -> Vec<Vec<[u32; 8]>> {
        let mut pass = crate::hw::BoxPass::new(device, &self.scene_layout, self.paging);
        if chunk != usize::MAX {
            pass.set_chunk(chunk);
        }
        pass.make(device, queue, &self.scene.group, jobs)
    }

    /// Follows the camera as a draw of frame `frame` would (see [`crate::hw::HwScene::follow`]),
    /// for tests that stand for the draws of a frame: a view after the first of a frame has no
    /// budget of its own.
    pub fn follow_hardware(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: Option<u64>,
        position: [f64; 3],
    ) {
        self.follow_hw(device, queue, frame, position);
    }

    /// The frames a group of the hardware backend that only lost may wait for its build.
    pub fn set_hardware_max_wait(&mut self, frames: u32) {
        if let Some(hw) = &mut self.hw {
            hw.scene.set_max_wait(frames);
        }
    }

    /// Binds the hardware backend's group (2) in `pass`, if there is one.
    fn bind_hw(&self, pass: &mut wgpu::ComputePass<'_>) {
        if let Some(hw) = &self.hw {
            pass.set_bind_group(2, hw.scene.bind_group(), &[]);
        }
    }

    /// Moves the hardware backend's frame to the camera, if it has one, and builds the next groups
    /// that wait. `frame`: which frame of the profiler this draw is of, or `None` for one that is not (see
    /// [`crate::hw::HwScene::follow`]).
    fn follow_hw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: Option<u64>,
        position: [f64; 3],
    ) {
        if let Some(hw) = &mut self.hw {
            hw.scene
                .follow(device, queue, &self.scene.group, frame, position);
        }
    }

    fn update_scene_buffers(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene: &Scene,
        update: &SceneUpdate,
    ) -> Result<()> {
        self.restart_reference();
        let emitting = std::time::Instant::now();
        self.update_emitters(device, scene, update);
        self.last_emitters = emitting.elapsed();
        // Counted where each write is made, not summed from the patch's cost: [`upload_cost`] is
        // the other count, and the two are compared. Both go over `RingPatch::copies()`, so the
        // comparison does not check that list (the stepped tests' `GpuCopy::assert_is` does).
        let mut written = 0;
        let mut writes = 0;
        self.last_writes = 0;
        self.last_grown = 0;
        self.last_grow_time = std::time::Duration::ZERO;
        self.last_upload_submit = std::time::Duration::ZERO;
        self.last_queue_submit = std::time::Duration::ZERO;
        match update {
            SceneUpdate::Rebuilt => {
                let before = self.scene.bytes;
                let extra = self
                    .scene
                    .rebuild(device, queue, &self.scene_layout, scene)?;
                self.peak_rebuild_bytes = self.peak_rebuild_bytes.max(before + extra);
                self.uploaded += self.scene.bytes;
                return Ok(());
            }
            SceneUpdate::Rings(patch) => {
                // What is written goes through the belt into one command buffer, which is sent at
                // once: after the buffers that grew are made, before the frame that draws.
                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("scene upload"),
                });
                let copies = patch.copies();
                // The highest brick word this patch writes, to make the pages it lands in first.
                let mut bricks_end = 0;
                for (part, range) in &copies {
                    if *part == Part::Bricks {
                        bricks_end = bricks_end.max(range.end);
                    }
                }
                let grown_at = std::time::Instant::now();
                let mut extra = 0;
                let before = self.scene.bytes;
                let (pages_grew, page_copied) =
                    self.scene
                        .ensure_pages(device, &mut encoder, scene, bricks_end, &mut extra)?;
                let copied = page_copied
                    + self.scene.grow(
                        device,
                        &self.scene_layout,
                        &mut encoder,
                        scene,
                        &mut extra,
                    )?;
                if pages_grew {
                    self.scene.rebuild_group(device, &self.scene_layout);
                    self.scene.bytes = self.scene.measure();
                }
                self.last_grown = copied;
                self.last_grow_time = grown_at.elapsed();
                // Only a growth has a peak: with none, `before` is just the scene's size.
                if extra > 0 {
                    self.peak_growth_bytes = self.peak_growth_bytes.max(before + extra);
                }
                let buffers = &self.scene;
                if patch.levels {
                    let header = SceneHeader::new(scene);
                    let bytes = bytemuck::bytes_of(&header);
                    let size = wgpu::BufferSize::new(bytes.len() as u64).expect("a header");
                    self.belt
                        .write_buffer(&mut encoder, &buffers.header, 0, size)
                        .slice(..)
                        .copy_from_slice(bytes);
                    written += bytes.len() as u64;
                    writes += 1;
                }
                // Each copy is a barrier on the GPU, and a patch is mostly small writes that are
                // near each other, so they are made as a few long ones (see
                // `RingPatch::copies`).
                for (part, range) in copies {
                    match part {
                        Part::Bricks => {
                            let mut start = range.start;
                            while start < range.end {
                                let page = start / buffers.paging.page_words;
                                let page_start = page * buffers.paging.page_words;
                                let end = range.end.min(page_start + buffers.paging.page_words);
                                let buffer = buffers.pages[page]
                                    .as_ref()
                                    .expect("the bricks pages were made for the write");
                                let bytes: &[u8] = bytemuck::cast_slice(&scene.bricks[start..end]);
                                let size =
                                    wgpu::BufferSize::new(bytes.len() as u64).expect("a range");
                                self.belt
                                    .write_buffer(
                                        &mut encoder,
                                        buffer,
                                        (start - page_start) as u64 * 4,
                                        size,
                                    )
                                    .slice(..)
                                    .copy_from_slice(bytes);
                                written += bytes.len() as u64;
                                writes += 1;
                                start = end;
                            }
                        }
                        _ => {
                            let (buffer, words) = match part {
                                Part::Table => (&buffers.table, &scene.table),
                                Part::Regions => (&buffers.regions, &scene.regions),
                                Part::BrickRefs => (&buffers.brick_refs, &scene.brick_refs),
                                Part::Bricks => unreachable!(),
                            };
                            let bytes: &[u8] = bytemuck::cast_slice(&words[range.clone()]);
                            let size = wgpu::BufferSize::new(bytes.len() as u64).expect("a range");
                            self.belt
                                .write_buffer(&mut encoder, buffer, range.start as u64 * 4, size)
                                .slice(..)
                                .copy_from_slice(bytes);
                            written += bytes.len() as u64;
                            writes += 1;
                        }
                    }
                }
                let submitting = std::time::Instant::now();
                self.belt.finish();
                let queued = std::time::Instant::now();
                queue.submit(std::iter::once(encoder.finish()));
                self.last_queue_submit = queued.elapsed();
                self.belt.recall();
                self.last_upload_submit = submitting.elapsed();
            }
            SceneUpdate::Patched {
                regions,
                brick_refs_from,
                bricks_from,
            } => {
                if scene.brick_refs.len() > self.scene.capacity[2]
                    || scene.bricks.len() > self.scene.capacity[3]
                {
                    let before = self.scene.bytes;
                    let extra = self
                        .scene
                        .rebuild(device, queue, &self.scene_layout, scene)?;
                    self.peak_rebuild_bytes = self.peak_rebuild_bytes.max(before + extra);
                    self.uploaded += self.scene.bytes;
                    return Ok(());
                }
                let bricks_end = if *bricks_from < scene.bricks.len() {
                    scene.bricks.len()
                } else {
                    0
                };
                let mut extra = 0;
                let before = self.scene.bytes;
                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("bricks page grow"),
                });
                let (pages_grew, page_copied) =
                    self.scene
                        .ensure_pages(device, &mut encoder, scene, bricks_end, &mut extra)?;
                if page_copied > 0 {
                    queue.submit(std::iter::once(encoder.finish()));
                    self.last_grown += page_copied;
                }
                if pages_grew {
                    self.scene.rebuild_group(device, &self.scene_layout);
                    self.scene.bytes = self.scene.measure();
                }
                if extra > 0 {
                    self.peak_growth_bytes = self.peak_growth_bytes.max(before + extra);
                }
                let buffers = &self.scene;
                for &region in regions {
                    let at = region * REGION_WORDS;
                    writes += 1;
                    written += write_words(
                        queue,
                        &buffers.regions,
                        &scene.regions[at..][..REGION_WORDS],
                        at,
                    );
                }
                if *brick_refs_from < scene.brick_refs.len() {
                    writes += 1;
                    written += write_words(
                        queue,
                        &buffers.brick_refs,
                        &scene.brick_refs[*brick_refs_from..],
                        *brick_refs_from,
                    );
                }
                if bricks_end > 0 {
                    let mut start = *bricks_from;
                    while start < scene.bricks.len() {
                        let page = start / buffers.paging.page_words;
                        let page_start = page * buffers.paging.page_words;
                        let end = scene
                            .bricks
                            .len()
                            .min(page_start + buffers.paging.page_words);
                        let buffer = buffers.pages[page]
                            .as_ref()
                            .expect("the bricks pages were made for the write");
                        let bytes: &[u8] = bytemuck::cast_slice(&scene.bricks[start..end]);
                        queue.write_buffer(buffer, (start - page_start) as u64 * 4, bytes);
                        written += bytes.len() as u64;
                        writes += 1;
                        start = end;
                    }
                }
            }
        }
        self.uploaded += written;
        self.last_writes = writes;
        Ok(())
    }

    /// Copies that the last [`Tracer::update_scene`] wrote to the staging belt (the header, and each
    /// range of words), counted as they were written: each is a copy on the GPU with a barrier of
    /// its own. The copies of a growth, old buffer to new, are not in it. 0 after a rebuild, which
    /// makes new buffers.
    pub fn last_writes(&self) -> u32 {
        self.last_writes
    }

    /// Bytes that the last [`Tracer::update_scene`] copied on the GPU from buffers into bigger
    /// ones that grew: not written by the host, and not in [`Tracer::uploaded_bytes`].
    pub fn last_grown_bytes(&self) -> u64 {
        self.last_grown
    }

    /// How long the last [`Tracer::update_scene`] took to make the buffers that grew and to record
    /// the copies into them, on the host (the GPU's copy is not in it). Zero if nothing grew.
    pub fn last_grow_time(&self) -> std::time::Duration {
        self.last_grow_time
    }

    /// The host's time in the emitter index and light tree of [`Tracer::build`] or the last
    /// [`Tracer::update_scene`].
    pub fn last_emitters(&self) -> std::time::Duration {
        self.last_emitters
    }

    /// The host's time in the `Queue::submit` of the last [`Tracer::update_scene`]'s copies.
    pub fn last_upload_submit(&self) -> std::time::Duration {
        self.last_upload_submit
    }

    /// Of [`Tracer::last_upload_submit`], the `Queue::submit` alone.
    pub fn last_queue_submit(&self) -> std::time::Duration {
        self.last_queue_submit
    }

    /// How many times each of the scene's table, regions, brick refs and bricks buffers has been
    /// replaced by a bigger one. A buffer that did not grow is the same buffer, and its number
    /// does not change.
    pub fn buffer_generations(&self) -> [u32; 4] {
        self.scene.generation
    }

    /// The most bytes of GPU memory the scene's buffers have taken at once **while a buffer grew**
    /// since the tracer was made: what they held before, and the new buffers, the old buffer and
    /// the new one both there while the copy is made. 0 if none has grown. A rebuild is not in it
    /// ([`Tracer::peak_rebuild_bytes`]).
    pub fn peak_growth_bytes(&self) -> u64 {
        self.peak_growth_bytes
    }

    /// The most bytes of GPU memory the scene's buffers have taken at once **while a rebuilt scene
    /// was made** (the old scene and the new): 0 if there has been no rebuild.
    pub fn peak_rebuild_bytes(&self) -> u64 {
        self.peak_rebuild_bytes
    }

    /// Bytes of GPU memory that the Planet's bricks take: the header, the table, the regions, the
    /// brick refs, and the pages made so far.
    pub fn scene_bytes(&self) -> u64 {
        self.scene.bytes
    }

    /// Bytes of staging memory the belt's chunks take now.
    pub fn staging_bytes(&self) -> u64 {
        self.belt.bytes()
    }

    /// The device's brick page layout and the scene budget that fits it (#438).
    pub fn paging(&self) -> ScenePaging {
        self.paging
    }

    /// Bytes of the Planet written to the GPU so far: what [`Tracer::new`] made its buffers
    /// from, and what each update wrote.
    pub fn uploaded_bytes(&self) -> u64 {
        self.uploaded
    }

    /// Starts the reference image, the upscaler's history and the cloud pass's state over, for what the `View` cannot see:
    /// a new `Target`, whose buffer and history are empty whatever the count says.
    pub fn reset_accumulation(&mut self) {
        self.restart_reference();
        self.history.reset();
        match self.clouds.get_mut().unwrap().as_mut() {
            Some(clouds) => clouds.reset(),
            None => *self.clouds_reset.get_mut() = true,
        }
    }

    pub fn debug_view(&self) -> DebugView {
        self.debug_view
    }

    /// Chooses what the kernels draw (see [`DebugView`]). The reference image keeps
    /// accumulating whichever is chosen.
    pub fn set_debug_view(&mut self, view: DebugView) {
        self.debug_view = view;
    }

    /// The buffer that holds the exposure of `view`: see [`Post::state`].
    pub(crate) fn exposure_state(&self, view: Exposed) -> &wgpu::Buffer {
        self.post.state(view)
    }

    pub fn look(&self) -> Look {
        self.look
    }

    /// The atmosphere's tables, for tests that read them back.
    pub(crate) fn atmosphere_tables(&self) -> &AtmosphereTables {
        &self.atmosphere
    }

    /// Sets the height of the Planet's ground along the up, in Voxels, which the atmosphere
    /// measures the camera's height from: the Planet's radius over the Planet. 0 (the default) for
    /// a world that is not a Planet, where the camera's height is its height above y = 0. The
    /// views start over, as the sky they see changes.
    pub fn set_ground_level(&mut self, voxels: f64) {
        if voxels != self.ground_level {
            self.ground_level = voxels;
            self.restart_reference();
            self.history.reset();
        }
    }

    /// Sets the Planet's sea radius to `voxels` Voxels and scales the atmosphere's air with it
    /// (#397): [`Tracer::set_ground_level`] as well, so the camera's height and the air agree.
    /// The air's top and scale heights and its scattering follow the radius, so 50, 100 and
    /// 200 km look like the approved sky (see [`crate::atmosphere::Atmosphere::at_radius`]).
    pub fn set_planet_radius(&mut self, voxels: f64) {
        let metres = voxels / brick_store::VOXELS_PER_METRE;
        let air_changed = self.air_radius_m != Some(metres);
        self.air_radius_m = Some(metres);
        let ground_changed = voxels != self.ground_level;
        self.ground_level = voxels;
        if air_changed || ground_changed {
            self.restart_reference();
            self.history.reset();
        }
    }

    /// Sets how much the dawn haze thickens the air's Mie layer, 1 (clear) and up: what the
    /// day's sky says ([`crate::DaySky::dawn_haze`]). A sun that was set without a time of day
    /// has no morning, and its air is clear.
    pub(crate) fn set_dawn_haze(&mut self, thickening: f32) {
        self.dawn_haze = thickening;
    }

    /// Sets how much the Weather's humidity (rain, fog) thickens the air's Mie layer, on top of
    /// the dawn haze: 1 is dry, the default, and anything under it or not finite is 1. There is
    /// one haze model, and this is the Weather's input to it (#344).
    pub fn set_humid_haze(&mut self, thickening: f32) {
        self.humid_haze = if thickening.is_finite() {
            thickening.max(1.0)
        } else {
            1.0
        };
    }

    /// The Weather's share of the haze ([`Tracer::set_humid_haze`]).
    pub(crate) fn humid_haze(&self) -> f32 {
        self.humid_haze
    }

    /// How many times thicker the air's Mie layer is than a clear day's: the dawn haze times the
    /// humidity's.
    pub fn haze(&self) -> f32 {
        self.dawn_haze * self.humid_haze
    }

    /// The air the look has, scaled to the Planet's radius if one was set, with the haze of the
    /// hour and the Weather.
    fn air(&self) -> Option<crate::atmosphere::Atmosphere> {
        let mut air = self.look.atmosphere?;
        let glow = self.night_look.glow;
        for c in 0..3 {
            air.night_floor.horizon[c] *= glow;
            air.night_floor.zenith[c] *= glow;
        }
        let air = match self.air_radius_m {
            Some(radius) => air.at_radius(radius as f32),
            None => air,
        };
        Some(air.with_haze(self.haze()))
    }

    /// The atmosphere's view of `camera` and `sun` on an image of `size` pixels.
    fn atmosphere_view(
        &self,
        camera: &Camera,
        sun: &Sun,
        (width, height): (u32, u32),
    ) -> AtmosphereView {
        let up = camera.horizon_up;
        let above: f64 = (0..3).map(|a| camera.position[a] * up[a]).sum();
        let mut view = AtmosphereView {
            camera_height: (above - self.ground_level) / brick_store::VOXELS_PER_METRE,
            up: up.map(|c| c as f32),
            sun_direction: sun.direction(),
            aspect: width as f32 / height.max(1) as f32,
            night_level: self.night.level,
            twilight: 1.0,
            // The frame's, once [`Tracer::light_camera`] has set it.
            pre_exposure: self.post.light().pre_exposure,
        };
        if let Some(air) = self.look.atmosphere {
            let air = self.air_radius_m.map_or(air, |r| air.at_radius(r as f32));
            view.twilight = crate::night::twilight(
                view.mu_s().asin().to_degrees(),
                post::lift_in_the_air(view.camera_height as f32, air.top_height),
            );
        }
        view
    }

    /// Sets the light that the next frame of `camera` and `sun` is exposed for, and with it the
    /// frame's pre-exposure: before the frame's uniforms are written.
    fn light_camera(&mut self, camera: &Camera, sun: &Sun, key: &KeyLight) {
        let mut light = self.camera_light(camera, sun);
        // A debug view's colours are not light and are drawn as they are, so its frames are not
        // pre-exposed: what reads them back reads the colours. (The history length is drawn over
        // the lit image.)
        let lit = matches!(self.debug_view, DebugView::Lit | DebugView::HistoryLength);
        light.pre_exposure = if lit {
            self.pre_exposure_pin.unwrap_or_else(|| {
                camera_exposure::pre_exposure_stops(
                    light.ev100,
                    key.radiance,
                    key.light.angular_radius(),
                )
            })
        } else {
            0
        };
        self.post.set_light(light);
    }

    /// Drops the light gathered under the last frame's sun if the light of this one, set by
    /// [`Tracer::light_camera`], jumped from it (#509, [`crate::light_watch`]): records the clearing
    /// of the radiance cache, ahead of every pass that reads it, and has the clouds start over what
    /// they keep of the light. Says whether it did; the caller drops its own histories.
    fn drop_stale_light(&mut self, encoder: &mut wgpu::CommandEncoder, sun: &Sun) -> bool {
        let now = self.post.light();
        let light = Light {
            sun: sun.direction(),
            ev100: now.ev100,
            unfaded_ev100: now.unfaded_ev100,
        };
        let clock_set = std::mem::take(&mut self.clock_jumped);
        let jumped = self.light_watch.step(light, clock_set) && self.jump_drop;
        if jumped {
            self.light_drops += 1;
            self.own_light_stale = STALE_OWN_LIGHT_FRAMES;
            encoder.clear_buffer(&self.gi_cache, 0, None);
            if let Some(clouds) = self.clouds.get_mut().unwrap().as_mut() {
                clouds.light_jumped();
            }
        }
        jumped
    }

    /// The world clock was set, or stepped far ([`crate::daylight::Daylight::step`]'s `jumped`).
    pub(crate) fn clock_jumped(&mut self) {
        self.clock_jumped = true;
    }

    /// Whether a jump of the light drops what was gathered under the old one (on, but for a test
    /// that needs the old light kept to compare with).
    pub fn set_jump_drop(&mut self, on: bool) {
        self.jump_drop = on;
    }

    /// How many times a jump of the light has dropped what was gathered under the old one (#509).
    /// A running clock never moves it.
    pub fn light_drops(&self) -> u64 {
        self.light_drops
    }

    /// Holds the pre-exposure at `stops` whatever the light is (`None` puts it back), for tests:
    /// no other value of it may change what is seen.
    pub fn pin_pre_exposure(&mut self, stops: Option<u32>) {
        self.pre_exposure_pin = stops.map(|s| s.min(camera_exposure::PRE_EXPOSURE_MAX_STOPS));
    }

    /// The stops of pre-exposure of the last frame.
    pub fn pre_exposure_stops(&self) -> u32 {
        self.post.light().pre_exposure
    }

    /// Records the atmosphere's pass for the view of `camera` and `sun` on an image of `size`
    /// pixels, if the look has an atmosphere; the camera's uniform must have been written.
    #[allow(clippy::too_many_arguments)]
    fn encode_atmosphere(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        camera: &Camera,
        sun: &Sun,
        size: (u32, u32),
    ) {
        // The water's mirror table is the water tier's size (#487).
        let mirror = self.water_tier().mirror_sky;
        self.atmosphere.set_mirror_size(device, mirror);
        // Before the air: the aerial perspective reads how much sky the camera sees.
        self.encode_sky_probe(device, queue, profiler, encoder, camera);
        if let Some(air) = self.air() {
            let view = self.atmosphere_view(camera, sun, size);
            self.atmosphere.encode(
                device,
                queue,
                profiler,
                encoder,
                &self.camera_buffer,
                self.post.sky_share(),
                &air,
                &view,
            );
        }
    }

    /// The light the camera of `camera` and `sun` is exposed for (#486): of the open air at its
    /// place, which the display pass then narrows by how much sky reaches it.
    fn camera_light(&self, camera: &Camera, sun: &Sun) -> CameraLight {
        let view = self.atmosphere_view(camera, sun, (1, 1));
        let mu_s = view.mu_s();
        let air = self
            .air()
            .unwrap_or(crate::atmosphere::Atmosphere::PHYSICAL);
        let (moon_light, moon_mu) = match self.night.moon {
            Some(moon) => {
                let mu: f32 = (0..3)
                    .map(|a| view.up[a] * moon.direction[a])
                    .sum::<f32>()
                    .clamp(-1.0, 1.0);
                let through = air.sun_transmittance(air.observer_height, mu);
                let up = air.disc_up(mu, moon.angular_radius);
                (std::array::from_fn(|c| moon.light[c] * through[c] * up), mu)
            }
            None => ([0.0; 3], 0.0),
        };
        // A look with no atmosphere is lit in no physical unit: the pixels alone meter it.
        let physical = self.air().is_some();
        let elevation = mu_s.clamp(-1.0, 1.0).asin().to_degrees();
        let outdoors = |twilight: f32| Outdoors {
            air: &air,
            mu_s,
            haze: self.haze(),
            night_level: self.night.level,
            moon_light,
            moon_mu,
            night_limit: self.night_look.limit_ev100,
            twilight,
        };
        let metered =
            |twilight: f32| physical.then(|| camera_exposure::outdoor_ev100(&outdoors(twilight)));
        let ev100 = metered(view.twilight);
        let lift = if physical {
            post::lift_in_the_air(view.camera_height as f32, air.top_height)
        } else {
            1.0
        };
        let night = if physical {
            crate::night::grade_weight(elevation)
        } else {
            0.0
        };
        CameraLight {
            ev100,
            unfaded_ev100: metered(1.0),
            precision: camera_exposure::light_precision(ev100),
            night,
            look: self.night_look,
            // Only as night comes, and only near the ground: from space the Planet's day side is in
            // the picture.
            moonlit: camera_exposure::moon_share(&air, moon_light, moon_mu)
                * self.night_look.moon_tint
                * night
                * lift,
            // From space there is no evening.
            dusk: if physical {
                crate::night::dusk(elevation) * lift
            } else {
                0.0
            },
            above_night: if physical {
                camera_exposure::stops_above_night(&outdoors(view.twilight))
            } else {
                0.0
            },
            golden: if physical {
                crate::post::golden_hour(elevation)
            } else {
                0.0
            },
            calm_sky: if physical {
                crate::post::calm_sky(elevation)
            } else {
                0.0
            },
            trim_up: camera_exposure::trim_up_stops(elevation),
            trim_down: ev100.map_or(camera_exposure::TRIM_DOWN_STOPS, |ev100| {
                camera_exposure::trim_down_stops(ev100, lift)
            }),
            lift,
            // [`Tracer::light_camera`] sets it: it depends on the key light too.
            pre_exposure: 0,
        }
    }

    /// The buffer the sky share's pass writes, the share in its first word.
    pub(crate) fn sky_share(&self) -> &wgpu::Buffer {
        self.post.sky_share()
    }

    /// Records the sky share's pass (`sky_probe.wgsl`): the camera's uniform must have been written.
    fn encode_sky_probe(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        camera: &Camera,
    ) {
        let [x, y, z] = camera.horizon_up.map(|c| c as f32);
        queue.write_buffer(&self.sky_probe_view, 0, bytemuck::bytes_of(&[x, y, z, 0.0]));
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky probe"),
            layout: &self.sky_probe_layout,
            entries: &[
                buffer_entry(0, &self.camera_buffer),
                buffer_entry(1, &self.sky_probe_view),
                buffer_entry(2, self.post.sky_share()),
                buffer_entry(4, &self.materials),
            ],
        });
        let mut pass = profiler.compute_pass(encoder, "sky_probe");
        pass.set_pipeline(&self.sky_probe);
        pass.set_bind_group(0, &self.scene.group, &[]);
        self.bind_hw(&mut pass);
        pass.set_bind_group(1, &group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }

    /// Says that the sun was changed (turned, or another one set), not that it moves with the
    /// camera: the next frame of Primary starts the upscaler's history over (#52), and the radiance
    /// cache forgets fast everywhere ([`GI_BOOST_FRAMES`]).
    ///
    /// **This is the signal of a jump, and a drift is not one** (#203): the slow movement of a
    /// running clock's sun (`daylight::Daylight::step` says which a step was) is not told here, and
    /// the cache and the upscaler follow it by their normal updates. A caller that moves the sun
    /// every frame must not call this every frame, or the cache never settles.
    pub fn sun_changed(&mut self) {
        self.sun_epoch += 1;
        self.gi_boost = GI_BOOST_FRAMES;
        self.gi_boost_box = EVERYWHERE;
    }

    /// How many times the sun has jumped ([`Tracer::sun_changed`]; the key light changing hands
    /// from the sun to the moon or back counts too). It moves on a jump and never on a drift, so a
    /// reader that keeps the value it last saw (the temporal denoiser, #55) knows to reset or to
    /// shorten its history when it differs.
    pub fn sun_epoch(&self) -> u64 {
        self.sun_epoch
    }

    /// Sets the sky besides the sun: the moon, the night's floor and the stars ([`Night`]). The
    /// moon is the key light while the sun is not (see [`KeyLight`]). Not a jump by itself: the views'
    /// Reference starts over (the night is part of the [`View`]), and the upscaler's history keeps
    /// going; a caller that puts the sky somewhere else says so with [`Tracer::sun_changed`].
    pub fn set_night(&mut self, night: Night) {
        self.night = night;
    }

    pub fn night(&self) -> Night {
        self.night
    }

    /// Sets the water time (#366): seconds of the shown World clock, which both views read from the
    /// frame uniform (`Frame.water.x`). Nothing reads it yet (the water's look is a later ticket),
    /// and it restarts nothing: whoever holds it still while the Reference accumulates (the client's
    /// `DayClock`) is the one that keeps the Reference's samples of one time. It is kept in f64 by
    /// the caller and wrapped here to [`WATER_PERIOD`] before it becomes an f32, so that it keeps
    /// its precision through a long session.
    pub fn set_water_time(&mut self, seconds: f64) {
        self.water_time = wrapped_water_time(seconds);
    }

    pub fn water_time(&self) -> f32 {
        self.water_time
    }

    /// Sets what the water does (`docs/water.md`, "Scaling"). The default is the machine's
    /// ([`WaterTier::for_machine`]); goldens and tests pin [`WaterTier::FLOOR`] or the ceiling.
    pub fn set_water_tier(&mut self, tier: WaterTier) {
        self.water_pin = Some(tier);
    }

    /// Pins the water's tier, or lets the machine choose it again with `None` (the debug key and
    /// `BHAYANAK_WATER_TIER`).
    pub fn pin_water_tier(&mut self, tier: Option<WaterTier>) {
        self.water_pin = tier;
    }

    pub fn water_tier(&self) -> WaterTier {
        self.water_pin.unwrap_or_else(|| {
            WaterTier::for_machine(&machine::profile(), self.adapter_ray_queries)
        })
    }

    /// Sets what the specular lobe traces ([`SpecularTier`]): goldens and tests pin it; the game
    /// draws at the machine's ([`Tracer::specular_tier`]).
    pub fn set_specular_tier(&mut self, tier: SpecularTier) {
        self.specular_pin = Some(tier);
    }

    /// Lifts the pin of [`Tracer::set_specular_tier`] with `None`, or sets one.
    pub fn pin_specular_tier(&mut self, tier: Option<SpecularTier>) {
        self.specular_pin = tier;
    }

    /// The tier the specular lobe draws at: the pinned one, or else the machine's.
    pub fn specular_tier(&self) -> SpecularTier {
        self.specular_pin.unwrap_or_else(|| {
            SpecularTier::for_machine(&machine::profile(), self.backend().is_hardware())
        })
    }

    /// Sets how far Primary's bounce rays look (#406). The default is the machine's
    /// ([`GiReach::for_machine`]); goldens and tests pin [`GiReach::FLOOR`].
    pub fn set_gi_reach(&mut self, reach: GiReach) {
        self.gi_reach_pin = Some(reach);
    }

    /// Pins the bounce reach, or lets the machine choose it again with `None`.
    pub fn pin_gi_reach(&mut self, reach: Option<GiReach>) {
        self.gi_reach_pin = reach;
    }

    /// How far Primary's bounce rays look: the pinned reach, the process-wide `--gi-reach` pin,
    /// or else the machine's, keyed on the active backend (the compute setting is the floor).
    pub fn gi_reach(&self) -> GiReach {
        self.gi_reach_pin
            .or_else(crate::gi::process_gi_reach)
            .unwrap_or_else(|| {
                GiReach::for_machine(&machine::profile(), self.backend().is_hardware())
            })
    }

    /// Pins how many bounce rays a 2 x 2 block traces near the camera (#489), or lets the measured
    /// time choose again with `None`.
    pub fn pin_gi_rays(&mut self, rays: Option<GiRays>) {
        self.gi_rays_pin = rays;
    }

    /// Pins the rays at the machine's most, or at `--gi-rays`: for the tools, whose pictures and
    /// timings must not follow this run's clock.
    pub fn pin_gi_rays_to_machine(&mut self) {
        let ceiling = GiRays::for_machine(&machine::profile(), self.backend().is_hardware());
        self.gi_rays_pin = Some(crate::gi::process_gi_rays().unwrap_or(ceiling));
    }

    /// The rays the last Primary frame was drawn with.
    pub fn gi_rays(&self) -> GiRays {
        self.gi_rays
    }

    /// The rays of a Primary frame: the pinned ones, else the controller's, told the `gi` pass's
    /// time of the frames before. A device that does not time its passes holds the floor.
    fn step_gi_rays(&mut self, profiler: &Profiler) -> GiRays {
        if let Some(rays) = self.gi_rays_pin.or_else(crate::gi::process_gi_rays) {
            return rays;
        }
        let ceiling = GiRays::for_machine(&machine::profile(), self.backend().is_hardware());
        if ceiling == GiRays::FLOOR || !profiler.supported() {
            return GiRays::FLOOR;
        }
        let now = std::time::Instant::now();
        let dt = self
            .gi_rays_clock
            .replace(now)
            .map_or(0.0, |at| now.duration_since(at).as_secs_f64());
        let hz = self.cloud_state.get_mut().unwrap().settings.target_hz;
        let control = self
            .gi_rays_control
            .get_or_insert_with(|| crate::gi::rays_controller(ceiling, hz));
        control.set_target_hz(hz);
        let pass = profiler.timings().pass("gi").filter(|pass| pass.active);
        if let Some(ms) = pass.and_then(|pass| pass.times.last()) {
            control.observe(ms, dt);
        }
        control.tier()
    }

    /// Sets the wind the water's waves are weighted by, in metres a second in the Planet's frame
    /// (the look-dev's wind control); `None` reads the Weather's wind. The wind only weights the
    /// bank's layers, so changing it moves no layer's phase.
    pub fn set_water_wind(&mut self, wind: Option<[f32; 3]>) {
        self.water_wind = wind;
    }

    /// The wind the water reads: the look-dev's, else the Weather override's, else the breeze that
    /// a clear sky has (`docs/water.md`, "The wind").
    pub fn wind(&self) -> [f32; 3] {
        self.water_wind.unwrap_or(match self.weather {
            Weather::Override(w) => w.wind,
            Weather::Clear => WeatherOverride::BREEZE,
        })
    }

    /// The key light of a frame of `camera` under `sun` and the night's moon: the stronger of the
    /// two lights as a surface on the ground of `camera`'s up gets them (the air takes the light of
    /// a body that is low, and all of it below the horizon), faded where they are alike (see
    /// [`KeyLight`]).
    pub fn key_light(&self, camera: &Camera, sun: &Sun) -> KeyLight {
        let view = self.atmosphere_view(camera, sun, (1, 1));
        let sun_radiance = match self.air() {
            Some(air) => {
                let up = air.disc_up(view.mu_s(), sun.angular_radius());
                air.sun_light_on_ground(view.mu_s()).map(|c| c * up)
            }
            None => self.look.sun,
        };
        let by_the_sun = KeyLight {
            light: *sun,
            radiance: sun_radiance,
            is_moon: false,
        };
        let Some(moon) = self.night.moon else {
            return by_the_sun;
        };
        let mu_moon: f32 = (0..3)
            .map(|a| view.up[a] * moon.direction[a])
            .sum::<f32>()
            .clamp(-1.0, 1.0);
        let moon_radiance = match self.air() {
            Some(air) => {
                let through = air.sun_transmittance(air.observer_height, mu_moon);
                let up = air.disc_up(mu_moon, moon.angular_radius);
                std::array::from_fn(|c| moon.light[c] * through[c] * up)
            }
            None if mu_moon > 0.0 => moon.light,
            None => [0.0; 3],
        };
        let (sun_light, moon_light) = (luminance(sun_radiance), luminance(moon_radiance));
        let mut key = match Sun::new(moon.direction, moon.angular_radius) {
            Some(light) if moon_light > sun_light => KeyLight {
                light,
                radiance: moon_radiance,
                is_moon: true,
            },
            _ => by_the_sun,
        };
        let fade = key_fade(
            (sun_light - moon_light).abs(),
            self.camera_light(camera, sun).ev100,
        );
        key.radiance = key.radiance.map(|c| c * fade);
        key
    }

    /// [`Tracer::key_light`], with a change of the key light's hands counted as the sun jumping:
    /// the shadows of the one must not be carried into the other, and the cache's light of the one
    /// is not the other's. It is rare (twice a day) and happens while both lights are dim.
    fn settle_key(&mut self, camera: &Camera, sun: &Sun) -> KeyLight {
        let key = self.key_light(camera, sun);
        if key.is_moon != self.key_is_moon {
            self.key_is_moon = key.is_moon;
            self.sun_changed();
        }
        key
    }

    /// Says that an Edit changed `bricks` (and not the scene thread's streaming, which changes the
    /// world far from where anyone looks and must not make the cache forget): for
    /// [`GI_BOOST_FRAMES`] frames the cells within [`GI_BOOST_MARGIN`] Voxels of the bricks follow
    /// the new light faster, and the upscaler keeps a short history for as long (it takes the new
    /// light at a fourth of a pixel a frame and not a sixteenth). Called when the Edit is made, which is not when its patch reaches
    /// the GPU (the scene thread packs it a frame or more later): the cache forgets from the Edit.
    pub fn edit_made(&mut self, bricks: &[BrickCoord]) {
        let Some(first) = bricks.first() else {
            return;
        };
        let (mut lo, mut hi) = (first.0, first.0);
        for b in bricks {
            lo = std::array::from_fn(|a| lo[a].min(b.0[a]));
            hi = std::array::from_fn(|a| hi[a].max(b.0[a]));
        }
        let reach = (
            lo.map(|k| k * 8 - GI_BOOST_MARGIN),
            hi.map(|k| (k + 1) * 8 + GI_BOOST_MARGIN),
        );
        (self.gi_boost, self.gi_boost_box) = boost_after_edit(
            self.gi_boost,
            self.gi_boost_box,
            reach,
            self.camera_position,
        );
        // The upscaler's short history is for the whole image: only for an Edit near the camera.
        if box_near(reach, self.camera_position) {
            self.edit_settling = GI_BOOST_FRAMES;
        }
    }

    /// Sets the light's palette (see [`Look`]). The sun's and the sky's light are part of what the
    /// views estimate, so the reference image starts over, and the upscaler's history with it.
    pub fn set_look(&mut self, look: Look) {
        if look != self.look {
            self.look = look;
            self.restart_reference();
            self.history.reset();
        }
    }

    /// Sets the night look's variants ([`crate::night::NightLook`]), as [`Tracer::set_look`] does
    /// the palette.
    pub fn set_night_look(&mut self, night_look: crate::night::NightLook) {
        if night_look != self.night_look {
            self.night_look = night_look;
            self.restart_reference();
            self.history.reset();
        }
    }

    pub fn stages(&self) -> Stages {
        self.stages
    }

    /// Switches the stages of the art direction (see [`Stages`]). The smooth normals are part of
    /// what is lit, so the reference image starts over when they change; the exposure, bloom and
    /// the tone curve only change how it is shown, which the accumulation never holds.
    pub fn set_stages(&mut self, stages: Stages) {
        if stages != self.stages {
            if stages.smooth_normals != self.stages.smooth_normals
                || stages.normal_bias != self.stages.normal_bias
            {
                self.restart_reference();
            }
            self.stages = stages;
            self.history.reset();
        }
    }

    /// Whether both views are of the sun and the sky alone, with no GI and no emitters: Primary has
    /// no ambient term (the stand-in for GI, ADR 0005's table) and no emitted light, and the
    /// Reference follows no path past its first surface and adds no emitted light. This is the
    /// bench's shadows view (#52), where what is left to compare is the sun's light and the sky. The
    /// Reference's image starts over, and the upscaler's history with it.
    pub fn set_sun_and_sky_only(&mut self, only: bool) {
        if only != self.sun_and_sky_only {
            self.sun_and_sky_only = only;
            self.restart_reference();
            self.history.reset();
        }
    }

    /// Puts the flat ambient of before #54 (0.25 of the surface's colour, on every lit surface) in
    /// place of Primary's GI. It is the bench's "before": a view's Primary-against-truth score with
    /// it is what the radiance cache must not be further from the Reference than. The Reference has
    /// its bounce light either way. The upscaler's history starts over.
    pub fn set_flat_ambient(&mut self, flat: bool) {
        if flat != self.flat_ambient {
            self.flat_ambient = flat;
            self.history.reset();
        }
    }

    /// Sets how many shadow rays a pixel casts towards the sun's disc (the default is
    /// [`DEFAULT_SHADOW_RAYS`]), from 1 to [`MAX_SHADOW_RAYS`]; more are cut to that. The rays of a
    /// pixel are consecutive samples of one sequence, so more rays are a finer penumbra and a
    /// longer `shadows` pass, and the upscaler's history starts over, as its samples change.
    pub fn set_shadow_rays(&mut self, rays: u32) {
        let rays = rays.clamp(1, MAX_SHADOW_RAYS);
        if rays != self.shadow_rays {
            self.shadow_rays = rays;
            self.history.reset();
        }
    }

    /// Sets how strongly the upscaled image is sharpened (#489), from 0 (none) to 1; what is
    /// outside is cut to it. A `Tracer` has [`SHARPENING`]. It changes the presented image only,
    /// never the history, so nothing starts over.
    pub fn set_sharpening(&mut self, strength: f32) {
        self.sharpening = strength.clamp(0.0, 1.0);
    }

    /// Chooses how `shadows` weighs the light of each of its rays ([`ShadowWeight`]). The
    /// upscaler's history and the denoiser's start over: they hold the other weight's light.
    pub fn set_shadow_weight(&mut self, weight: ShadowWeight) {
        if weight != self.shadow_weight {
            self.shadow_weight = weight;
            self.history.reset();
        }
    }

    pub fn shadow_weight(&self) -> ShadowWeight {
        self.shadow_weight
    }

    /// Chooses how much of the denoiser (#55) runs ([`Denoise`]): all of it for the game's A-SVGF
    /// (what a `Tracer` has), the temporal accumulation alone, or none, which lights the image with
    /// the frame's samples as they are, as before the denoiser. The upscaler's history and the
    /// denoiser's start over.
    pub fn set_denoise(&mut self, mode: Denoise) {
        if mode != self.denoise {
            self.denoise = mode;
            self.history.reset();
        }
    }

    pub fn denoise(&self) -> Denoise {
        self.denoise
    }

    /// The texture that the last frame of Primary was lit with (the denoiser's result, or the frame's
    /// samples as they are where it is off): the incident light in xyz and the sun's weight in w,
    /// and whether it is `f32` (else half floats). For tests and the bench.
    pub(crate) fn light_signals<'a>(&self, target: &'a Target) -> (&'a Plane, bool) {
        let plane = target.denoise.result(self.denoise, self.denoise_written);
        let wide = plane.texture.format() == wgpu::TextureFormat::Rgba32Float;
        (plane, wide)
    }

    /// The frame's samples of the last frame of Primary, before the denoiser (half floats).
    pub(crate) fn frame_samples<'a>(&self, target: &'a Target) -> &'a Plane {
        target.denoise.samples()
    }

    /// Sets the seed of the reference's random numbers (the default is [`RNG_SEED`]) and starts
    /// its image over: the same view, sample count and seed give the same image, and another seed
    /// gives an independent one of the same expected value.
    pub fn set_seed(&mut self, seed: u32) {
        self.seed = seed;
        self.restart_reference();
    }

    /// Builds the reference pipeline with `options` (see [`ReferenceOptions`]) and starts its
    /// image over. For tests.
    pub fn set_reference_options(&mut self, device: &wgpu::Device, options: ReferenceOptions) {
        self.reference_options = options;
        self.reference = compute_pipeline(
            device,
            "reference",
            shaders::PATHTRACE,
            "reference",
            &self.camera_layout,
            &self.scene_layout,
            self.hw.as_ref().map(|h| &h.layout),
            &options.constants(),
            &self.paging.shader_pages(self.shader_pages),
        );
        self.restart_reference();
    }

    /// Starts the reference image over for something that changed what it is of that the `View`
    /// cannot see (the Planet, the seed, the pipeline), and counts it for the still-frame policy:
    /// the view is not Still until it has been unchanged again.
    fn restart_reference(&mut self) {
        self.accumulator.reset();
        self.scene_epoch += 1;
    }

    /// The cuts of Still views since the tracer was made, by cause (see [`Cuts`]). A frame that
    /// leaves Reference mode is not counted: the player did that.
    pub fn cuts(&self) -> Cuts {
        self.cuts
    }

    /// Samples in the reference image so far.
    pub fn samples(&self) -> u32 {
        self.accumulator.samples()
    }

    /// Writes the camera and the frame's uniforms. `(sample_index, jitter, batch)` are the
    /// Reference's sample (a batch's first), where Primary traces in its pixel, and the samples in
    /// the batch; `sun_sample` is the frame that Primary's sun samples are of.
    fn write_uniforms(
        &self,
        queue: &wgpu::Queue,
        camera: &Camera,
        key: &KeyLight,
        (sample_index, jitter, batch): (u32, [f32; 2], u32),
        sun_sample: u32,
        target: &Target,
    ) {
        queue.write_buffer(
            &self.camera_buffer,
            0,
            bytemuck::bytes_of(&camera.uniform()),
        );
        let frame = self.frame_uniform(
            camera,
            key,
            (sample_index, jitter, batch),
            sun_sample,
            target,
        );
        queue.write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame));
    }

    /// The `Frame` uniform of a dispatch, from `camera` under the key light `key`.
    fn frame_uniform(
        &self,
        camera: &Camera,
        key: &KeyLight,
        (sample_index, jitter, batch): (u32, [f32; 2], u32),
        sun_sample: u32,
        target: &Target,
    ) -> FrameUniform {
        FrameUniform {
            sun: key.light.uniform(),
            params: [sample_index, self.seed, self.debug_view.index(), batch],
            jitter: [jitter[0], jitter[1], target.resolution.output.1 as f32, 0.0],
            look_up: {
                let [x, y, z] = camera.horizon_up;
                [x as f32, y as f32, z as f32, 0.0]
            },
            look: {
                let mut look = self.look.uniform();
                // The key light's radiance: what the air lets through to the ground of the sun's
                // light, or of the moon's (see [`KeyLight`]).
                let [r, g, b] = key.radiance;
                look.sun = [r, g, b, 0.0];
                look
            },
            flags: [
                u32::from(self.stages.smooth_normals),
                0,
                self.stages.normal_bias.weight().to_bits(),
                u32::from(self.look.atmosphere.is_some()),
            ],
            light: [
                sun_sample,
                // 0 without GI, 1 with the bounce and the cache, 2 with the flat ambient.
                if self.sun_and_sky_only {
                    0
                } else if self.flat_ambient {
                    2
                } else {
                    1
                },
                u32::from(!self.sun_and_sky_only),
                self.shadow_rays,
            ],
            gi: [
                self.gi_frame,
                u32::from(self.gi_boost > 0),
                self.shadow_weight as u32,
                self.leaf_transmission_depth_pin.unwrap_or_else(|| {
                    leaf_transmission_depth(&machine::profile(), self.backend().is_hardware())
                }),
            ],
            boost_min: [
                self.gi_boost_box.0[0],
                self.gi_boost_box.0[1],
                self.gi_boost_box.0[2],
                0,
            ],
            boost_max: [
                self.gi_boost_box.1[0],
                self.gi_boost_box.1[1],
                self.gi_boost_box.1[2],
                0,
            ],
            moon: match &self.night.moon {
                Some(moon) => {
                    let [x, y, z] = moon.direction;
                    [x, y, z, moon.angular_radius.cos()]
                }
                None => [0.0, 1.0, 0.0, 2.0],
            },
            moon_disc: match &self.night.moon {
                Some(moon) => {
                    let [r, g, b] = crate::night::disc_radiance(moon.light, moon.angular_radius);
                    [r, g, b, 1.0]
                }
                None => [0.0; 4],
            },
            night: [
                self.night.stars,
                self.night.moon.map_or(0.0, |moon| moon.visible),
                // How violet the sky, the far haze and the water's mirror are (#490).
                self.night_look.violet * self.post.light().night,
                self.post.light().calm_sky,
            ],
            star_rows: self.night.star_rows.map(|[x, y, z]| [x, y, z, 0.0]),
            water: [self.water_time, 0.0, 0.0, 0.0],
            water_wind: {
                let [x, y, z] = self.wind();
                [x, y, z, self.ground_level as f32]
            },
            water_tier: {
                let tier = self.water_tier();
                [
                    tier.wave_layers,
                    tier.reflection as u32,
                    (tier.depth_m as f32).to_bits(),
                    0,
                ]
            },
            gi_reach: [
                self.gi_reach().reach(),
                f32::from(u8::from(self.own_light_stale > 0)),
                self.gi_rays.per_block as f32,
                0.0,
            ],
            specular: [
                f32::from(u8::from(self.specular_tier().mirror_rays)),
                0.0,
                0.0,
                0.0,
            ],
            pre_exposure: {
                let scale = camera_exposure::pre_exposure_scale(self.post.light().pre_exposure);
                let unscale = scale.recip();
                // Only the à-trous filter's image is half float, so only it is stored scaled.
                let denoised = if self.denoise == Denoise::Full && self.denoise_written.is_some() {
                    unscale
                } else {
                    1.0
                };
                [scale, unscale, denoised, 0.0]
            },
        }
    }

    /// Everything of this tracer that the Reference of `camera` under `sun` is made of, bar the
    /// scene's Voxels, as text: what a kept Reference is told apart by (`client lookdev
    /// --test-set`, #828). What only Primary reads is left out.
    pub(crate) fn reference_inputs(
        &mut self,
        camera: &Camera,
        sun: &Sun,
        target: &Target,
    ) -> Vec<(&'static str, String)> {
        let view = View::new(camera, sun, &self.night, self.haze(), target);
        let key = self.key_light(camera, sun);
        self.light_camera(camera, sun, &key);
        let mut frame = self.frame_uniform(camera, &key, (0, CENTRE, 0), 0, target);
        // Primary's: the shadow rays, the radiance cache, the mirror ray and the denoiser.
        frame.light[3] = 0;
        frame.gi[..3].fill(0);
        frame.boost_min = [0; 4];
        frame.boost_max = [0; 4];
        frame.gi_reach = [0.0; 4];
        frame.specular = [0.0; 4];
        frame.pre_exposure[2] = 0.0;
        let code = crate::reference_mean::reference_code(self.backend().is_hardware());
        vec![
            ("view", format!("{view:?}")),
            ("camera_uniform", format!("{:?}", camera.uniform())),
            ("frame_uniform", format!("{frame:?}")),
            ("look", format!("{:?}", self.look)),
            ("night_look", format!("{:?}", self.night_look)),
            ("stages", format!("{:?}", self.stages)),
            ("options", format!("{:?}", self.reference_options)),
            ("materials", format!("{:016x}", self.materials_hash)),
            ("code", format!("{code:016x}")),
            ("backend", format!("{:?}", self.backend())),
        ]
    }

    /// Lights the camera as a sample of the Reference from `camera` under `sun` would, for a kept
    /// mean that is shown with no sample drawn.
    pub(crate) fn light_for_reference(&mut self, camera: &Camera, sun: &Sun) {
        let key = self.settle_key(camera, sun);
        self.light_camera(camera, sun, &key);
    }

    /// The stops of pre-exposure that the Reference's image is stored with.
    pub(crate) fn reference_pre_exposure(&self) -> u32 {
        self.reference_pre_exposure
    }

    /// Says that the Reference's image, written from outside, is stored with `stops`.
    pub(crate) fn set_reference_pre_exposure(&mut self, stops: u32) {
        self.reference_pre_exposure = stops;
    }

    /// Primary's frame over every pixel of the lit image of `target`, at the internal resolution:
    /// primary visibility, then the smooth normals and the lit image drawn from what it found, then
    /// the display transform, which makes the encoded lit image. A debug view is drawn by primary
    /// visibility itself (the upscaler draws the history length one), and passes through the
    /// display transform as it is.
    #[allow(clippy::too_many_arguments)]
    fn dispatch_primary(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
        rate: f32,
        denoise: Option<&denoise::Frame>,
    ) {
        self.dispatch(
            device,
            profiler,
            encoder,
            "primary",
            &self.primary,
            target.resolution.internal,
            &target.lit_hdr.view,
            target,
        );
        // A debug view that primary visibility drew skips the lighting: it is the colours as they
        // are. The history length is the upscaler's, over the lit image; the cache's cells are
        // drawn by the lit image's pass, from the same GI as the lit image has.
        let drawn_early = !matches!(
            self.debug_view,
            DebugView::Lit | DebugView::HistoryLength | DebugView::CacheCells
        );
        let debug = !matches!(self.debug_view, DebugView::Lit | DebugView::HistoryLength);
        if !drawn_early {
            // The clouds' shadow map and sky come first: the bounce light and the lit image read
            // them (and not for a debug view's colours).
            let clouds = !debug && self.prepare_clouds(device, queue, profiler, encoder, target);
            if self.stages.smooth_normals {
                self.dispatch_normals(device, profiler, encoder, target);
            }
            self.dispatch_shadows(device, profiler, encoder, target);
            self.dispatch_gi(device, profiler, encoder, target, clouds);
            self.dispatch_water(device, profiler, encoder, target, clouds);
            self.dispatch_specular(device, profiler, encoder, target, clouds);
            let written = self.dispatch_denoise(device, queue, profiler, encoder, target, denoise);
            self.dispatch_shade(device, profiler, encoder, target, written, clouds);
            // The clouds go over the lit image, after `shade` and before `post`.
            if clouds {
                self.encode_clouds(profiler, encoder);
            }
        }
        self.post.encode(
            device,
            queue,
            profiler,
            encoder,
            &target.lit_hdr,
            &target.lit_scratch,
            &target.lit,
            self.stages,
            debug,
            Exposed::Primary,
            Metering::Adapt(rate),
            self.post.light().pre_exposure,
        );
    }

    /// Sets the Weather that Primary's clouds draw (#335): [`Weather::Clear`] (the default) draws
    /// none and runs no pass. Needs a Planet ([`Tracer::set_ground_level`]): the layers are
    /// spheres about its centre. The Reference view has no clouds until slice 4 of
    /// `docs/clouds.md` (ADR 0005's Clouds row), so this restarts nothing of it.
    ///
    /// A clear sky holds no memory of the pass: going back to clear frees it (the kernels stay, so
    /// that turning the clouds on again builds no pipeline).
    pub fn set_weather(&mut self, weather: Weather) {
        self.weather = weather;
        self.release_clouds_if_clear();
    }

    pub fn weather(&self) -> Weather {
        self.weather
    }

    /// Sets the feet of the falls near the camera (#371), picked by the client from the
    /// generator's list ([`brick_store::nearest_fall_feet`]): at most [`brick_store::MAX_FALLS`],
    /// nearest first, in Voxels in the Planet's frame. The cloud pass draws a light mist at each
    /// foot and runs for them even under a clear sky; an empty list under a clear sky lets the
    /// pass release its memory.
    pub fn set_falls(&mut self, feet: &[brick_store::FallFoot]) {
        self.falls.clear();
        self.falls
            .extend(feet.iter().take(brick_store::MAX_FALLS).map(|f| {
                let at = f.at.map(|v| (v / brick_store::VOXELS_PER_METRE) as f32);
                (at, [f.size[0], f.size[1], f.strength()])
            }));
        self.release_clouds_if_clear();
    }

    /// The falls' feet and mist sizes the cloud pass has, in metres from the Planet's centre (tests).
    pub fn falls(&self) -> &[([f32; 3], [f32; 3])] {
        &self.falls
    }

    /// Releases the cloud pass's memory when neither clouds nor mist are drawn: a clear sky with no
    /// fall near.
    fn release_clouds_if_clear(&mut self) {
        if self.weather.is_clear()
            && self.falls.is_empty()
            && let Some(clouds) = self.clouds.get_mut().unwrap().as_mut()
        {
            clouds.release();
        }
    }

    /// Pins the foliage shadow-ray depth (#402), or lets the machine choose it with `None` (tests).
    pub fn set_leaf_transmission_depth(&mut self, depth: Option<u32>) {
        self.leaf_transmission_depth_pin = depth;
    }

    /// Sets what the cloud pass does. The default is the machine's ([`CloudTier::for_machine`]);
    /// goldens and tests pin [`CloudTier::FLOOR`].
    pub fn set_cloud_tier(&mut self, tier: CloudTier) {
        self.cloud_pin = Some(tier);
    }

    /// Whether a tier is pinned ([`Tracer::set_cloud_tier`]).
    pub fn cloud_is_pinned(&self) -> bool {
        self.cloud_pin.is_some()
    }

    /// Lifts the pin of [`Tracer::set_cloud_tier`]: the clouds are the controller's again.
    pub fn unpin_cloud_tier(&mut self) {
        self.cloud_pin = None;
    }

    /// The tier the clouds draw at: the pinned one, or else the controller's, which starts at the
    /// machine's ceiling ([`CloudTier::for_machine`]) under the player's cap and steps by the
    /// measured time of the cloud passes ([`crate::cloud_control`]).
    pub fn cloud_tier(&self) -> CloudTier {
        self.cloud_pin.unwrap_or_else(|| {
            let mut state = self.cloud_state.lock().unwrap();
            self.cloud_control_of(&mut state).tier()
        })
    }

    /// The machine the clouds are sized for: the profile that was set or the machine's, and whether its
    /// adapter has ray queries (a profile that was set stands for the whole machine).
    fn cloud_machine(&self, settings: &CloudSettings) -> (machine::Profile, bool) {
        match settings.profile {
            Some(profile) => (profile, profile.ray_queries),
            None => (machine::profile(), self.adapter_ray_queries),
        }
    }

    /// Says what size the view the clouds are drawn over is: the march's images are held to the
    /// machine's budget for them at it ([`crate::clouds::march_image_budget`]), which may make the ceiling
    /// half resolution. A ceiling that changes starts the controller again on the new ladder, and only then.
    pub fn set_cloud_internal(&mut self, internal: (u32, u32)) {
        if self.cloud_state.get_mut().unwrap().internal == Some(internal) {
            return;
        }
        let before = self.cloud_ceiling();
        self.cloud_state.get_mut().unwrap().internal = Some(internal);
        if self.cloud_ceiling() != before {
            self.cloud_state.get_mut().unwrap().control = None;
        }
    }

    /// The machine's ceiling tier for the view the clouds are drawn over (see
    /// [`CloudTier::for_machine_at`]): the one the controller's ladder ends at and a bench pins. The
    /// whole of it before there is a view.
    pub fn cloud_ceiling(&self) -> CloudTier {
        let state = self.cloud_state.lock().unwrap();
        self.cloud_ceiling_of(&state)
    }

    fn cloud_ceiling_of(&self, state: &CloudState) -> CloudTier {
        let (profile, queries) = self.cloud_machine(&state.settings);
        match state.internal {
            Some(internal) => CloudTier::for_machine_at(&profile, queries, internal),
            None => CloudTier::for_machine(&profile, queries),
        }
    }

    /// The controller of `state`, made from the machine's ladder the first time.
    fn cloud_control_of<'a>(&self, state: &'a mut CloudState) -> &'a mut CloudControl {
        if state.control.is_none() {
            let ceiling = self.cloud_ceiling_of(state);
            let settings = state.settings;
            state.control = Some(CloudControl::new(
                cloud_control::ladder(ceiling),
                settings.quality,
                settings.target_hz,
            ));
        }
        state.control.as_mut().expect("made above")
    }

    /// Sets the player's cap on the clouds' quality (Auto, the default, has none). A pinned tier
    /// ignores it.
    pub fn set_cloud_quality(&mut self, quality: CloudQuality) {
        let state = self.cloud_state.get_mut().unwrap();
        state.settings.quality = quality;
        if let Some(control) = state.control.as_mut() {
            control.set_quality(quality);
        }
    }

    pub fn cloud_quality(&self) -> CloudQuality {
        self.cloud_state.lock().unwrap().settings.quality
    }

    /// Sets the rate the machine is aimed at, in frames a second (its display's refresh rate): the
    /// clouds' budget is a share of that frame's time ([`cloud_control::budget_ms`]).
    pub fn set_cloud_target_hz(&mut self, hz: f64) {
        let state = self.cloud_state.get_mut().unwrap();
        state.settings.target_hz = hz;
        if let Some(control) = state.control.as_mut() {
            control.set_target_hz(hz);
        }
    }

    /// Has the clouds' ladder be that of `profile` in place of the machine's (and of its adapter: the
    /// profile's `ray_queries` stands for the adapter's), for tests and tools (the low-end reference
    /// on a big machine without `--profile`): the controller starts again.
    pub fn set_cloud_profile(&mut self, profile: Option<machine::Profile>) {
        let state = self.cloud_state.get_mut().unwrap();
        state.settings.profile = profile;
        state.control = None;
    }

    /// Has the controller be told `ms` as the time of the cloud passes in place of the profiler's,
    /// and `frame_s` as each frame's time in place of the clock's: a synthetic load, for tests of
    /// the controller. A pinned tier never reads either.
    pub fn set_cloud_synthetic(&mut self, load_ms: Option<f64>, frame_s: Option<f64>) {
        let state = self.cloud_state.get_mut().unwrap();
        state.settings.load_ms = load_ms;
        state.settings.frame_s = frame_s;
    }

    /// Where the controller is: its rung of the ladder, the budget and the last window's measure.
    pub fn cloud_status(&self) -> cloud_control::Status {
        let mut state = self.cloud_state.lock().unwrap();
        self.cloud_control_of(&mut state).controller().status()
    }

    /// The controller's step for a frame that draws clouds: takes in the time of the passes of the
    /// frames before (the profiler's, with the clock's frame time) and returns the tier to draw. A
    /// device that does not time its passes has nothing to measure and holds the Medium rung.
    fn step_cloud_control(&self, profiler: &Profiler) -> CloudTier {
        let mut state = self.cloud_state.lock().unwrap();
        let now = std::time::Instant::now();
        let dt = state.settings.frame_s.unwrap_or_else(|| {
            state
                .last_frame
                .map_or(0.0, |at| now.duration_since(at).as_secs_f64())
        });
        state.last_frame = Some(now);
        let load = state.settings.load_ms;
        let measure = load.or_else(|| cloud_control::measure(profiler.timings()));
        let timed = load.is_some() || profiler.supported();
        let control = self.cloud_control_of(&mut state);
        if !timed {
            control.unmeasured();
        } else if let Some(ms) = measure {
            control.observe(ms, dt);
        }
        control.tier()
    }

    /// Tells the tracer whether the **adapter** has ray queries (what [`crate::RtDevice::unavailable`]
    /// says: `None` is yes), which the machine's cloud tier reads: a machine whose adapter has none
    /// (a GTX 1650, an RX 570) is at the floor whatever its threads, and one that has them but runs
    /// the compute backend by the player's setting is not. Not what the device was made with.
    pub fn set_adapter_ray_queries(&mut self, has: bool) {
        if self.adapter_ray_queries != has {
            // The machine's ladder follows the adapter.
            self.cloud_state.get_mut().unwrap().control = None;
        }
        self.adapter_ray_queries = has;
    }

    /// Whether the cloud pass counts its steps and its history's rejections ([`Counters`]); atomics
    /// in the march, so not for a timed frame.
    pub fn set_cloud_counters(&mut self, on: bool) {
        self.cloud_counters = on;
    }

    /// The counters of the last frame drawn with counting on.
    pub fn cloud_counters(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Counters> {
        let guard = self.clouds.lock().unwrap();
        guard.as_deref().map(|c| c.read_counters(device, queue))
    }

    /// Has the cloud shadow map's fill draw a hard edge `metres` along the plane's right axis in
    /// place of the clouds, for tests of what the denoiser does to a cloud shadow's edge.
    pub fn set_cloud_test_edge(&mut self, edge: Option<(f32, f32)>) {
        self.cloud_test_edge = edge;
    }

    /// The cloud shadow map the lit image reads, texels by cascade (tests).
    pub fn read_cloud_shadow_map(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Option<Vec<Vec<[f32; 4]>>> {
        let guard = self.clouds.lock().unwrap();
        guard
            .as_deref()
            .and_then(|c| c.read_shadow_map(device, queue))
    }

    /// The density cache of the last frame: its plan, slabs and memory (#337).
    pub fn cloud_cache_stats(&self) -> Option<crate::clouds::CacheStats> {
        let guard = self.clouds.lock().unwrap();
        guard.as_deref().and_then(Clouds::cache_stats)
    }

    /// The density cache's generation that the marches read, for tests.
    pub fn read_cloud_cache(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Vec<f32>> {
        let guard = self.clouds.lock().unwrap();
        guard.as_deref().and_then(|c| c.read_cache(device, queue))
    }

    /// The cloud shadow map of the last frame: its plan, rows and memory.
    pub fn cloud_shadow_stats(&self) -> Option<crate::clouds::ShadowStats> {
        let guard = self.clouds.lock().unwrap();
        guard.as_deref().and_then(Clouds::shadow_stats)
    }

    /// Bytes of GPU memory the clouds hold.
    pub fn cloud_bytes(&self) -> u64 {
        let guard = self.clouds.lock().unwrap();
        guard.as_deref().map_or(0, |c| c.bytes())
    }

    /// Notes the view of a frame for the cloud pass: it draws only under a Weather, over a Planet.
    fn note_clouds(&mut self, camera: &Camera, key: &KeyLight, internal: (u32, u32)) {
        self.set_cloud_internal(internal);
        let on = (!self.weather.is_clear() || !self.falls.is_empty()) && self.ground_level > 0.0;
        self.cloud_view = on.then(|| CloudView {
            camera: *camera,
            key_dir: key.light.direction(),
            key_radiance: key.radiance,
            key_is_moon: key.is_moon,
            planet_radius_m: self.ground_level / brick_store::VOXELS_PER_METRE,
            internal,
        });
    }

    /// What the clouds do before the lit image is drawn, if the frame has clouds (`note_clouds`):
    /// the shadow map's rows and the sky table with the clouds in it ([`Clouds::prepare`]). Returns
    /// whether it did. A frame with no clouds puts the sky table back as the air made it.
    fn prepare_clouds(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
    ) -> bool {
        let Some(view) = &self.cloud_view else {
            self.restore_clear_sky(device, queue, profiler, encoder);
            return false;
        };
        let weather = match &self.weather {
            Weather::Override(weather) => Some(weather),
            Weather::Clear => None,
        };
        let mut guard = self.clouds.lock().unwrap();
        let made = guard.is_none();
        let clouds = guard.get_or_insert_with(|| Box::new(Clouds::new(device)));
        if made
            && self
                .clouds_reset
                .swap(false, std::sync::atomic::Ordering::Relaxed)
        {
            clouds.reset();
        }
        clouds.set_test_edge(self.cloud_test_edge);
        // The time the last frames' fill took, which sets how many frames a generation is spread
        // over (unless a test pinned the tier).
        if let Some(ms) = profiler
            .timings()
            .pass("cloud_shadow")
            .and_then(|pass| pass.times.last())
        {
            clouds.note_fill_ms(ms);
        }
        if let Some(ms) = profiler
            .timings()
            .pass("cloud_cache")
            .filter(|pass| pass.active)
            .and_then(|pass| pass.times.last())
        {
            clouds.note_cache_ms(ms);
        }
        let tier = match self.cloud_pin {
            Some(pin) => pin,
            None => self.step_cloud_control(profiler),
        };
        clouds.prepare(
            device,
            queue,
            profiler,
            encoder,
            view,
            weather,
            &self.falls,
            self.water_time,
            &tier,
            self.cloud_counters,
            self.cloud_pin.is_none(),
            &self.atmosphere,
            &self.camera_buffer,
            &self.frame_buffer,
            &target.gbuffer,
            &target.lit_hdr,
            self.post.light().pre_exposure,
        );
        self.dispatch_mist_sun(device, queue, profiler, encoder, clouds);
        true
    }

    /// The sun at each fall's mist past the land (`mist_sun` in `shade.wgsl`), copied to where the
    /// cloud pass reads it. Nothing with no fall near.
    fn dispatch_mist_sun(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        clouds: &Clouds,
    ) {
        let count = self.falls.len().min(brick_store::MAX_FALLS);
        if count == 0 {
            return;
        }
        let mut feet = [[[0.0f32; 4]; brick_store::MAX_FALLS]; 2];
        for (i, (at, size)) in self.falls.iter().take(count).enumerate() {
            feet[0][i] = [at[0], at[1], at[2], 0.0];
            feet[1][i] = [size[0], size[1], 0.0, 0.0];
        }
        queue.write_buffer(&self.mist_feet, 0, bytemuck::bytes_of(&feet));
        let shares = self.mist_sun_shares.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mist sun"),
            layout: &self.mist_sun_layout,
            entries: &[
                buffer_entry(2, &self.frame_buffer),
                buffer_entry(4, &self.materials),
                buffer_entry(40, &self.mist_feet),
                wgpu::BindGroupEntry {
                    binding: 41,
                    resource: wgpu::BindingResource::TextureView(&shares),
                },
            ],
        });
        {
            let mut pass = profiler.compute_pass(encoder, "mist_sun");
            pass.set_pipeline(&self.mist_sun);
            pass.set_bind_group(0, &self.scene.group, &[]);
            self.bind_hw(&mut pass);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups(count as u32, 1, 1);
        }
        let (target, at) = clouds.mist_sun_target();
        encoder.copy_texture_to_buffer(
            self.mist_sun_shares.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: target,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: at,
                    bytes_per_row: None,
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: count as u32,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
    }

    /// The cloud pass over the lit image, after [`Tracer::prepare_clouds`] of the frame.
    fn encode_clouds(&self, profiler: &mut Profiler, encoder: &mut wgpu::CommandEncoder) {
        if let Some(clouds) = self.clouds.lock().unwrap().as_mut() {
            clouds.encode(profiler, encoder);
        }
    }

    /// Puts the sun-free sky table back as the air made it, if the clouds were in it.
    fn restore_clear_sky(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        // No clouds in this frame: the water reads `ground_sky` itself (#487).
        self.atmosphere.set_mirror_live(false);
        if let Some(clouds) = self.clouds.lock().unwrap().as_mut() {
            clouds.restore_sky(
                device,
                queue,
                profiler,
                encoder,
                &self.atmosphere,
                &self.frame_buffer,
            );
        }
    }

    /// What the lit image's kernels bind for the cloud shadows: the frame's map if the clouds drew
    /// one (`clouds`) and a generation is filled, and nothing to read otherwise.
    fn cloud_shadow_bindings<'a>(
        &'a self,
        clouds: Option<&'a Clouds>,
        drawn: bool,
    ) -> (&'a wgpu::Buffer, &'a wgpu::TextureView) {
        clouds
            .filter(|_| drawn)
            .and_then(Clouds::shadow_binding)
            .unwrap_or((&self.unshadowed.0, &self.unshadowed.1))
    }

    /// The smooth normal of every hit of the G-buffer (`normals` in `shade.wgsl`).
    fn dispatch_normals(
        &self,
        device: &wgpu::Device,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
    ) {
        let view = plane_entry;
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("smooth normals"),
            layout: &self.normals_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.frame_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.materials.as_entire_binding(),
                },
                view(5, &target.gbuffer),
                view(6, &target.surface),
                view(7, &target.normals),
            ],
        });
        let (width, height) = target.resolution.internal;
        let mut pass = profiler.compute_pass(encoder, "normals");
        pass.set_pipeline(&self.normals);
        pass.set_bind_group(0, &self.scene.group, &[]);
        self.bind_hw(&mut pass);
        pass.set_bind_group(1, &group, &[]);
        pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
    }

    /// The sun's light at every hit of the G-buffer: the shadow rays of each pixel
    /// (`shadows` in `shade.wgsl`), from the geometric face, towards points of the sun's disc.
    fn dispatch_shadows(
        &self,
        device: &wgpu::Device,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
    ) {
        let view = plane_entry;
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sun shadows"),
            layout: &self.shadows_layout,
            entries: &[
                buffer_entry(0, &self.camera_buffer),
                buffer_entry(2, &self.frame_buffer),
                buffer_entry(4, &self.materials),
                view(5, &target.gbuffer),
                view(6, &target.surface),
                view(8, &target.normals),
                view(9, &target.sun_weights),
            ],
        });
        let (width, height) = target.resolution.internal;
        let mut pass = profiler.compute_pass(encoder, "shadows");
        pass.set_pipeline(&self.shadows);
        pass.set_bind_group(0, &self.scene.group, &[]);
        self.bind_hw(&mut pass);
        pass.set_bind_group(1, &group, &[]);
        pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
    }

    /// The light from the bounce, the sky and the emitters at every hit of the G-buffer (`gi_trace`
    /// in `gi.wgsl`), and the radiance cache's fold of the frame's samples (`gi_resolve` in
    /// `cache.wgsl`), in one timed pass called `gi`.
    fn dispatch_gi(
        &self,
        device: &wgpu::Device,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
        clouds: bool,
    ) {
        let view = plane_entry;
        let guard = self.clouds.lock().unwrap();
        let (shadow_uniform, shadow_map) = self.cloud_shadow_bindings(guard.as_deref(), clouds);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gi"),
            layout: &self.gi_layout,
            entries: &[
                buffer_entry(0, &self.camera_buffer),
                buffer_entry(2, &self.frame_buffer),
                buffer_entry(4, &self.materials),
                view(5, &target.gbuffer),
                view(6, &target.surface),
                view(8, &target.normals),
                view(10, &target.sun_weights),
                buffer_entry(EMITTERS_BINDING, &self.emitter_buffer),
                buffer_entry(GI_CACHE_BINDING, &self.gi_cache),
                view(20, &target.gi_light),
                buffer_entry(28, shadow_uniform),
                view_entry(29, shadow_map),
            ]
            .into_iter()
            .chain(self.atmosphere.entries())
            .collect::<Vec<_>>(),
        });
        let resolve = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gi resolve"),
            layout: &self.gi_resolve_layout,
            entries: &[
                buffer_entry(2, &self.frame_buffer),
                buffer_entry(GI_CACHE_BINDING, &self.gi_cache),
            ],
        });
        let (width, height) = target.resolution.internal;
        let mut pass = profiler.compute_pass(encoder, "gi");
        pass.set_pipeline(&self.gi);
        pass.set_bind_group(0, &self.scene.group, &[]);
        self.bind_hw(&mut pass);
        pass.set_bind_group(1, &group, &[]);
        // One pixel of each 2 x 2 block (`gi_lattice_offset`), a quarter of the threads, and a layer
        // more for each further ray near the camera (`gi_traced`).
        pass.dispatch_workgroups(
            width.div_ceil(2).div_ceil(8),
            height.div_ceil(2).div_ceil(8),
            self.gi_rays.per_block,
        );
        pass.set_pipeline(&self.gi_resolve);
        pass.set_bind_group(0, &self.scene.group, &[]);
        self.bind_hw(&mut pass);
        pass.set_bind_group(1, &resolve, &[]);
        pass.dispatch_workgroups(GI_CACHE_SLOTS.div_ceil(64) as u32, 1, 1);
    }

    /// The water's pass (`water_pass` in `shade.wgsl`, #369), timed as `water`: the albedo of every
    /// water pixel seen straight on, and its mirror ray's lit hit on a tier that traces the
    /// reflection.
    fn dispatch_water(
        &self,
        device: &wgpu::Device,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
        clouds: bool,
    ) {
        self.dispatch_reflection(
            device,
            profiler,
            encoder,
            target,
            clouds,
            ReflectionPass {
                name: "water",
                layout: &self.water_layout,
                pipeline: &self.water,
                outputs: &[
                    plane_entry(WATER_ALBEDO_OUT_BINDING, &target.water_albedo),
                    plane_entry(WATER_MIRROR_OUT_BINDING, &target.water_mirror),
                ],
                traces: true,
            },
        );
    }

    /// The mirror ray of polished surfaces (`specular` in `shade.wgsl`, #404), timed as
    /// `specular`. On a tier that traces none the pass is there and empty, so that the frame's
    /// passes are the same on every machine; `shade_pass` then reads nothing of its image.
    fn dispatch_specular(
        &self,
        device: &wgpu::Device,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
        clouds: bool,
    ) {
        self.dispatch_reflection(
            device,
            profiler,
            encoder,
            target,
            clouds,
            ReflectionPass {
                name: "specular",
                layout: &self.specular_layout,
                pipeline: &self.specular,
                outputs: &[plane_entry(GLOSSY_OUT_BINDING, &target.glossy)],
                traces: self.specular_tier().mirror_rays,
            },
        );
    }

    /// A pass that traces reflection rays, after `gi`, which folds the frame's samples into the
    /// radiance cache that a ray's landing is lit from; the lit image's pass reads what it writes.
    fn dispatch_reflection(
        &self,
        device: &wgpu::Device,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
        clouds: bool,
        reflection: ReflectionPass<'_>,
    ) {
        let view = plane_entry;
        let guard = self.clouds.lock().unwrap();
        let (shadow_uniform, shadow_map) = self.cloud_shadow_bindings(guard.as_deref(), clouds);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(reflection.name),
            layout: reflection.layout,
            entries: &[
                buffer_entry(0, &self.camera_buffer),
                buffer_entry(2, &self.frame_buffer),
                buffer_entry(4, &self.materials),
                view(5, &target.gbuffer),
                view(6, &target.surface),
                view(8, &target.normals),
                buffer_entry(EMITTERS_BINDING, &self.emitter_buffer),
                buffer_entry(GI_CACHE_BINDING, &self.gi_cache),
                buffer_entry(28, shadow_uniform),
                view_entry(29, shadow_map),
            ]
            .into_iter()
            .chain(reflection.outputs.iter().cloned())
            .chain(self.atmosphere.entries())
            .collect::<Vec<_>>(),
        });
        let (width, height) = target.resolution.internal;
        let mut pass = profiler.compute_pass(encoder, reflection.name);
        pass.set_pipeline(reflection.pipeline);
        pass.set_bind_group(0, &self.scene.group, &[]);
        self.bind_hw(&mut pass);
        pass.set_bind_group(1, &group, &[]);
        if reflection.traces {
            pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
        }
    }

    /// The denoiser (`denoise.rs`, #55), in one timed pass called `denoise`: the frame's samples of
    /// the sun's weight and the incident light at every pixel (`gi_samples`), then, with a `frame`
    /// to carry on from (not for a frame with no history to keep, as `encode_primary`'s) and unless
    /// the denoiser is off, the temporal accumulation and the filter. Returns the history image the
    /// frame wrote, which says where the result is (`Buffers::result`); `None` for a frame with no
    /// history to keep, which `shade_pass` lights with the samples.
    fn dispatch_denoise(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
        frame: Option<&denoise::Frame>,
    ) -> Option<usize> {
        let view = plane_entry;
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("denoise samples"),
            layout: &self.samples_layout,
            entries: &[
                buffer_entry(0, &self.camera_buffer),
                buffer_entry(2, &self.frame_buffer),
                view(5, &target.gbuffer),
                view(6, &target.surface),
                view(8, &target.normals),
                view(10, &target.sun_weights),
                view(21, &target.gi_light),
                view(22, target.denoise.samples()),
            ],
        });
        let size = target.resolution.internal;
        let mut pass = profiler.compute_pass(encoder, "denoise");
        pass.set_pipeline(&self.samples);
        pass.set_bind_group(0, &self.scene.group, &[]);
        self.bind_hw(&mut pass);
        pass.set_bind_group(1, &group, &[]);
        pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
        let frame = frame?;
        self.denoise_pass.encode(
            device,
            queue,
            &mut pass,
            frame,
            self.denoise,
            size,
            &target.denoise,
            &target.gbuffer,
            &target.surface,
            &target.normals,
        );
        Some(frame.written())
    }

    /// The lit image as linear light, from the G-buffer and the light at each hit: the sun's weight
    /// and the incident light, denoised or not (`shade_pass` in `shade.wgsl`). `written` is the
    /// history image the denoiser's frame wrote, if it ran.
    fn dispatch_shade(
        &self,
        device: &wgpu::Device,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target,
        written: Option<usize>,
        clouds: bool,
    ) {
        let view = plane_entry;
        let guard = self.clouds.lock().unwrap();
        let (shadow_uniform, shadow_map) = self.cloud_shadow_bindings(guard.as_deref(), clouds);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shade"),
            layout: &self.shade_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.camera_buffer.as_entire_binding(),
                },
                view(1, &target.lit_hdr),
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.frame_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.materials.as_entire_binding(),
                },
                view(5, &target.gbuffer),
                view(6, &target.surface),
                view(8, &target.normals),
                buffer_entry(EMITTERS_BINDING, &self.emitter_buffer),
                buffer_entry(GI_CACHE_BINDING, &self.gi_cache),
                view(
                    DENOISED_BINDING,
                    target.denoise.result(self.denoise, written),
                ),
                view(WATER_ALBEDO_BINDING, &target.water_albedo),
                view(WATER_MIRROR_BINDING, &target.water_mirror),
                view(GLOSSY_BINDING, &target.glossy),
                buffer_entry(28, shadow_uniform),
                view_entry(29, shadow_map),
            ]
            .into_iter()
            .chain(self.atmosphere.entries())
            .collect::<Vec<_>>(),
        });
        let (width, height) = target.resolution.internal;
        let mut pass = profiler.compute_pass(encoder, "shade");
        pass.set_pipeline(&self.shade);
        pass.set_bind_group(0, &self.scene.group, &[]);
        self.bind_hw(&mut pass);
        pass.set_bind_group(1, &group, &[]);
        pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
    }

    /// Runs `pipeline` over every pixel of an image `size` big, drawing to `image`.
    #[allow(clippy::too_many_arguments)]
    fn dispatch(
        &self,
        device: &wgpu::Device,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        name: &str,
        pipeline: &wgpu::ComputePipeline,
        (width, height): (u32, u32),
        image: &wgpu::TextureView,
        target: &Target,
    ) {
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("camera, image, accumulation, materials and G-buffer"),
            layout: &self.camera_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(image),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.frame_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: target.accum.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.materials.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&target.gbuffer.view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&target.surface.view),
                },
                buffer_entry(EMITTERS_BINDING, &self.emitter_buffer),
            ]
            .into_iter()
            .chain(self.atmosphere.entries())
            .collect::<Vec<_>>(),
        });
        let mut pass = profiler.compute_pass(encoder, name);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.scene.group, &[]);
        self.bind_hw(&mut pass);
        pass.set_bind_group(1, &group, &[]);
        pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
    }

    /// Casts `rays` through `trace()` on the GPU and returns the hits, in order.
    pub fn trace_rays(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rays: &[Ray],
    ) -> Vec<Option<Hit>> {
        self.probe(device, queue, rays, &[])
            .into_iter()
            .map(|(hit, _)| hit)
            .collect()
    }

    /// [`Self::trace_rays`], with the entry that a water face at each hit reads: the hit's own, or
    /// the sea's or still water's by `metres_over_sea` of that ray (zero for a ray without one;
    /// the shader's `water_read`, #366), as `Hit.water`'s word unpacked.
    pub fn trace_rays_reading_water(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rays: &[Ray],
        metres_over_sea: &[f32],
    ) -> Vec<Option<(Hit, WaterEntry)>> {
        self.probe(device, queue, rays, metres_over_sea)
            .into_iter()
            .map(|(hit, read)| hit.map(|hit| (hit, WaterEntry::unpack(read))))
            .collect()
    }

    /// The probe: each ray's hit and the word that `water_read` gives for it.
    fn probe(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rays: &[Ray],
        metres_over_sea: &[f32],
    ) -> Vec<(Option<Hit>, u32)> {
        if rays.is_empty() {
            return Vec::new();
        }
        // The hardware backend's frame is round the first ray's cell.
        self.follow_hw(device, queue, None, rays[0].cell.map(f64::from));
        // Three vec4s per ray: cell, origin, direction.
        let input: Vec<[u32; 4]> = rays
            .iter()
            .enumerate()
            .flat_map(|(n, r)| {
                let bits = |v: [f32; 3], w: f32| {
                    [v[0].to_bits(), v[1].to_bits(), v[2].to_bits(), w.to_bits()]
                };
                [
                    [r.cell[0] as u32, r.cell[1] as u32, r.cell[2] as u32, 0],
                    bits(r.origin, 0.0),
                    bits(r.dir, metres_over_sea.get(n).copied().unwrap_or(0.0)),
                ]
            })
            .collect();
        let rays_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("probe rays"),
            contents: bytemuck::cast_slice(&input),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let hits_size = (rays.len() * 4 * 16) as u64;
        let hits_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("probe hits"),
            size: hits_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        if self.probe_pipeline.is_none() {
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("probe"),
                entries: &[
                    layout_entry(0, buffer_binding(STORAGE_READ)),
                    layout_entry(
                        1,
                        buffer_binding(wgpu::BufferBindingType::Storage { read_only: false }),
                    ),
                ],
            });
            let pipeline = compute_pipeline(
                device,
                "probe",
                shaders::PROBE,
                "probe",
                &layout,
                &self.scene_layout,
                self.hw.as_ref().map(|h| &h.layout),
                &[],
                &self.paging.shader_pages(self.shader_pages),
            );
            self.probe_pipeline = Some((layout, pipeline));
        }
        let (probe_layout, pipeline) = self.probe_pipeline.as_ref().expect("just made");
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("probe"),
            layout: probe_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: rays_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: hits_buffer.as_entire_binding(),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            // A one-shot probe with its own submit, so not timed.
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default()); // untimed
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &self.scene.group, &[]);
            self.bind_hw(&mut pass);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups((rays.len() as u32).div_ceil(64), 1, 1);
        }
        let bytes = crate::read_buffer(device, queue, encoder, &hits_buffer, hits_size);
        let words: &[[u32; 4]] = bytemuck::cast_slice(&bytes);
        words
            .chunks(4)
            .map(|c| {
                let float = |w: u32| f32::from_bits(w);
                let read = c[3][1];
                let hit = (c[1][3] == 1).then(|| Hit {
                    t: float(c[0][3]),
                    position: [float(c[0][0]), float(c[0][1]), float(c[0][2])],
                    normal: [float(c[1][0]), float(c[1][1]), float(c[1][2])].map(|n| n as i32),
                    voxel: [c[2][0] as i32, c[2][1] as i32, c[2][2] as i32],
                    material: c[2][3] as u16,
                    // A real entry's top byte has its three reserved bits clear, NO_WATER's does not.
                    water: (c[3][0] != u32::MAX).then(|| WaterEntry::unpack(c[3][0])),
                    level: c[3][2],
                });
                (hit, read)
            })
            .collect()
    }
}

/// The pixels in an image of `size`.
fn pixels(size: (u32, u32)) -> u64 {
    u64::from(size.0) * u64::from(size.1)
}

/// The samples one dispatch takes when `samples` are asked for on an image of `size`: at least 1,
/// and at most [`max_samples`] of the size, the cap that keeps a dispatch's work bounded.
fn batch_of(samples: u32, size: (u32, u32)) -> u32 {
    samples.clamp(1, max_samples(pixels(size)))
}

/// Whether `bx` is within [`EDIT_SETTLING_REACH`] Voxels of `camera` along every axis.
fn box_near(bx: ([i32; 3], [i32; 3]), camera: [f64; 3]) -> bool {
    (0..3).all(|a| {
        let (lo, hi) = (f64::from(bx.0[a]), f64::from(bx.1[a]));
        (camera[a].clamp(lo, hi) - camera[a]).abs() <= EDIT_SETTLING_REACH
    })
}

/// Whether `outer` holds all of `inner`.
fn box_holds(outer: ([i32; 3], [i32; 3]), inner: ([i32; 3], [i32; 3])) -> bool {
    (0..3).all(|a| outer.0[a] <= inner.0[a] && outer.1[a] >= inner.1[a])
}

/// The frames left of the boost and its box after an Edit with box `reach`, when `frames` were left
/// with the box `current` (`frames` is 0 when none is settling):
/// - no boost is settling: the Edit's box for [`GI_BOOST_FRAMES`];
/// - otherwise the boxes merge ([`merged_boost_box`]) and the frames start over, **except** that
///   a box that the Edit did not change keeps the frames it had: the whole world's after a sun
///   change (an Edit, a server's from anywhere, does not make it forget fast for longer than the
///   sun's change did), and a dig's, kept against Edits far off that it does not hold.
fn boost_after_edit(
    frames: u32,
    current: ([i32; 3], [i32; 3]),
    reach: ([i32; 3], [i32; 3]),
    camera: [f64; 3],
) -> (u32, ([i32; 3], [i32; 3])) {
    if frames == 0 {
        return (GI_BOOST_FRAMES, reach);
    }
    let merged = merged_boost_box(current, reach, camera);
    if merged == EVERYWHERE || (merged == current && !box_holds(current, reach)) {
        return (frames, merged);
    }
    (GI_BOOST_FRAMES, merged)
}

/// The box of cells that forget fast after an Edit whose box is `reach`, while the box `current`
/// (of a sun change, [`EVERYWHERE`], or of an Edit) is still settling:
/// - a sun change's whole-world box stays the whole world (every cell's light is the old sun's);
/// - two Edits' boxes are merged, while the merge is at most [`GI_BOOST_MAX_EXTENT`] Voxels across
///   on each axis;
/// - past that one of the two is kept: the one near the camera (`camera`), the newest if both or
///   neither are (so a server's Edit from the far side of the world does not take the box from the
///   dig the player is watching settle).
fn merged_boost_box(
    current: ([i32; 3], [i32; 3]),
    reach: ([i32; 3], [i32; 3]),
    camera: [f64; 3],
) -> ([i32; 3], [i32; 3]) {
    if current == EVERYWHERE {
        return EVERYWHERE;
    }
    let both: ([i32; 3], [i32; 3]) = (
        std::array::from_fn(|a| current.0[a].min(reach.0[a])),
        std::array::from_fn(|a| current.1[a].max(reach.1[a])),
    );
    let small = (0..3)
        .all(|a| i64::from(both.1[a]) - i64::from(both.0[a]) <= i64::from(GI_BOOST_MAX_EXTENT));
    if small {
        both
    } else if !box_near(reach, camera) && box_near(current, camera) {
        current
    } else {
        reach
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_key_fade_is_the_same_at_two_scales_of_light() {
        use super::{KEY_FADE, key_fade};
        use crate::camera_exposure::{NIGHT_LIMIT_EV100, SUNLIT_FACE_EV100, light_precision};
        let night = light_precision(Some(NIGHT_LIMIT_EV100));
        for part in [0.0, 0.1, 0.5, 0.9, 1.0, 2.0] {
            let day = key_fade(part * KEY_FADE, Some(SUNLIT_FACE_EV100));
            let dark = key_fade(part * KEY_FADE / night, Some(NIGHT_LIMIT_EV100));
            assert_eq!(day, dark, "at {part} of the window");
        }
        // By day it is what it was.
        assert_eq!(key_fade(KEY_FADE / 2.0, Some(SUNLIT_FACE_EV100)), 0.5);
    }

    #[test]
    fn the_leaf_depth_override_takes_a_whole_number_up_to_the_ceiling() {
        use super::{LEAF_TRANSMISSION_DEPTH_CEILING, parse_leaf_depth};
        for depth in 1..=LEAF_TRANSMISSION_DEPTH_CEILING {
            assert_eq!(parse_leaf_depth(&format!(" {depth} ")), Some(depth));
        }
        for text in ["0", "9", "-4", "four", "4.0", ""] {
            assert_eq!(parse_leaf_depth(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_water_time_wraps_in_f64_to_the_period_and_keeps_a_millisecond_after_a_day() {
        use super::{WATER_PERIOD, wrapped_water_time};
        assert_eq!(wrapped_water_time(0.0), 0.0);
        assert_eq!(wrapped_water_time(12.5), 12.5);
        assert_eq!(wrapped_water_time(WATER_PERIOD), 0.0);
        // A day and a bit: the f32 that is made is the wrapped f64's, not a wrapped f32's.
        let t: f64 = 86_400.0 * 30.0 + 1234.567;
        let want = t.rem_euclid(WATER_PERIOD);
        assert!((f64::from(wrapped_water_time(t)) - want).abs() < 1e-3);
        // A step across the wrap goes back to the start of the cycle, and no time is negative.
        assert!(wrapped_water_time(-1.0) > 4000.0);
    }

    #[test]
    fn a_sun_change_then_an_edit_keeps_the_whole_world_box() {
        let reach = ([0, 0, 0], [200, 200, 200]);
        assert_eq!(merged_boost_box(EVERYWHERE, reach, [0.0; 3]), EVERYWHERE);
        // Far from the camera too.
        assert_eq!(
            merged_boost_box(EVERYWHERE, reach, [1.0e6, 0.0, 0.0]),
            EVERYWHERE
        );
    }

    #[test]
    fn edits_that_come_while_one_settles_merge_up_to_the_cap_and_no_further() {
        let a = ([0, 0, 0], [400, 400, 400]);
        let near = ([1000, 0, 0], [1400, 400, 400]);
        let merged = merged_boost_box(a, near, [0.0; 3]);
        assert_eq!(
            merged,
            ([0, 0, 0], [1400, 400, 400]),
            "within the cap: both"
        );
        // Past the cap (2048 along x): the one near the camera, and the newest of two near ones.
        let past = ([2000, 0, 0], [2400, 400, 400]);
        let camera = [0.0; 3];
        assert_eq!(
            merged_boost_box(a, past, camera),
            past,
            "the newest of two near"
        );
        // The camera is at the origin; this one is 100 km away along x.
        let far = ([2_000_000, 0, 0], [2_000_400, 400, 400]);
        assert_eq!(
            merged_boost_box(a, far, camera),
            a,
            "a far Edit does not take the dig's box"
        );
        assert_eq!(
            merged_boost_box(far, a, camera),
            a,
            "the one near the camera, the newest"
        );
        let far_too = ([3_000_000, 0, 0], [3_000_400, 400, 400]);
        assert_eq!(
            merged_boost_box(far, far_too, camera),
            far_too,
            "neither near: the newest"
        );
    }

    #[test]
    fn an_edit_shortens_the_upscalers_history_only_within_its_reach_of_the_camera() {
        let bx = ([0, 0, 0], [400, 400, 400]);
        assert!(box_near(bx, [0.0, 0.0, 0.0]));
        assert!(
            box_near(bx, [400.0 + EDIT_SETTLING_REACH, 0.0, 0.0]),
            "at the reach"
        );
        assert!(
            !box_near(bx, [400.0 + EDIT_SETTLING_REACH + 1.0, 0.0, 0.0]),
            "past it"
        );
        assert!(!box_near(bx, [0.0, -EDIT_SETTLING_REACH - 1.0, 0.0]));
    }

    /// A tracer of an empty scene, with the camera at `camera` as of its last frame (Needs a Vulkan
    /// device).
    fn tracer_at(camera: [f64; 3]) -> Tracer {
        let (_, device, _) = request_gpu(shared_instance(), None, false).unwrap();
        let scene = Scene::new(&brick_store::BrickStore::new(), None);
        let mut tracer = Tracer::new(&device, &scene).unwrap();
        tracer.camera_position = camera;
        tracer
    }

    fn brick_at(x: i32) -> BrickCoord {
        BrickCoord([x, 0, 0])
    }

    /// The box that an Edit of `brick` alone boosts.
    fn reach_of(brick: BrickCoord) -> ([i32; 3], [i32; 3]) {
        (
            brick.0.map(|k| k * 8 - GI_BOOST_MARGIN),
            brick.0.map(|k| (k + 1) * 8 + GI_BOOST_MARGIN),
        )
    }

    #[test]
    fn edits_through_the_tracer_boost_their_box_and_leave_a_sun_changes_box_and_frames_alone() {
        // Needs a Vulkan device.
        let mut tracer = tracer_at([0.0; 3]);
        // No boost settling: the Edit's box alone, for the frames (and not the initial EVERYWHERE
        // merged with it).
        tracer.edit_made(&[brick_at(3)]);
        assert_eq!(tracer.gi_boost_box, reach_of(brick_at(3)));
        assert_eq!(tracer.gi_boost, GI_BOOST_FRAMES);
        // A sun change: the whole world, and an Edit that comes 10 frames later (a server's, from
        // anywhere) leaves both the box and the 20 frames that were left.
        tracer.sun_changed();
        assert_eq!(tracer.gi_boost_box, EVERYWHERE);
        tracer.gi_boost = 20;
        tracer.edit_made(&[brick_at(900_000)]);
        assert_eq!(tracer.gi_boost_box, EVERYWHERE, "still the whole world");
        assert_eq!(
            tracer.gi_boost, 20,
            "and its frames are the sun's, not the Edit's"
        );
    }

    #[test]
    fn a_dig_kept_against_far_edits_does_not_have_its_frames_extended_by_them() {
        // Needs a Vulkan device.
        let mut tracer = tracer_at([0.0; 3]);
        tracer.edit_made(&[brick_at(3)]);
        let dig = tracer.gi_boost_box;
        tracer.gi_boost = 12;
        // Edits 100 km off, one after another: the dig's box and its 12 frames stay.
        for far in [250_000, 260_000, 270_000] {
            tracer.edit_made(&[brick_at(far)]);
            assert_eq!(tracer.gi_boost_box, dig);
            assert_eq!(tracer.gi_boost, 12);
        }
        // An Edit inside the dig's box (the next brick) does change what is settling there: the
        // frames start over, in a box that holds both.
        tracer.edit_made(&[brick_at(4)]);
        assert_eq!(tracer.gi_boost, GI_BOOST_FRAMES);
        assert!(box_holds(tracer.gi_boost_box, reach_of(brick_at(3))));
        assert!(box_holds(tracer.gi_boost_box, reach_of(brick_at(4))));
    }

    #[test]
    fn a_batch_is_clamped_by_the_size_of_the_image_it_is_of() {
        use crate::batch::MAX_BATCH_SAMPLES;
        assert_eq!(batch_of(0, (2560, 1440)), 1);
        assert_eq!(batch_of(100, (2560, 1440)), MAX_BATCH_SAMPLES);
        assert_eq!(batch_of(100, (1280, 720)), MAX_BATCH_SAMPLES);
        assert_eq!(batch_of(100, (3840, 2160)), 7, "4K");
        assert_eq!(batch_of(5, (3840, 2160)), 5);
        assert_eq!(batch_of(100, (7680, 4320)), 1, "8K");
        assert_eq!(pixels((3840, 2160)), 8_294_400);
    }

    use super::*;
    use crate::{request_gpu, shared_instance};

    /// The size of the window is part of the view that the Reference view is of (#189): a window
    /// that is resized is a change, and cuts to Primary. Needs a Vulkan device.
    #[test]
    fn the_size_of_the_window_is_part_of_the_view() {
        let (_, device, _) = request_gpu(shared_instance(), None, false).unwrap();
        let (camera, sun) = (
            Camera::looking_at([0.0, 5.0, 0.0], [0.0; 3]),
            Sun::default(),
        );
        let at = |size: (u32, u32), scale: f32| {
            let target = Target::with_full_reference(&device, Resolution::scaled(size, scale));
            View::new(&camera, &sun, &Night::NONE, 1.0, &target)
        };
        assert_eq!(at((64, 36), 0.5), at((64, 36), 0.5));
        assert_ne!(at((64, 36), 0.5), at((96, 54), 0.5), "the window's size");
        // The Reference view is traced at the window's size, so Primary's scale is not in it.
        assert_eq!(at((64, 36), 0.5), at((64, 36), 1.0));
        let moved = Camera::looking_at([1.0, 5.0, 0.0], [0.0; 3]);
        let target = Target::with_full_reference(&device, Resolution::native(64, 36));
        assert_ne!(
            View::new(&camera, &sun, &Night::NONE, 1.0, &target),
            View::new(&moved, &sun, &Night::NONE, 1.0, &target)
        );
    }
}
