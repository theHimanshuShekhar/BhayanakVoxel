//! The Primary view's clouds (#335, slice 1a of `docs/clouds.md`; ADR 0013): a compute pass
//! between `shade` and `post` that marches the cloud layers from the camera to the G-buffer's hit
//! distance (or to infinity for the sky), at a fraction of the internal resolution, keeps a
//! temporal history of its own and composites `L = L_cloud + T_cloud * L_surface` over the lit
//! image.
//!
//! - **One timed pass, `clouds`**: the march, the history's resolve, the composite and the copy of
//!   its result back over the lit image are four dispatches of one pass, so `passes[clouds]` in the
//!   bench's report is what the clouds cost a frame (the gate of `docs/clouds.md`, "The gates"),
//!   the copy too. The tileable noise is made once, outside it, in a submission of its own, the
//!   first time the pass runs (and again after the clouds were released).
//! - **The tiers** ([`CloudTier`]): the floor is quarter resolution, one octave, no density cache and
//!   a 256² shadow map; the ceiling half resolution and cascaded maps. The cache and the controller
//!   are slice 1c.
//! - **Cloud shadows and sky light (#336, slice 1b)**: before the lit image is drawn the pass
//!   fills a few rows a frame of a Beer shadow map (`cloud_shadow.rs`, two generations, the other
//!   read), and composites the clouds over black into the sun-free sky table the views read (the
//!   atmosphere's clear copy of it is what the clouds take their own ambient from). The lit image
//!   reads the map after the denoiser (`cloud_shadow.wgsl`). Two more timed passes, `cloud_shadow`
//!   and `cloud_sky`, which with `clouds` are what the clouds cost a frame.
//! - **The Weather** ([`Weather`]) feeds the pass: a clear sky, or the Weather override (a regime, a
//!   cover, a wind and a held time). The seeded Weather of slice 3a comes in through the same
//!   [`WeatherOverride`] values: the pass does not know where they are from.
//! - **Primary only**: the Reference view draws no clouds until slice 4 (ADR 0005's table), and the
//!   convergence phase runs under [`Weather::Clear`], which draws nothing and runs no pass.
//! - It reads the G-buffer, the lit image and textures, so it is the same on the hardware and the
//!   compute backends.

use bytemuck::{Pod, Zeroable};

use crate::atmosphere::{AtmosphereTables, MIRROR_SKY_BINDING};
use crate::camera::Camera;
use crate::cloud_cache::{self, CachePlan, MachineClass};
use crate::cloud_shadow::{FillSchedule, Geometry, MAX_CASCADES, ShadowPlan};
use crate::profiler::Profiler;
use crate::shaders;
use crate::tracer::{Plane, buffer_binding, buffer_entry, layout_entry, plane_entry};

/// The regimes the Weather picks from (`docs/clouds.md`, "The regimes and their altitudes"). The
/// altitudes are heights above sea level, which is the Planet's radius at the camera
/// ([`Tracer::set_ground_level`](crate::tracer::Tracer::set_ground_level)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Regime {
    /// A. Pastel cumulus, 0.6 to 1.8 km: the fair sky.
    #[default]
    Cumulus,
    /// B. A stratocumulus deck, 0.45 to 1.1 km, under cirrus at about 5 km.
    Deck,
    /// C. Towers with anvils, up to 6.5 km: storms and the tropics.
    Tower,
    /// D. A sea of clouds, below 0.9 km: dawn, valleys, cold coasts.
    Sea,
}

impl Regime {
    pub const ALL: [Regime; 4] = [Regime::Cumulus, Regime::Deck, Regime::Tower, Regime::Sea];

    /// The name the flags and the report use.
    pub fn name(self) -> &'static str {
        match self {
            Regime::Cumulus => "cumulus",
            Regime::Deck => "deck",
            Regime::Tower => "tower",
            Regime::Sea => "sea",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.name() == name)
    }

    /// The cover (0 to 1) the regime has unless an override says another: broken cumulus, a thick
    /// deck, sparse towers, a full sea.
    pub fn default_cover(self) -> f32 {
        match self {
            Regime::Cumulus => 0.42,
            Regime::Deck => 0.72,
            Regime::Tower => 0.28,
            Regime::Sea => 0.85,
        }
    }

    /// The next regime in [`Regime::ALL`], round to the first: the debug key's step.
    pub fn next(self) -> Self {
        let at = Self::ALL.iter().position(|&r| r == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }
}

/// What the Weather says of the sky over the camera, for the cloud pass: the Weather override of
/// `docs/clouds.md` ("Testing"), and the interface slice 3a feeds from the seeded Weather.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherOverride {
    pub regime: Regime,
    /// Cover, 0 (nothing) to 1 (everywhere); [`Regime::default_cover`] is the regime's own.
    pub cover: f32,
    /// The wind's velocity in metres a second, in the Planet's frame: the clouds drift with it.
    pub wind: [f32; 3],
    /// The Weather's time in seconds, which the drift is of. A test or a golden holds it; the
    /// game steps it with the World clock. An f64, so that stepping it by a frame's time stays exact
    /// for days (an f32 stops adding 16 ms at about 73 hours); the GPU gets it as an f32.
    pub time_s: f64,
}

impl WeatherOverride {
    /// The wind the clouds drift with unless another is set: a light breeze (7 and 3.5 m/s).
    pub const BREEZE: [f32; 3] = [7.0, 0.0, 3.5];

    /// `regime` at its own cover, in a light breeze, at time 0.
    pub fn new(regime: Regime) -> Self {
        Self {
            regime,
            cover: regime.default_cover(),
            wind: Self::BREEZE,
            time_s: 0.0,
        }
    }

    /// The same regime with its cover set (clamped to 0..1).
    pub fn with_cover(mut self, cover: f32) -> Self {
        self.cover = cover.clamp(0.0, 1.0);
        self
    }

    pub fn with_wind(mut self, wind: [f32; 3]) -> Self {
        self.wind = wind;
        self
    }

    pub fn at_time(mut self, time_s: f64) -> Self {
        self.time_s = time_s;
        self
    }

    /// The override a seeded [`planet_gen::weather::WeatherSample`] at `time` gives: the
    /// dominant regime weight, the cover, the wind vector and the Weather's time. The cloud pass
    /// does not know where its override values came from.
    pub fn from_seeded(
        sample: planet_gen::weather::WeatherSample,
        time: planet_gen::weather::WeatherTime,
    ) -> Self {
        let regime = match sample.dominant_regime() {
            planet_gen::weather::Regime::Cumulus => Regime::Cumulus,
            planet_gen::weather::Regime::Deck => Regime::Deck,
            planet_gen::weather::Regime::Tower => Regime::Tower,
            planet_gen::weather::Regime::Sea => Regime::Sea,
        };
        Self {
            regime,
            cover: sample.cover.clamp(0.0, 1.0) as f32,
            wind: sample.wind.map(|v| v as f32),
            time_s: time.seconds(),
        }
    }
}

/// The sky the Primary view draws clouds of.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Weather {
    /// No clouds: the pass does not run and the frame is what it was before the clouds (the
    /// clear-sky switch, and what the convergence phase and the existing goldens run under).
    #[default]
    Clear,
    /// The Weather override's values.
    Override(WeatherOverride),
}

impl Weather {
    pub fn is_clear(&self) -> bool {
        matches!(self, Weather::Clear)
    }

    /// The seeded Weather of `docs/clouds.md`, slice 3a, fed through the override's interface:
    /// the cloud pass reads the same [`WeatherOverride`] values whether they came from a debug
    /// key, a golden or the seeded Weather.
    pub fn seeded(
        sample: planet_gen::weather::WeatherSample,
        time: planet_gen::weather::WeatherTime,
    ) -> Self {
        Weather::Override(WeatherOverride::from_seeded(sample, time))
    }
}

/// The two extras of the ceiling (`docs/clouds.md`, "Scaling"), the first things the controller
/// gives up: light that only a big machine has time for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extras {
    /// The light the ground sends up into a cloud's base: the key light on the ground below it and
    /// the sky's, by the base's height over the ground.
    pub ground_bounce: bool,
    /// The air's transmittance between the camera and each sample of the march, in place of once
    /// at the cloud's front.
    pub step_transmittance: bool,
}

impl Extras {
    pub const NONE: Extras = Extras {
        ground_bounce: false,
        step_transmittance: false,
    };
    pub const ALL: Extras = Extras {
        ground_bounce: true,
        step_transmittance: true,
    };

    /// Whether either extra is on.
    pub fn any(&self) -> bool {
        self.ground_bounce || self.step_transmittance
    }

    /// The uniform's bits for them (the shader's `EXTRA_*`).
    fn bits(&self) -> u32 {
        u32::from(self.ground_bounce) | (u32::from(self.step_transmittance) << 1)
    }
}

/// How much the cloud pass does: the knobs that the controller of slice 1c turns
/// ([`crate::cloud_control`]; `docs/clouds.md`, "Scaling"). Goldens and tests pin one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloudTier {
    /// The march is of one pixel of each `block` x `block` of the internal image: 4 is quarter
    /// resolution (a sixteenth of the pixels), 2 half and 1 the full internal resolution.
    pub block: u32,
    /// Octaves of the light's multiple scattering and of the density's erosion, 1 to 3.
    pub octaves: u32,
    /// Levels of the density cache that the light marches read (slice 1c): none reads the density
    /// function, up to [`crate::cloud_cache::MAX_LEVELS`] (the coarse ones first).
    pub cache_levels: u32,
    /// The ground bounce and the per-step atmospheric transmittance.
    pub extras: Extras,
    /// The Beer shadow map (slice 1b): its size, cascades and the frames a generation takes; none
    /// draws no cloud shadows.
    pub shadow: Option<ShadowPlan>,
    /// The most steps of the march on a ray's segment of one layer.
    pub near_steps: u32,
    /// Samples of the march toward the key light, at most 8.
    pub light_steps: u32,
}

impl CloudTier {
    /// The floor (`docs/clouds.md`, "Scaling"): quarter resolution, one octave, no density cache, no
    /// extras, the 256² shadow map of one cascade, and the lightest march (the spike's low-end
    /// settings). Goldens and tests pin it.
    pub const FLOOR: CloudTier = CloudTier {
        block: 4,
        octaves: 1,
        cache_levels: 0,
        extras: Extras::NONE,
        shadow: Some(ShadowPlan::FLOOR),
        near_steps: 40,
        light_steps: 4,
    };

    /// The ceiling: the full internal resolution, three octaves, all the cache's levels, the
    /// extras and the shadow map's three cascades of 512². The controller steps from here down
    /// ([`crate::cloud_control::ladder`]).
    pub const CEILING: CloudTier = CloudTier {
        block: 1,
        octaves: 3,
        cache_levels: crate::cloud_cache::MAX_LEVELS as u32,
        extras: Extras::ALL,
        shadow: Some(ShadowPlan::CEILING),
        near_steps: 64,
        light_steps: 6,
    };

    /// The block the march is of: the Bayer tables are of 2 x 2 and 4 x 4 blocks, so a tier of 3 is
    /// a 4, one of 0 or 1 is the full resolution and every pixel is marched.
    pub fn march_block(&self) -> u32 {
        match self.block {
            0 | 1 => 1,
            2 => 2,
            _ => 4,
        }
    }

    /// The tier for a machine as it draws a view of `internal` pixels: [`CloudTier::for_machine`]'s
    /// with the march's images held to the machine's budget for them
    /// ([`march_image_budget`]): at a resolution the full-resolution set does not fit (2560 x 1440 and
    /// over on the unknown, a card of 4 GB or less at 1440p), the ceiling is half resolution, with its
    /// octaves and extras, and then quarter. The floor is always the floor.
    pub fn for_machine_at(
        profile: &machine::Profile,
        adapter_ray_queries: bool,
        internal: (u32, u32),
    ) -> CloudTier {
        Self::for_machine(profile, adapter_ray_queries).fitted(profile, internal)
    }

    /// This tier with its march's resolution coarsened until its images fit the machine's budget for
    /// them at `internal` pixels (see [`march_image_budget`]); no coarser than the floor's quarter.
    pub fn fitted(mut self, profile: &machine::Profile, internal: (u32, u32)) -> CloudTier {
        let budget = march_image_budget(profile);
        while self.march_block() < 4 && march_image_bytes(self.march_block(), internal) > budget {
            self.block = if self.march_block() < 2 { 2 } else { 4 };
            // A coarser march has more of each pixel's time: the steps of the lower rungs
            // ([`crate::cloud_control::steps_for`]).
            (self.near_steps, self.light_steps) = crate::cloud_control::steps_for(self.block);
        }
        self
    }

    /// The tier for a machine: the **most** that it carries, which the controller steps down from
    /// and the player's cap holds under. The floor on the low end (the low-end profile,
    /// `profile`, `machine::profile()`'s: 4 threads, or a run held to it) and on an adapter that
    /// has no ray queries (`adapter_ray_queries` false: a GTX 1650 or RX 570, the compute tracer's
    /// class of GPU), whatever the controller finds: the floor is what a small machine is sized to
    /// run. It is the **adapter's** answer, which [`crate::RtDevice::unavailable`] holds, and not
    /// the profile's `ray_queries`, which only says whether ray queries are allowed. A player who
    /// picks the compute backend on a capable GPU keeps the ceiling: the setting is not the GPU.
    /// Above the floor, the shadow map's cascades ([`ShadowPlan::for_machine`]) and the density
    /// cache's levels ([`crate::cloud_cache::MachineClass`]) are the machine's own, two or three on
    /// a big one; the resolution, the octaves and the extras are the controller's, by the measured
    /// time of the pass.
    pub fn for_machine(profile: &machine::Profile, adapter_ray_queries: bool) -> CloudTier {
        let class = MachineClass::of(profile, adapter_ray_queries);
        if class == MachineClass::Floor {
            Self::FLOOR
        } else {
            CloudTier {
                shadow: Some(ShadowPlan::for_machine(profile, adapter_ray_queries)),
                cache_levels: class.cache_levels(),
                ..Self::CEILING
            }
        }
    }
}

impl Default for CloudTier {
    fn default() -> Self {
        Self::FLOOR
    }
}

/// What a frame needs to know of the view, set by the tracer before it draws.
#[derive(Clone, Copy, Debug)]
pub struct CloudView {
    pub camera: Camera,
    /// The unit vector towards the key light, and its radiance (see `KeyLight`).
    pub key_dir: [f32; 3],
    pub key_radiance: [f32; 3],
    pub key_is_moon: bool,
    /// The Planet's sea level radius in metres.
    pub planet_radius_m: f64,
    pub internal: (u32, u32),
}

/// Bytes of the march's images for a march of one pixel of each `block` x `block` of an internal
/// image of `internal` pixels: the march (an Rgba16F and an Rg32F plane), the history's two of each,
/// at the march's size, and the composite's Rgba16F at the full one. At the full resolution that is
/// 56 bytes a pixel: 206 MiB at 2560 x 1440 and 464 MiB at 4K; at half 20 and at quarter 11.
pub fn march_image_bytes(block: u32, internal: (u32, u32)) -> u64 {
    let block = match block {
        0 | 1 => 1,
        2 => 2,
        _ => 4,
    };
    let full = u64::from(internal.0) * u64::from(internal.1);
    let low = u64::from(internal.0.div_ceil(block)) * u64::from(internal.1.div_ceil(block));
    low * (8 + 8) * 2 + low * 8 * 2 + full * 8
}

/// What the machine gives the march's images, in bytes: a thirty-second of its video memory where the
/// profile has it (a discrete card's own, #646; or less: `--video-memory-mib`, the environment, the
/// low end's 4 GiB), between a floor of 64 MiB and a ceiling of 1 GiB; where it does not 256 MiB, the
/// share of 8 GiB. So the low end's 4 GiB gives 128 MiB (full resolution to 1080p), 8 GiB or unknown
/// 256 MiB (to 2560 x 1440), 16 GiB 512 MiB (4K) and a 24 GiB card 768 MiB.
pub fn march_image_budget(profile: &machine::Profile) -> u64 {
    profile
        .video_memory
        .map_or(256 * machine::MIB, |v| v / 32)
        .clamp(64 * machine::MIB, machine::GIB)
}

/// Counters the pass keeps when asked: indexes into the counters buffer (the shader's `C_*`).
/// They cost atomics in the march, so a frame that counts is not a timed one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counters {
    pub raw: [u32; 16],
}

impl Counters {
    pub const RAYS: usize = 0;
    pub const STEPS: usize = 1;
    pub const STEPS_MAX: usize = 2;
    pub const PIXELS: usize = 3;
    pub const HIST_VALID: usize = 4;
    pub const HIST_CLAMPED: usize = 5;
    pub const HIST_DEPTH_REJECT: usize = 6;
    pub const INSIDE: usize = 7;
    pub const CLOUD_PIXELS: usize = 8;
    pub const HIST_NEW: usize = 9;
    /// The greatest marched radiance, as f32 bits (it is positive, so the integer order holds).
    pub const L_MAX: usize = 10;
    /// Marched pixels whose radiance was not finite or sane (dropped).
    pub const BAD: usize = 11;
    /// Valid history fetches that are not of a low-resolution texel's centre (to 0.02 of a texel):
    /// none for a still camera, whose fetch is of the block's centre and so does not blur.
    pub const HIST_OFFCENTRE: usize = 12;
    /// Light-march samples that the density cache served, and ones it did not (outside every level,
    /// or no cache): slice 1c.
    pub const CACHE_HITS: usize = 13;
    pub const CACHE_MISSES: usize = 14;

    /// The mean steps of a ray that met a layer.
    pub fn steps_per_ray(&self) -> Option<f64> {
        (self.raw[Self::RAYS] > 0)
            .then(|| f64::from(self.raw[Self::STEPS]) / f64::from(self.raw[Self::RAYS]))
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct CloudUniform {
    cam: [f32; 4],
    key_dir: [f32; 4],
    key_rad: [f32; 4],
    sizes: [u32; 4],
    cfg: [u32; 4],
    run: [u32; 4],
    march: [f32; 4],
    layer0: [f32; 4],
    layer0b: [f32; 4],
    layer1: [f32; 4],
    layer1b: [f32; 4],
    wind: [f32; 4],
    prev_cam: [f32; 4],
    prev_right: [f32; 4],
    prev_up: [f32; 4],
    prev_fwd: [f32; 4],
    /// The shadow map being filled (the shader's `sm_*`).
    sm_light: [f32; 4],
    sm_right: [f32; 4],
    sm_up: [f32; 4],
    sm_casc: [[f32; 4]; MAX_CASCADES],
    sm_fill: [u32; 4],
    /// The density cache (slice 1c): the levels of the generation that is read, the cells on a side
    /// and deep, and the flags (the extras: see `EXTRA_*` in the shader).
    cache: [u32; 4],
    /// The generation that is read: its up, east and north, and its levels' floors.
    cl_up: [f32; 4],
    cl_east: [f32; 4],
    cl_north: [f32; 4],
    cl_floor: [f32; 4],
    /// The generation being filled, the same.
    cb_up: [f32; 4],
    cb_east: [f32; 4],
    cb_north: [f32; 4],
    cb_floor: [f32; 4],
    /// The slabs this frame fills: the first, how many, and the levels of the generation.
    cb_fill: [u32; 4],
    /// Where the clouds of the generation that is read have drifted to since it was filled, in metres.
    cl_shift: [f32; 4],
    /// The feet of the falls near the camera (#371), in metres from the Planet's centre: the mist
    /// at each, up to `MAX_FALLS` of them (`cfg.w` says how many hold a foot).
    falls: [[f32; 4]; brick_store::MAX_FALLS],
    /// The mist at each foot: its spread across and its height in metres in x and y, and how thick
    /// it is against a great fall in z.
    fall_sizes: [[f32; 4]; brick_store::MAX_FALLS],
    /// The share of the key light that gets past the land to each foot's mist. Written as 1 and
    /// then, in the same frame, copied over from the tracer's `mist_sun` kernel.
    fall_sun: [[f32; 4]; brick_store::MAX_FALLS],
}

/// What the lit image's kernels read of the shadow map (`cloud_shadow.wgsl`'s `CloudShadowU`).
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct ShadowUniform {
    cam: [f32; 4],
    light: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    casc: [[f32; 4]; MAX_CASCADES],
    /// The Planet's radius in metres in x.
    planet: [f32; 4],
}

/// The share of the sky's light that a place under a cloud thick enough loses, at most: the dimming
/// of the ground under an overcast sky (the sky's light is the table's, with the clouds in it, and
/// this is the clouds' shade over what is below them).
pub const SKY_DIM: f32 = 0.5;

impl ShadowUniform {
    fn new(geometry: &Geometry, camera_m: [f32; 3], planet_radius_m: f32) -> Self {
        let mut casc = [[0.0; 4]; MAX_CASCADES];
        for (k, c) in casc.iter_mut().enumerate().take(geometry.cascades as usize) {
            *c = [
                geometry.centres[k][0],
                geometry.centres[k][1],
                geometry.halves[k],
                0.0,
            ];
        }
        Self {
            cam: f4(camera_m, 1.0),
            light: f4(geometry.light, geometry.size as f32),
            right: f4(geometry.right, geometry.cascades as f32),
            up: f4(geometry.up, SKY_DIM),
            casc,
            planet: [planet_radius_m, 0.0, 0.0, 0.0],
        }
    }
}

const NOISE_SIZE: u32 = 64;

/// A step of the Weather's time between two frames that is more than this is a jump (a scrub, a
/// loaded save), not a frame: the caches and the history hold the clouds of another time and are
/// dropped. A frame's own step is far under it, and a hitch of this length is cheap to refill.
pub const TIME_JUMP_S: f64 = 0.5;

/// How far the clouds have drifted (metres, as a uniform's vec4) at `now` since a cache generation
/// whose first and last slabs were filled at `times`: the wind's velocity by the time since the mean
/// of the two.
pub fn drift_since(wind: [f32; 3], now: f64, times: (f64, f64)) -> [f32; 4] {
    let age = (now - 0.5 * (times.0 + times.1)) as f32;
    [wind[0] * age, wind[1] * age, wind[2] * age, 0.0]
}

/// What the caches and the history hold clouds of: the density function depends on the regime, the
/// cover and the wind (the drift is `wind * time`), and a change of any is another sky. The time is
/// not in it: it moves every frame, and a jump of it is [`TIME_JUMP_S`]'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeatherKey {
    regime: Regime,
    cover: u32,
    wind: [u32; 3],
}

impl WeatherKey {
    pub fn of(weather: &WeatherOverride) -> Self {
        Self {
            regime: weather.regime,
            cover: weather.cover.to_bits(),
            wind: weather.wind.map(f32::to_bits),
        }
    }
}
/// Extinction per metre where the density is 1.
const EXTINCTION: f32 = 0.02;
/// Words of the counters buffer.
const COUNTER_WORDS: usize = 16;

/// A layer: `(base, top, cover, kind)` and `(scale, cell, 0, 0)`, in metres above sea level.
type LayerRow = ([f32; 4], [f32; 4]);

/// The regime's layers, and how many there are (`docs/clouds.md`, "The regimes and their
/// altitudes"). The second layer of a deck is its cirrus.
fn layers(regime: Regime, cover: f32) -> ([LayerRow; 2], u32) {
    let none = ([0.0; 4], [0.0; 4]);
    match regime {
        Regime::Cumulus => (
            [
                ([600.0, 1800.0, cover, 0.0], [EXTINCTION, 3000.0, 0.0, 0.0]),
                none,
            ],
            1,
        ),
        Regime::Deck => (
            [
                ([450.0, 1100.0, cover, 1.0], [EXTINCTION, 2200.0, 0.0, 0.0]),
                ([5000.0, 5700.0, 0.55, 2.0], [0.004, 6000.0, 0.0, 0.0]),
            ],
            2,
        ),
        Regime::Tower => (
            [
                ([600.0, 6500.0, cover, 3.0], [EXTINCTION, 5000.0, 0.0, 0.0]),
                none,
            ],
            1,
        ),
        Regime::Sea => (
            [
                ([0.0, 900.0, cover, 4.0], [EXTINCTION, 1500.0, 0.0, 0.0]),
                none,
            ],
            1,
        ),
    }
}

/// The lowest base and the highest top of the layers, in metres over sea level.
fn layer_heights(lay: &[LayerRow; 2], count: u32) -> (f32, f32) {
    lay[..count as usize]
        .iter()
        .fold((f32::MAX, 0.0f32), |(lo, hi), (row, _)| {
            (lo.min(row[0]), hi.max(row[1]))
        })
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn f4(v: [f32; 3], w: f32) -> [f32; 4] {
    [v[0], v[1], v[2], w]
}

/// What the Planet-centred frame of the camera is, for the shaders.
#[derive(Clone, Copy)]
struct Basis {
    right: [f32; 4],
    up: [f32; 4],
    fwd: [f32; 4],
    cam: [f32; 4],
}

fn basis(camera: &Camera) -> Basis {
    let u = camera.uniform();
    let metres = brick_store::VOXELS_PER_METRE;
    let p = camera.position;
    debug_assert!(dot(p, p).is_finite());
    Basis {
        right: u.right,
        up: u.up,
        fwd: [u.forward[0], u.forward[1], u.forward[2], u.params[0]],
        cam: [
            (p[0] / metres) as f32,
            (p[1] / metres) as f32,
            (p[2] / metres) as f32,
            0.0,
        ],
    }
}

/// A layout entry for a 2D texture that the kernel reads with `textureLoad`.
fn tex2(binding: u32) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
    )
}

fn uint2(binding: u32) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Uint,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
    )
}

/// A 2D texture that the kernel samples with a filtering sampler.
fn tex2f(binding: u32) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
    )
}

fn tex3(binding: u32) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D3,
            multisampled: false,
        },
    )
}

fn store(
    binding: u32,
    format: wgpu::TextureFormat,
    dim: wgpu::TextureViewDimension,
) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format,
            view_dimension: dim,
        },
    )
}

fn store2(binding: u32, format: wgpu::TextureFormat) -> wgpu::BindGroupLayoutEntry {
    store(binding, format, wgpu::TextureViewDimension::D2)
}

fn uni(binding: u32) -> wgpu::BindGroupLayoutEntry {
    layout_entry(binding, buffer_binding(wgpu::BufferBindingType::Uniform))
}

fn view_entry(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}

/// One kernel: its layout and pipeline. Group 0 (the Planet's) is empty: no kernel here walks it.
struct Kernel {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

impl Kernel {
    fn new(
        device: &wgpu::Device,
        module: &wgpu::ShaderModule,
        entry: &str,
        entries: &[wgpu::BindGroupLayoutEntry],
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(entry),
            entries,
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(entry),
            bind_group_layouts: &[None, Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: Some(&pl),
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { layout, pipeline }
    }
}

/// The images that depend on the sizes: the march's, the history's two and the composite's.
struct Targets {
    block: u32,
    low: (u32, u32),
    full: (u32, u32),
    cur: Plane,
    cur_aux: Plane,
    hist: [Plane; 2],
    hist_aux: [Plane; 2],
    out: Plane,
    /// Counts the sets made, to tell them apart in a [`GroupKey`].
    id: u64,
}

/// What the bind groups are of: the tracer's resources that the pass reads or writes, which
/// are the same from frame to frame unless the target is made again (a resize).
#[derive(PartialEq)]
struct GroupKey {
    camera: wgpu::Buffer,
    frame: wgpu::Buffer,
    gbuffer: wgpu::Texture,
    lit_hdr: wgpu::Texture,
    /// Which set of `Targets` (they are made again when the sizes change).
    targets: u64,
}

/// The bind groups of the four kernels, made when `key` changes and not every frame: the history's
/// two images swap, so the resolve and the composite have one group for each of the two slots.
struct Groups {
    key: GroupKey,
    /// Indexed by the history image that is read (the other is written).
    resolve: [wgpu::BindGroup; 2],
    /// Indexed by the history image that the resolve wrote.
    composite: [wgpu::BindGroup; 2],
    copy: wgpu::BindGroup,
}

/// The cloud pass's GPU state: kernels, the noise, the history and the images.
pub struct Clouds {
    noise_kernel: Kernel,
    march_kernel: Kernel,
    resolve_kernel: Kernel,
    composite_kernel: Kernel,
    copy_kernel: Kernel,
    shadow_kernel: Kernel,
    sky_kernel: Kernel,
    /// The water's mirror table (#487), with the sky kernel's bindings.
    mirror_kernel: Kernel,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    counters: wgpu::Buffer,
    /// The tileable noise, made (and submitted) by the first frame that needs it.
    noise: Option<wgpu::TextureView>,
    sized: Option<Targets>,
    /// The bind groups of the pass, for the images in `sized` and the tracer's own resources.
    groups: Option<Groups>,
    /// The history image that the last frame wrote.
    which: usize,
    /// The stops of pre-exposure the last frame's history was stored at.
    history_stops: u32,
    frame: u32,
    /// The next frame fills whole generations (see [`Clouds::reset`]).
    whole_generations: bool,
    prev: Option<Basis>,
    /// What the clouds in the caches and the history are of (see [`WeatherKey`]): `Some(None)` is
    /// the mist-only pass of a clear sky with falls near, `None` is no frame yet. And the time of
    /// the frame before.
    last: Option<Option<WeatherKey>>,
    last_time: Option<f64>,
    /// The Weather's time of each cache generation's first and last slab, by slot: the clouds it
    /// holds are the density function at about the mean of the two.
    cache_times: [(f64, f64); 2],
    /// The shadow map (#336): the schedule of its fill, its two generations' textures, what the lit
    /// image reads of it, and what the fill has cost.
    schedule: FillSchedule,
    maps: Option<ShadowMaps>,
    shadow_uniform: wgpu::Buffer,
    /// The slot of the generation that this frame's lit image reads, if one is filled.
    live: Option<usize>,
    /// The measured time of a whole generation's fill, a running mean, and the frames it is spread
    /// over for it (held until the measure asks for two more or fewer).
    fill_ms: Option<f64>,
    fill_frames: Option<u32>,
    /// What the last frame filled, for the next one's measure.
    last_fill: Option<ShadowStats>,
    /// Whether `ground_sky` has the clouds in it (and so is to be restored when they are gone).
    sky_clouded: bool,
    /// A hard edge for the fill to draw in place of the clouds (tests: [`Clouds::set_test_edge`]).
    test_edge: Option<(f32, f32)>,
    /// The density cache (#337): the kernel that fills a generation, the schedule of the fill, the
    /// two generations' textures, a texel to bind where there is none, and what the fill has cost.
    cache_kernel: Kernel,
    cache_schedule: cloud_cache::FillSchedule,
    cache_maps: Option<CacheMaps>,
    no_cache: wgpu::TextureView,
    /// The slot of the generation that this frame's marches read, if one is filled.
    cache_live: Option<usize>,
    cache_fill_ms: Option<f64>,
    cache_fill_frames: Option<u32>,
    last_cache: Option<CacheStats>,
    /// The march's bind group, made each frame: it holds the cache generation that is read.
    march_group: Option<wgpu::BindGroup>,
}

/// What the density cache is, as the last frame had it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CacheStats {
    pub plan: CachePlan,
    /// Slabs of the grid that the frame filled, and of the whole of a generation.
    pub slabs: u32,
    pub total_slabs: u32,
    /// GPU bytes of both generations.
    pub bytes: u64,
    /// Whether a generation was filled and read.
    pub live: bool,
}

/// The two generations of the density cache: a 3D texture each, the levels one above another
/// (coarse first), a layer a cell deep.
struct CacheMaps {
    levels: u32,
    textures: [wgpu::Texture; 2],
    views: [wgpu::TextureView; 2],
}

impl CacheMaps {
    fn new(device: &wgpu::Device, plan: &CachePlan) -> Self {
        let textures = [0, 1].map(|i| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(&format!("cloud density cache {i}")),
                size: wgpu::Extent3d {
                    width: cloud_cache::SIZE_XY,
                    height: cloud_cache::SIZE_XY,
                    depth_or_array_layers: plan.depth(),
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba16Float,
                // COPY_SRC is for the tests' read-back of the grid.
                usage: wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        });
        let views =
            [0, 1].map(|i| textures[i].create_view(&wgpu::TextureViewDescriptor::default()));
        Self {
            levels: plan.levels,
            textures,
            views,
        }
    }
}

/// What the shadow map is, as the last frame had it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowStats {
    pub plan: ShadowPlan,
    /// Rows of the map that the frame filled, and of the whole of a generation.
    pub rows: u32,
    pub total_rows: u32,
    /// GPU bytes of both generations.
    pub bytes: u64,
    /// Whether a generation was filled and read.
    pub live: bool,
}

/// The two generations of the map: a texture of one layer a cascade each, and its view (a 2D array:
/// a generation is bound to be read, or to be written, by the same view).
struct ShadowMaps {
    size: u32,
    cascades: u32,
    textures: [wgpu::Texture; 2],
    views: [wgpu::TextureView; 2],
}

impl ShadowMaps {
    fn new(device: &wgpu::Device, plan: &ShadowPlan) -> Self {
        let textures = [0, 1].map(|i| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(&format!("cloud shadow map {i}")),
                size: wgpu::Extent3d {
                    width: plan.size,
                    height: plan.size,
                    depth_or_array_layers: plan.cascades,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                // COPY_SRC is for the tests' read-back of the map.
                usage: wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        });
        let view = |t: &wgpu::Texture| {
            t.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            })
        };
        Self {
            size: plan.size,
            cascades: plan.cascades,
            views: [view(&textures[0]), view(&textures[1])],
            textures,
        }
    }
}

/// The two bindings that the lit image's kernels have for the shadow map: the uniform (28) and the
/// map (29, one layer a cascade). Added to the layouts of `shade_pass` and `gi_trace`.
pub(crate) fn shadow_layout_entries() -> [wgpu::BindGroupLayoutEntry; 2] {
    [
        uni(28),
        layout_entry(
            29,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
        ),
    ]
}

/// What the lit image binds when there is no map: a uniform of zeros, whose flag says there is
/// nothing to read (a place is lit), and a texel to bind.
pub(crate) fn unshadowed(device: &wgpu::Device) -> (wgpu::Buffer, wgpu::TextureView) {
    let uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("no cloud shadow"),
        size: size_of::<ShadowUniform>() as u64,
        usage: wgpu::BufferUsages::UNIFORM,
        mapped_at_creation: false,
    });
    let view = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("no cloud shadow map"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
    (uniform, view)
}

impl Clouds {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("clouds"),
            source: wgpu::ShaderSource::Wgsl(shaders::CLOUDS.into()),
        });
        let rgba16 = wgpu::TextureFormat::Rgba16Float;
        let rg32 = wgpu::TextureFormat::Rg32Float;
        let with_atmosphere = |mut entries: Vec<wgpu::BindGroupLayoutEntry>| {
            entries.extend(AtmosphereTables::layout_entries());
            entries
        };
        let sampler_entry = layout_entry(
            22,
            wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        );
        let counters_entry = layout_entry(
            26,
            buffer_binding(wgpu::BufferBindingType::Storage { read_only: false }),
        );
        let noise_kernel = Kernel::new(
            device,
            &module,
            "noise_init",
            &[store(
                30,
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureViewDimension::D3,
            )],
        );
        let march_kernel = Kernel::new(
            device,
            &module,
            "march_pass",
            &with_atmosphere(vec![
                uni(0),
                uni(2),
                uni(24),
                uint2(5),
                store2(6, rgba16),
                store2(7, rg32),
                tex3(21),
                sampler_entry,
                counters_entry,
                tex2f(31),
                tex3(34),
            ]),
        );
        // The shadow map's fill reads no image: the density and the layers. The sky pass marches
        // the clouds in each direction of the table and writes the table the views read, so it has
        // no read of that table (the atmosphere's 15) and has the clear copy.
        let shadow_kernel = Kernel::new(
            device,
            &module,
            "shadow_fill",
            &[
                uni(2),
                uni(24),
                tex3(21),
                sampler_entry,
                counters_entry,
                tex3(34),
                store(
                    33,
                    wgpu::TextureFormat::Rgba32Float,
                    wgpu::TextureViewDimension::D2Array,
                ),
            ],
        );
        let sky_entries: Vec<wgpu::BindGroupLayoutEntry> = [
            // The frame: `hazed` (which the march names for its per-step transmittance, an
            // extra the sky pass never turns on) reads whether there is an atmosphere.
            uni(2),
            uni(24),
            tex3(21),
            sampler_entry,
            counters_entry,
            tex2f(31),
            store2(32, rgba16),
            tex3(34),
        ]
        .into_iter()
        .chain(
            AtmosphereTables::layout_entries()
                .into_iter()
                .filter(|e| e.binding != 15 && e.binding != MIRROR_SKY_BINDING),
        )
        .collect();
        let sky_kernel = Kernel::new(device, &module, "sky_clouds_pass", &sky_entries);
        let mirror_kernel = Kernel::new(device, &module, "sky_mirror_pass", &sky_entries);
        // The density cache's fill (#337): the density function at the cells of the generation being
        // built. It reads the noise and the uniform, and writes the grid.
        let cache_kernel = Kernel::new(
            device,
            &module,
            "cache_fill",
            &[
                uni(24),
                tex3(21),
                sampler_entry,
                store(
                    35,
                    wgpu::TextureFormat::Rgba16Float,
                    wgpu::TextureViewDimension::D3,
                ),
            ],
        );
        let no_cache = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("no cloud density cache"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        let resolve_kernel = Kernel::new(
            device,
            &module,
            "resolve_pass",
            &[
                uni(0),
                uni(24),
                tex2(8),
                tex2(9),
                store2(10, rgba16),
                store2(18, rg32),
                tex2(19),
                tex2(20),
                counters_entry,
            ],
        );
        let composite_kernel = Kernel::new(
            device,
            &module,
            "composite_pass",
            &[
                store2(1, rgba16),
                uni(24),
                uint2(5),
                tex2(25),
                tex2(8),
                tex2(9),
            ],
        );
        let copy_kernel = Kernel::new(
            device,
            &module,
            "copy_pass",
            &[store2(1, rgba16), uni(24), tex2(27)],
        );
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("clouds"),
            size: size_of::<CloudUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("clouds"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let counters = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cloud counters"),
            size: (COUNTER_WORDS * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            noise_kernel,
            march_kernel,
            resolve_kernel,
            composite_kernel,
            copy_kernel,
            shadow_kernel,
            sky_kernel,
            mirror_kernel,
            uniform,
            sampler,
            counters,
            shadow_uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("cloud shadow"),
                size: size_of::<ShadowUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            schedule: FillSchedule::new(),
            maps: None,
            live: None,
            fill_ms: None,
            fill_frames: None,
            last_fill: None,
            sky_clouded: false,
            test_edge: None,
            cache_kernel,
            cache_schedule: cloud_cache::FillSchedule::new(),
            cache_maps: None,
            no_cache,
            cache_live: None,
            cache_fill_ms: None,
            cache_fill_frames: None,
            last_cache: None,
            march_group: None,
            noise: None,
            sized: None,
            groups: None,
            which: 0,
            history_stops: 0,
            frame: 0,
            whole_generations: false,
            prev: None,
            last: None,
            last_time: None,
            cache_times: [(0.0, 0.0); 2],
        }
    }

    /// Starts the cloud's own history over (a new regime, a jump of the camera).
    pub fn reset_history(&mut self) {
        self.prev = None;
    }

    /// The light jumped (#509): the history and the shadow map are of the old light. The next
    /// frame fills the map whole, and reads it, rather than shading by the old light's shadows
    /// until a generation of the new one is filled. (The density cache holds no light.)
    pub fn light_jumped(&mut self) {
        self.reset_history();
        self.schedule.reset_whole();
    }

    /// Starts every frame-to-frame state of the pass over, so that the next frame depends on its own
    /// Weather, camera and light and on no frame before it: the frame counter (the Bayer block's
    /// phase and the jitter), the history, the measured fills and the shadow map's and the density
    /// cache's generations, which the next frame fills whole (and reads in itself) in place of
    /// over `fill_frames` frames. The offline renders and the look-dev pictures call it for every view.
    pub fn reset(&mut self) {
        self.frame = 0;
        self.which = 0;
        self.reset_history();
        self.last = None;
        self.last_time = None;
        self.live = None;
        self.cache_live = None;
        self.cache_times = [(0.0, 0.0); 2];
        self.fill_ms = None;
        self.fill_frames = None;
        self.last_fill = None;
        self.cache_fill_ms = None;
        self.cache_fill_frames = None;
        self.last_cache = None;
        self.whole_generations = true;
    }

    /// Frees the GPU memory of the pass (the noise, the history and the images) and forgets the
    /// history: what the Weather going back to clear does. The kernels stay, so that turning the
    /// clouds on again does not build the pipelines again; the next frame makes the rest.
    pub fn release(&mut self) {
        self.noise = None;
        self.sized = None;
        self.groups = None;
        self.prev = None;
        self.last = None;
        self.last_time = None;
        self.which = 0;
        self.whole_generations = false;
        self.schedule.reset();
        self.maps = None;
        self.live = None;
        self.fill_ms = None;
        self.fill_frames = None;
        self.last_fill = None;
        self.cache_schedule.reset();
        self.cache_maps = None;
        self.cache_live = None;
        self.cache_fill_ms = None;
        self.cache_fill_frames = None;
        self.last_cache = None;
        self.march_group = None;
    }

    /// The tileable noise, made now in a submission of its own, once: it is the pass's, and not the
    /// frame's, so that a frame whose encoder is dropped (or that is never submitted) cannot leave
    /// the pass believing that the noise exists. The submission goes before the frame's commands.
    fn noise_view(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> &wgpu::TextureView {
        if self.noise.is_none() {
            let view = device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("cloud noise"),
                    size: wgpu::Extent3d {
                        width: NOISE_SIZE,
                        height: NOISE_SIZE,
                        depth_or_array_layers: NOISE_SIZE,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D3,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::STORAGE_BINDING
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default());
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cloud noise"),
                layout: &self.noise_kernel.layout,
                entries: &[view_entry(30, &view)],
            });
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("cloud noise"),
            });
            {
                // untimed: once, in a submission of its own
                let descriptor = wgpu::ComputePassDescriptor {
                    label: Some("cloud_noise"),
                    timestamp_writes: None,
                };
                let mut pass = encoder.begin_compute_pass(&descriptor); // untimed
                pass.set_pipeline(&self.noise_kernel.pipeline);
                pass.set_bind_group(1, &group, &[]);
                let g = NOISE_SIZE.div_ceil(4);
                pass.dispatch_workgroups(g, g, g);
            }
            queue.submit([encoder.finish()]);
            self.noise = Some(view);
            // The bind groups hold the old noise (there was none).
            self.groups = None;
        }
        self.noise.as_ref().expect("made above")
    }

    /// The frame's work that comes **before** the lit image is drawn, for a frame of `view` under
    /// Where in which buffer the march reads the sun at the falls' mist from: after
    /// [`Clouds::prepare`] of the frame, what is copied there is what it reads.
    pub(crate) fn mist_sun_target(&self) -> (&wgpu::Buffer, u64) {
        let at = std::mem::offset_of!(CloudUniform, fall_sun);
        (&self.uniform, at as u64)
    }

    /// `weather` at `tier`, with `falls` the feet of the falls near the camera (in metres from the
    /// Planet's centre) that the mist sits at. `weather` none is the mist-only pass of a clear sky
    /// with a fall near (#371): no cloud layers, no shadow map and no density cache, only the
    /// mist in the cloud march and the clear sky table. The uniform, the noise, the images, then
    /// two timed passes. `cloud_shadow`
    /// fills the next rows of the shadow map's generation being filled (see [`FillSchedule`]), and
    /// `cloud_sky` composites the clouds over black into the sun-free sky table that the views read
    /// and makes its sampling distribution again. After this, [`Clouds::shadow_binding`] says what
    /// the lit image reads, and [`Clouds::encode`] draws the clouds over it.
    ///
    /// The uniform is written now, so the frame must be submitted before the next is encoded.
    /// `adapt` lets the frames a generation is spread over follow the measured time of the fill
    /// (the tier is the machine's, not a test's pin). `frame_buffer` and `camera_buffer` are the
    /// tracer's.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        view: &CloudView,
        weather: Option<&WeatherOverride>,
        falls: &[([f32; 3], [f32; 3])],
        water_time: f32,
        tier: &CloudTier,
        count: bool,
        adapt: bool,
        atmosphere: &AtmosphereTables,
        camera_buffer: &wgpu::Buffer,
        frame_buffer: &wgpu::Buffer,
        gbuffer: &Plane,
        lit_hdr: &Plane,
        // The stops of pre-exposure of this frame's half-float images (#488).
        pre_exposure: u32,
    ) {
        let full = view.internal;
        let block = tier.march_block();
        let low = (full.0.div_ceil(block), full.1.div_ceil(block));
        if self
            .sized
            .as_ref()
            .is_none_or(|z| z.block != block || z.low != low || z.full != full)
        {
            let plane = |label: &str, size, format| Plane::new(device, label, size, format);
            let rgba16 = wgpu::TextureFormat::Rgba16Float;
            let rg32 = wgpu::TextureFormat::Rg32Float;
            let id = self.sized.as_ref().map_or(0, |z| z.id + 1);
            self.sized = Some(Targets {
                block,
                low,
                full,
                cur: plane("cloud march", low, rgba16),
                cur_aux: plane("cloud march depth", low, rg32),
                hist: [0, 1].map(|i| plane(&format!("cloud history {i}"), low, rgba16)),
                hist_aux: [0, 1].map(|i| plane(&format!("cloud history depth {i}"), low, rg32)),
                out: plane("cloud composite", full, rgba16),
                id,
            });
            self.prev = None;
        }
        // A regime, a cover or a wind that changes, or a jump of the Weather's time, is another sky:
        // the history of the old one is not carried into it, nor the shadows and the density cache of
        // its clouds (they are read for the frames a generation takes, and would show the old sky
        // until then). (A size of the march that changes
        // makes the images again, which starts the history over; the octaves, the extras and the
        // cache's levels are the same clouds lit differently, and the history goes on.)
        // Under a clear sky with a fall near (`weather` none, #371) the pass draws only the mist:
        // no layers, no shadow map and no density cache, and the time that moves it is the water
        // time, so a scrub of that starts its history over too.
        let none_layer = ([0.0f32; 4], [0.0f32; 4]);
        let (lay, count_layers, wind, time_s, weather_key) = match weather {
            Some(w) => {
                let (lay, count) = layers(w.regime, w.cover);
                (lay, count, w.wind, w.time_s, Some(WeatherKey::of(w)))
            }
            None => (
                [none_layer, none_layer],
                0,
                [0.0; 3],
                f64::from(water_time),
                None,
            ),
        };
        let jumped = self
            .last_time
            .is_some_and(|t| (time_s - t).abs() > TIME_JUMP_S);
        self.last_time = Some(time_s);
        if self.last != Some(weather_key) || jumped {
            self.last = Some(weather_key);
            self.prev = None;
            self.schedule.reset();
            self.live = None;
            self.cache_schedule.reset();
            self.cache_live = None;
        }
        if std::mem::take(&mut self.whole_generations) {
            self.schedule.reset_whole();
            self.cache_schedule.reset_whole();
        }
        let mist_only = weather.is_none();
        let had_prev = self.prev.is_some();
        let now = basis(&view.camera);
        let prev = self.prev.unwrap_or(now);
        let flags = u32::from(count) | (u32::from(had_prev) << 1);

        // The shadow map: the plan (the tier's, with the frames a generation takes following the
        // measured fill), the rows of this frame and the generation that is read.
        let plan = if mist_only {
            None
        } else {
            tier.shadow.map(|plan| self.adapted(plan, adapt))
        };
        let camera_m = view
            .camera
            .position
            .map(|v| v / brick_store::VOXELS_PER_METRE);
        let light = view.key_dir.map(f64::from);
        let step = plan.map(|plan| self.schedule.step(plan, camera_m, light));
        if step.is_none() {
            self.schedule.reset();
        }
        if let Some(plan) = &plan
            && self
                .maps
                .as_ref()
                .is_none_or(|m| (m.size, m.cascades) != (plan.size, plan.cascades))
        {
            self.maps = Some(ShadowMaps::new(device, plan));
        }
        if plan.is_none() {
            self.maps = None;
        }
        self.live = step.as_ref().and_then(|s| s.live).map(|(_, slot)| slot);
        let camera_f32 = camera_m.map(|v| v as f32);
        let shadow_uniform = match step.as_ref().and_then(|s| s.live) {
            Some((geometry, _)) => {
                ShadowUniform::new(&geometry, camera_f32, view.planet_radius_m as f32)
            }
            None => ShadowUniform::zeroed(),
        };
        queue.write_buffer(&self.shadow_uniform, 0, bytemuck::bytes_of(&shadow_uniform));
        let (building, rows) = match (&step, &plan) {
            (Some(s), Some(_)) => (s.building, s.rows.clone()),
            _ => (Geometry::new(&ShadowPlan::FLOOR, camera_m, light), 0..0),
        };
        let mut sm_casc = [[0.0; 4]; MAX_CASCADES];
        for (k, c) in sm_casc
            .iter_mut()
            .enumerate()
            .take(building.cascades as usize)
        {
            *c = [
                building.centres[k][0],
                building.centres[k][1],
                building.halves[k],
                0.0,
            ];
        }
        let edge_flag = u32::from(self.test_edge.is_some()) << 16;

        // The density cache: the plan (the tier's levels, with the frames a generation takes
        // following the measured fill), the slabs of this frame and the generation that is read.
        let radius_m = view.planet_radius_m;
        let cache_plan = if mist_only {
            None
        } else {
            CachePlan::of(tier.cache_levels).map(|plan| self.cache_adapted(plan, adapt))
        };
        let heights = layer_heights(&lay, count_layers);
        let cache_step =
            cache_plan.map(|plan| self.cache_schedule.step(plan, camera_m, radius_m, heights));
        if cache_step.is_none() {
            self.cache_schedule.reset();
        }
        match &cache_plan {
            Some(plan)
                if self
                    .cache_maps
                    .as_ref()
                    .is_none_or(|m| m.levels != plan.levels) =>
            {
                self.cache_maps = Some(CacheMaps::new(device, plan));
            }
            None => self.cache_maps = None,
            Some(_) => {}
        }
        if let Some(s) = cache_step.as_ref().filter(|s| !s.slabs.is_empty()) {
            let times = &mut self.cache_times[s.build_slot];
            if s.slabs.start == 0 {
                times.0 = time_s;
            }
            times.1 = time_s;
        }
        let cache_live = cache_step.as_ref().and_then(|s| s.live);
        self.cache_live = cache_live.map(|(_, slot)| slot);
        // The clouds drift past a generation filled earlier: the density at `p` now is what the
        // generation holds at `p` moved by the drift since (`ext_at` reads the field at `p + wind *
        // time`), at the mean time of its fill. The shift is zero in a still sky and on the floor.
        let cache_shift = cache_live.map_or([0.0; 4], |(_, slot)| {
            drift_since(wind, time_s, self.cache_times[slot])
        });
        let (cb, cb_slabs) = match (&cache_step, &cache_plan) {
            (Some(s), Some(_)) => (s.building, s.slabs.clone()),
            _ => (cloud_cache::Geometry::new(1, camera_m, radius_m, 0.0), 0..0),
        };
        let cl = cache_live.map(|(g, _)| g);
        let pack = |g: &cloud_cache::Geometry| {
            (
                f4(g.up, 0.0),
                f4(g.east, 0.0),
                f4(g.north, 0.0),
                f4(g.floors, 0.0),
            )
        };
        let (cl_up, cl_east, cl_north, cl_floor) = cl.as_ref().map_or_else(Default::default, pack);
        let (cb_up, cb_east, cb_north, cb_floor) = pack(&cb);

        let mut fall_array = [[0.0f32; 4]; brick_store::MAX_FALLS];
        let fall_count = falls.len().min(brick_store::MAX_FALLS);
        let mut size_array = [[0.0f32; 4]; brick_store::MAX_FALLS];
        let slots = fall_array.iter_mut().zip(&mut size_array);
        for ((slot, size), (at, spread)) in slots.zip(falls.iter().take(fall_count)) {
            *slot = [at[0], at[1], at[2], 1.0];
            *size = [spread[0], spread[1], spread[2], 0.0];
        }
        let uniform = CloudUniform {
            cam: [now.cam[0], now.cam[1], now.cam[2], time_s as f32],
            key_dir: f4(view.key_dir, view.planet_radius_m as f32),
            key_rad: f4(view.key_radiance, f32::from(view.key_is_moon)),
            sizes: [low.0, low.1, full.0, full.1],
            cfg: [
                tier.octaves.clamp(1, 4),
                count_layers,
                flags,
                fall_count as u32,
            ],
            run: [
                self.frame,
                block,
                tier.light_steps.clamp(1, 8),
                tier.near_steps.max(6),
            ],
            march: [
                0.016,
                5000.0,
                crate::cloud_control::light_reuse_for(tier),
                // What the history, stored at the last frame's pre-exposure, is multiplied by to
                // be at this one's.
                crate::camera_exposure::pre_exposure_scale(pre_exposure)
                    / crate::camera_exposure::pre_exposure_scale(self.history_stops),
            ],
            layer0: lay[0].0,
            layer0b: lay[0].1,
            layer1: lay[1].0,
            layer1b: lay[1].1,
            wind: f4(
                wind,
                crate::camera_exposure::pre_exposure_scale(pre_exposure).recip(),
            ),
            prev_cam: prev.cam,
            prev_right: prev.right,
            prev_up: prev.up,
            prev_fwd: prev.fwd,
            sm_light: f4(
                building.light,
                self.test_edge.map_or(0.0, |(edge, _)| {
                    // The edge is `edge` metres along the plane's right axis from the camera.
                    let right = building.right.map(f64::from);
                    (dot(camera_m, right) + f64::from(edge)) as f32
                }),
            ),
            sm_right: f4(building.right, 0.0),
            sm_up: f4(building.up, 0.0),
            sm_casc,
            sm_fill: [
                rows.start,
                rows.end - rows.start,
                building.size,
                building.cascades | edge_flag | u32::from(count_layers == 0) << 17,
            ],
            cache: [
                cl.map_or(0, |g| g.levels),
                cloud_cache::SIZE_XY,
                cloud_cache::SIZE_Z,
                tier.extras.bits(),
            ],
            cl_up,
            cl_east,
            cl_north,
            cl_floor,
            cb_up,
            cb_east,
            cb_north,
            cb_floor,
            cb_fill: [cb_slabs.start, cb_slabs.end - cb_slabs.start, cb.levels, 0],
            cl_shift: cache_shift,
            falls: fall_array,
            fall_sizes: size_array,
            fall_sun: [[1.0; 4]; brick_store::MAX_FALLS],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        self.prev = Some(now);
        self.history_stops = pre_exposure;
        if count {
            encoder.clear_buffer(&self.counters, 0, None);
        }
        self.noise_view(device, queue);
        let z = self.sized.as_ref().expect("sized above");
        let key = GroupKey {
            camera: camera_buffer.clone(),
            frame: frame_buffer.clone(),
            gbuffer: gbuffer.texture.clone(),
            lit_hdr: lit_hdr.texture.clone(),
            targets: z.id,
        };
        if self.groups.as_ref().is_none_or(|g| g.key != key) {
            self.groups = Some(self.make_groups(device, key, camera_buffer, gbuffer, lit_hdr));
        }
        let noise = self.noise.as_ref().expect("made above");
        let sampler = wgpu::BindGroupEntry {
            binding: 22,
            resource: wgpu::BindingResource::Sampler(&self.sampler),
        };
        let (clear, _) = atmosphere.sky_tables();
        // The generation of the density cache that the marches read, or a texel to bind: the
        // function is read where there is none.
        let cache_view = match (&self.cache_maps, self.cache_live) {
            (Some(maps), Some(slot)) => &maps.views[slot],
            _ => &self.no_cache,
        };
        self.march_group = Some(self.make_march_group(
            device,
            atmosphere,
            camera_buffer,
            frame_buffer,
            gbuffer,
            cache_view,
        ));

        // The slabs of the density cache's next generation.
        if let (Some(step), Some(maps)) = (&cache_step, &self.cache_maps)
            && !step.slabs.is_empty()
        {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cloud cache fill"),
                layout: &self.cache_kernel.layout,
                entries: &[
                    buffer_entry(24, &self.uniform),
                    view_entry(21, noise),
                    sampler.clone(),
                    view_entry(35, &maps.views[step.build_slot]),
                ],
            });
            let mut pass = profiler.compute_pass(encoder, "cloud_cache");
            pass.set_pipeline(&self.cache_kernel.pipeline);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups(
                cloud_cache::SIZE_XY.div_ceil(8),
                cloud_cache::SIZE_XY.div_ceil(8),
                step.slabs.end - step.slabs.start,
            );
        }
        self.last_cache = cache_plan.map(|plan| CacheStats {
            plan,
            slabs: cb_slabs.end - cb_slabs.start,
            total_slabs: plan.total_slabs(),
            bytes: plan.bytes(),
            live: cache_live.is_some(),
        });

        // The rows of the map's next generation.
        if let (Some(step), Some(maps)) = (&step, &self.maps)
            && !rows.is_empty()
        {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cloud shadow fill"),
                layout: &self.shadow_kernel.layout,
                entries: &[
                    buffer_entry(2, frame_buffer),
                    buffer_entry(24, &self.uniform),
                    view_entry(21, noise),
                    sampler.clone(),
                    buffer_entry(26, &self.counters),
                    view_entry(34, cache_view),
                    view_entry(33, &maps.views[step.build_slot]),
                ],
            });
            let mut pass = profiler.compute_pass(encoder, "cloud_shadow");
            pass.set_pipeline(&self.shadow_kernel.pipeline);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups(
                building.size.div_ceil(8),
                (rows.end - rows.start).div_ceil(8),
                1,
            );
        }
        // The clouds over black in the sky table.
        self.sky_pass(
            device,
            profiler,
            encoder,
            atmosphere,
            noise,
            clear,
            cache_view,
            frame_buffer,
            true,
        );
        // The sky table has clouds in it only when there were layers; the mist-only pass wrote the
        // clear table as it is (the flag in `sm_fill`).
        self.sky_clouded = count_layers > 0;

        if let Some(plan) = plan {
            self.last_fill = Some(ShadowStats {
                plan,
                rows: rows.end - rows.start,
                total_rows: plan.total_rows(),
                bytes: plan.bytes(),
                live: self.live.is_some(),
            });
        } else {
            self.last_fill = None;
        }
    }

    /// The plan with the frames a generation takes following the measured time of the fill (a
    /// running mean of the last frames' `cloud_shadow` pass, over the share of the generation it
    /// filled), if `adapt`. The frames change only when the measure asks for two more or fewer, so
    /// that a time that wobbles does not.
    fn adapted(&mut self, plan: ShadowPlan, adapt: bool) -> ShadowPlan {
        if !adapt {
            self.fill_frames = Some(plan.fill_frames);
            return plan;
        }
        let want = self
            .fill_ms
            .map_or(plan.fill_frames, |ms| plan.with_measured(ms).fill_frames);
        let held = self.fill_frames.unwrap_or(plan.fill_frames);
        let frames = if held.abs_diff(want) >= 2 || self.fill_frames.is_none() {
            want
        } else {
            held
        };
        self.fill_frames = Some(frames);
        ShadowPlan {
            fill_frames: frames,
            ..plan
        }
    }

    /// The cache's plan with the frames a generation takes following the measured time of its fill,
    /// as [`Clouds::adapted`] does the shadow map's.
    fn cache_adapted(&mut self, plan: CachePlan, adapt: bool) -> CachePlan {
        if !adapt {
            self.cache_fill_frames = Some(plan.fill_frames);
            return plan;
        }
        let want = self
            .cache_fill_ms
            .map_or(plan.fill_frames, |ms| plan.with_measured(ms).fill_frames);
        let held = self.cache_fill_frames.unwrap_or(plan.fill_frames);
        let frames = if held.abs_diff(want) >= 2 || self.cache_fill_frames.is_none() {
            want
        } else {
            held
        };
        self.cache_fill_frames = Some(frames);
        CachePlan {
            fill_frames: frames,
            ..plan
        }
    }

    /// Takes in the time that the last frame's cache fill took on the GPU, in milliseconds, for the
    /// slabs that frame filled, which this scales to a whole generation.
    pub fn note_cache_ms(&mut self, ms: f64) {
        let Some(last) = &self.last_cache else { return };
        if last.slabs == 0 || !ms.is_finite() || ms < 0.0 {
            return;
        }
        let full = ms * f64::from(last.total_slabs) / f64::from(last.slabs);
        self.cache_fill_ms = Some(
            self.cache_fill_ms
                .map_or(full, |mean| mean * 0.8 + full * 0.2),
        );
    }

    /// The density cache of the last frame: its plan, slabs and memory (none if the tier has none).
    pub fn cache_stats(&self) -> Option<CacheStats> {
        self.last_cache
    }

    /// The generation of the density cache that the marches read, for tests: each level's cells as
    /// the extinction a metre (the first of the four halves), levels coarse first, then layers,
    /// rows and columns. `None` while there is none.
    pub fn read_cache(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Vec<f32>> {
        let slot = self.cache_live?;
        let maps = self.cache_maps.as_ref()?;
        let (w, depth) = (cloud_cache::SIZE_XY, maps.levels * cloud_cache::SIZE_Z);
        let row = (w * 8).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let staging =
            crate::staging_buffer(device, u64::from(row) * u64::from(w) * u64::from(depth));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            maps.textures[slot].as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(w),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: w,
                depth_or_array_layers: depth,
            },
        );
        let bytes = crate::finish_and_read(
            device,
            queue,
            encoder,
            &staging,
            u64::from(row) * u64::from(w) * u64::from(depth),
        );
        let half = |b: &[u8]| crate::offscreen::half_to_f32(u16::from_le_bytes([b[0], b[1]]));
        Some(
            bytes
                .chunks(row as usize)
                .flat_map(|r| {
                    r[..(w * 8) as usize]
                        .chunks(8)
                        .map(half)
                        .collect::<Vec<f32>>()
                })
                .collect(),
        )
    }

    /// Takes in the time that the last frame's fill took on the GPU, in milliseconds: it is for the
    /// rows that frame filled, which this scales to the whole generation. The tracer reads it from
    /// the profiler before it encodes a frame.
    pub fn note_fill_ms(&mut self, ms: f64) {
        let Some(last) = &self.last_fill else { return };
        if last.rows == 0 || !ms.is_finite() || ms < 0.0 {
            return;
        }
        let full = ms * f64::from(last.total_rows) / f64::from(last.rows);
        self.fill_ms = Some(self.fill_ms.map_or(full, |mean| mean * 0.8 + full * 0.2));
    }

    /// The sky pass: the table the views read, from the clear one (as it is when the uniform's flag
    /// says there are no clouds). Then the sky's sampling distribution of the result. With clouds in
    /// it (`clouded`), the water's mirror table too, if the tier has one (#487).
    #[allow(clippy::too_many_arguments)]
    fn sky_pass(
        &self,
        device: &wgpu::Device,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        atmosphere: &AtmosphereTables,
        noise: &wgpu::TextureView,
        clear: &wgpu::TextureView,
        cache: &wgpu::TextureView,
        frame_buffer: &wgpu::Buffer,
        clouded: bool,
    ) {
        let (_, live_table) = atmosphere.sky_tables();
        let entries: Vec<wgpu::BindGroupEntry<'_>> = [
            buffer_entry(2, frame_buffer),
            buffer_entry(24, &self.uniform),
            view_entry(21, noise),
            wgpu::BindGroupEntry {
                binding: 22,
                resource: wgpu::BindingResource::Sampler(&self.sampler),
            },
            buffer_entry(26, &self.counters),
            view_entry(31, clear),
            view_entry(32, live_table),
            view_entry(34, cache),
        ]
        .into_iter()
        .chain(
            atmosphere
                .entries()
                .into_iter()
                .filter(|e| e.binding != 15 && e.binding != MIRROR_SKY_BINDING),
        )
        .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud sky"),
            layout: &self.sky_kernel.layout,
            entries: &entries,
        });
        let mut pass = profiler.compute_pass(encoder, "cloud_sky");
        pass.set_pipeline(&self.sky_kernel.pipeline);
        pass.set_bind_group(1, &group, &[]);
        pass.dispatch_workgroups(
            crate::atmosphere::GROUND_SKY_SIZE.0.div_ceil(8),
            crate::atmosphere::GROUND_SKY_SIZE.1.div_ceil(8),
            1,
        );
        if clouded && let Some((mirror, size)) = atmosphere.mirror_table() {
            // The same bindings, with the mirror table where the views' table is written.
            let entries: Vec<wgpu::BindGroupEntry<'_>> = entries
                .into_iter()
                .map(|e| {
                    if e.binding == 32 {
                        view_entry(32, mirror)
                    } else {
                        e
                    }
                })
                .collect();
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cloud sky mirror"),
                layout: &self.mirror_kernel.layout,
                entries: &entries,
            });
            pass.set_pipeline(&self.mirror_kernel.pipeline);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
            atmosphere.set_mirror_live(true);
        }
        atmosphere.encode_cdf(device, &mut pass);
    }

    /// Puts the sun-free sky table back as the atmosphere made it, if the clouds were in it: for a
    /// frame that draws none (the Reference's, a clear Weather). The noise is not needed; the
    /// pass writes the clear table as it is.
    pub fn restore_sky(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        atmosphere: &AtmosphereTables,
        frame_buffer: &wgpu::Buffer,
    ) {
        if !self.sky_clouded {
            return;
        }
        self.sky_clouded = false;
        let mut uniform = CloudUniform::zeroed();
        uniform.sm_fill[3] = 1 << 17;
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        // The pass reads no noise, but its layout has one: a texel to bind. (It writes the clear
        // table as it is, pre-exposed already.)
        let noise = self.blank_noise(device);
        let (clear, _) = atmosphere.sky_tables();
        self.sky_pass(
            device,
            profiler,
            encoder,
            atmosphere,
            &noise,
            clear,
            &self.no_cache,
            frame_buffer,
            false,
        );
    }

    /// A 1-texel stand-in for the noise, for the pass that does not read it.
    fn blank_noise(&self, device: &wgpu::Device) -> wgpu::TextureView {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("cloud noise, none"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default())
    }

    /// What the lit image reads of the shadow map this frame: the uniform and the generation that
    /// is filled. `None` when there is none yet (the first generation is still being filled) or no
    /// map: a place is lit, as it was before there were clouds.
    pub(crate) fn shadow_binding(&self) -> Option<(&wgpu::Buffer, &wgpu::TextureView)> {
        let slot = self.live?;
        let maps = self.maps.as_ref()?;
        Some((&self.shadow_uniform, &maps.views[slot]))
    }

    /// The generation of the shadow map that the lit image reads, for tests: each cascade's texels
    /// as (front, mean extinction, maximum optical depth, 1 where there is a cloud), rows from the
    /// first. `None` while there is none.
    pub fn read_shadow_map(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Option<Vec<Vec<[f32; 4]>>> {
        let slot = self.live?;
        let maps = self.maps.as_ref()?;
        let texture = &maps.textures[slot];
        let row = (maps.size * 16).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let layer_bytes = u64::from(row) * u64::from(maps.size);
        let staging = crate::staging_buffer(device, layer_bytes * u64::from(maps.cascades));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(maps.size),
                },
            },
            wgpu::Extent3d {
                width: maps.size,
                height: maps.size,
                depth_or_array_layers: maps.cascades,
            },
        );
        let bytes = crate::finish_and_read(
            device,
            queue,
            encoder,
            &staging,
            layer_bytes * u64::from(maps.cascades),
        );
        Some(
            (0..maps.cascades as usize)
                .map(|c| {
                    let layer = &bytes[c * layer_bytes as usize..(c + 1) * layer_bytes as usize];
                    layer
                        .chunks(row as usize)
                        .flat_map(|r| {
                            r[..(maps.size * 16) as usize]
                                .chunks(16)
                                .map(|t| {
                                    std::array::from_fn(|i| {
                                        f32::from_le_bytes(t[i * 4..i * 4 + 4].try_into().unwrap())
                                    })
                                })
                                .collect::<Vec<[f32; 4]>>()
                        })
                        .collect()
                })
                .collect(),
        )
    }

    /// The shadow map of the last frame: its plan, what it filled and the GPU memory it holds.
    pub fn shadow_stats(&self) -> Option<ShadowStats> {
        self.last_fill
    }

    /// Has the fill draw a hard edge at `edge_m` metres along the plane's right axis from the camera
    /// in place of the clouds (thick cloud on the far side of it), for tests of the denoiser's edge. `None` is the
    /// clouds.
    ///
    /// The map covers `half_m` metres either side of the camera (a patch of floor is a few metres
    /// across, and the game's texel is a hundred), so that the edge is as sharp as the picture.
    pub fn set_test_edge(&mut self, edge: Option<(f32, f32)>) {
        if self.test_edge != edge {
            self.test_edge = edge;
            self.schedule
                .set_halves(edge.map(|(_, half)| [half; MAX_CASCADES]));
            self.schedule.reset();
            self.live = None;
        }
    }

    /// Draws the clouds over the lit image `lit_hdr` after it is drawn: the march, the history's
    /// resolve, the composite and the copy of its result back over the lit image, the one timed
    /// pass `clouds`. It follows [`Clouds::prepare`] of the same frame.
    pub fn encode(&mut self, profiler: &mut Profiler, encoder: &mut wgpu::CommandEncoder) {
        let Some(z) = self.sized.as_ref() else { return };
        let Some(groups) = self.groups.as_ref() else {
            return;
        };
        let Some(march) = self.march_group.as_ref() else {
            return;
        };
        let (low, full) = (z.low, z.full);
        // The history: read the one the last frame wrote, write the other.
        let (hist_in, hist_out) = (self.which, 1 - self.which);
        {
            let mut pass = profiler.compute_pass(encoder, "clouds");
            pass.set_pipeline(&self.march_kernel.pipeline);
            pass.set_bind_group(1, march, &[]);
            pass.dispatch_workgroups(low.0.div_ceil(8), low.1.div_ceil(8), 1);
            pass.set_pipeline(&self.resolve_kernel.pipeline);
            pass.set_bind_group(1, &groups.resolve[hist_in], &[]);
            pass.dispatch_workgroups(low.0.div_ceil(8), low.1.div_ceil(8), 1);
            pass.set_pipeline(&self.composite_kernel.pipeline);
            pass.set_bind_group(1, &groups.composite[hist_out], &[]);
            pass.dispatch_workgroups(full.0.div_ceil(8), full.1.div_ceil(8), 1);
            // The result goes back over the lit image, which `post` reads: a kernel's copy, so that
            // it is inside the timed pass (a `copy_texture_to_texture` would be outside it).
            pass.set_pipeline(&self.copy_kernel.pipeline);
            pass.set_bind_group(1, &groups.copy, &[]);
            pass.dispatch_workgroups(full.0.div_ceil(8), full.1.div_ceil(8), 1);
        }
        self.which = hist_out;
        self.frame = self.frame.wrapping_add(1);
    }

    /// The march's bind group, made every frame: it holds the generation of the density cache that
    /// is read (`cache`, or a texel where there is none).
    fn make_march_group(
        &self,
        device: &wgpu::Device,
        atmosphere: &AtmosphereTables,
        camera_buffer: &wgpu::Buffer,
        frame_buffer: &wgpu::Buffer,
        gbuffer: &Plane,
        cache: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let z = self.sized.as_ref().expect("sized");
        let noise = self.noise.as_ref().expect("the noise is made first");
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clouds march"),
            layout: &self.march_kernel.layout,
            entries: &[
                buffer_entry(0, camera_buffer),
                buffer_entry(2, frame_buffer),
                buffer_entry(24, &self.uniform),
                plane_entry(5, gbuffer),
                plane_entry(6, &z.cur),
                plane_entry(7, &z.cur_aux),
                view_entry(21, noise),
                wgpu::BindGroupEntry {
                    binding: 22,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                buffer_entry(26, &self.counters),
                view_entry(31, atmosphere.sky_tables().0),
                view_entry(34, cache),
            ]
            .into_iter()
            .chain(atmosphere.entries())
            .collect::<Vec<_>>(),
        })
    }

    /// The bind groups for the images of `sized` and the tracer's resources in `key`.
    #[allow(clippy::too_many_arguments)]
    fn make_groups(
        &self,
        device: &wgpu::Device,
        key: GroupKey,
        camera_buffer: &wgpu::Buffer,
        gbuffer: &Plane,
        lit_hdr: &Plane,
    ) -> Groups {
        let z = self.sized.as_ref().expect("sized");
        let resolve = [0, 1].map(|hist_in| {
            let hist_out = 1 - hist_in;
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("clouds temporal"),
                layout: &self.resolve_kernel.layout,
                entries: &[
                    buffer_entry(0, camera_buffer),
                    buffer_entry(24, &self.uniform),
                    plane_entry(8, &z.hist[hist_in]),
                    plane_entry(9, &z.hist_aux[hist_in]),
                    plane_entry(10, &z.hist[hist_out]),
                    plane_entry(18, &z.hist_aux[hist_out]),
                    plane_entry(19, &z.cur),
                    plane_entry(20, &z.cur_aux),
                    buffer_entry(26, &self.counters),
                ],
            })
        });
        let composite = [0, 1].map(|hist_out| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("clouds composite"),
                layout: &self.composite_kernel.layout,
                entries: &[
                    plane_entry(1, &z.out),
                    buffer_entry(24, &self.uniform),
                    plane_entry(5, gbuffer),
                    plane_entry(25, lit_hdr),
                    plane_entry(8, &z.hist[hist_out]),
                    plane_entry(9, &z.hist_aux[hist_out]),
                ],
            })
        });
        let copy = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clouds copy"),
            layout: &self.copy_kernel.layout,
            entries: &[
                plane_entry(1, lit_hdr),
                buffer_entry(24, &self.uniform),
                plane_entry(27, &z.out),
            ],
        });
        Groups {
            key,
            resolve,
            composite,
            copy,
        }
    }

    /// The counters of the last frame drawn with counting on.
    pub fn read_counters(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Counters {
        let encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let bytes = crate::read_buffer(
            device,
            queue,
            encoder,
            &self.counters,
            (COUNTER_WORDS * 4) as u64,
        );
        let words: &[u32] = bytemuck::cast_slice(&bytes);
        let mut raw = [0u32; COUNTER_WORDS];
        raw.copy_from_slice(&words[..COUNTER_WORDS]);
        Counters { raw }
    }

    /// Bytes of GPU memory of the shadow map: both generations of every cascade.
    pub fn shadow_bytes(&self) -> u64 {
        self.maps.as_ref().map_or(0, |m| {
            2 * u64::from(m.size)
                * u64::from(m.size)
                * u64::from(m.cascades)
                * crate::cloud_shadow::TEXEL_BYTES
        })
    }

    /// Bytes of GPU memory the clouds hold: the noise, the images, the shadow map and the density
    /// cache.
    pub fn bytes(&self) -> u64 {
        let noise = if self.noise.is_some() {
            u64::from(NOISE_SIZE).pow(3) * 4
        } else {
            0
        };
        let sized = self
            .sized
            .as_ref()
            .map_or(0, |z| march_image_bytes(z.block, z.full));
        let cache = self
            .cache_maps
            .as_ref()
            .and_then(|m| CachePlan::of(m.levels))
            .map_or(0, |plan| plan.bytes());
        noise + sized + self.shadow_bytes() + cache
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_floor_is_quarter_resolution_one_octave_no_cache_and_no_shadow_map() {
        let floor = CloudTier::FLOOR;
        assert_eq!(floor.block, 4);
        assert_eq!(floor.octaves, 1);
        assert_eq!(floor.cache_levels, 0);
        assert!(!floor.extras.any());
        assert_eq!(floor.shadow, Some(ShadowPlan::FLOOR));
    }

    #[test]
    fn the_march_scales_with_the_machine_between_a_floor_and_a_ceiling() {
        let big = machine::Profile {
            threads: 16,
            memory: 32 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        };
        // The low-end profile, and a big machine pinned to it, run the floor; a machine whose
        // profile holds ray queries off, whatever its threads, does too.
        assert_eq!(
            CloudTier::for_machine(&machine::Profile::LOW_END, true),
            CloudTier::FLOOR
        );
        assert_eq!(
            CloudTier::for_machine(&big.limited_to(machine::Profile::LOW_END), true),
            CloudTier::FLOOR
        );
        assert_eq!(
            CloudTier::for_machine(
                &machine::Profile {
                    ray_queries: false,
                    ..big
                },
                true
            ),
            CloudTier::FLOOR
        );
        // A big one with ray queries has the whole ceiling: the full resolution, three octaves, all
        // the cache's levels, the extras and the cascaded shadow maps. The controller steps down from
        // it by the measured time ([`crate::cloud_control`]).
        let ceiling = CloudTier::for_machine(&big, true);
        assert_eq!(ceiling, CloudTier::CEILING);
        assert!(ceiling.near_steps > CloudTier::FLOOR.near_steps);
        assert!(ceiling.light_steps > CloudTier::FLOOR.light_steps);
        assert!(ceiling.light_steps <= 8);
        assert_eq!(
            (ceiling.block, ceiling.octaves, ceiling.cache_levels),
            (1, 3, cloud_cache::MAX_LEVELS as u32)
        );
        assert_eq!(ceiling.extras, Extras::ALL);
        // The shadow map is the floor's 256² of one cascade on the low end and cascaded above it,
        // and the machine in between has what it can carry.
        let map = |tier: CloudTier| tier.shadow.expect("every tier has a shadow map");
        assert_eq!(map(CloudTier::FLOOR), ShadowPlan::FLOOR);
        assert_eq!(map(ceiling), ShadowPlan::CEILING);
        let mid = machine::Profile {
            threads: 8,
            memory: 16 * machine::GIB,
            ..big
        };
        let mid_map = map(CloudTier::for_machine(&mid, true));
        assert!(mid_map.cascades > ShadowPlan::FLOOR.cascades);
        assert!(mid_map.cascades < ShadowPlan::CEILING.cascades);
        assert!(mid_map.size >= ShadowPlan::FLOOR.size && mid_map.size <= ShadowPlan::CEILING.size);
        // The cache has no levels at the floor and all of them on the machine between (it has fewer
        // cascades).
        let mid_tier = CloudTier::for_machine(&mid, true);
        assert_eq!(mid_tier.cache_levels, ceiling.cache_levels);
        assert_eq!(CloudTier::FLOOR.cache_levels, 0);
        // Octaves and the cache's levels stay inside what the shader has.
        for tier in [CloudTier::FLOOR, mid_tier, ceiling] {
            assert!((1..=3).contains(&tier.octaves));
            assert!(tier.cache_levels as usize <= cloud_cache::MAX_LEVELS);
        }
    }

    #[test]
    fn an_adapter_without_ray_queries_is_at_the_floor_whatever_the_profile_allows() {
        // The profile's `ray_queries` only says they are allowed (it is true on every machine
        // that is not held off): a GTX 1650 with 16 threads allows them and has none.
        let big = machine::Profile {
            threads: 16,
            memory: 32 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        };
        assert_eq!(CloudTier::for_machine(&big, false), CloudTier::FLOOR);
        assert_eq!(CloudTier::for_machine(&big, true), CloudTier::CEILING);
    }

    #[test]
    fn the_floor_is_quarter_resolution_and_the_ceiling_the_full_internal_resolution() {
        assert_eq!(CloudTier::FLOOR.block, 4);
        assert_eq!(CloudTier::CEILING.block, 1);
        // The march is of a block of 1, 2 or 4 (the Bayer tables are of 2 x 2 and 4 x 4): no other
        // block (3, say) is drawn.
        for tier in [CloudTier::FLOOR, CloudTier::CEILING] {
            assert!(matches!(tier.march_block(), 1 | 2 | 4));
        }
        let with = |block| CloudTier {
            block,
            ..CloudTier::FLOOR
        };
        assert_eq!(
            [0, 1, 2, 3, 4, 8].map(|b| with(b).march_block()),
            [1, 1, 2, 4, 4, 4]
        );
    }

    #[test]
    fn the_extras_are_two_bits_of_the_uniform() {
        assert_eq!(Extras::NONE.bits(), 0);
        assert_eq!(Extras::ALL.bits(), 3);
        let bounce = Extras {
            ground_bounce: true,
            ..Extras::NONE
        };
        assert_eq!(bounce.bits(), 1);
        assert!(bounce.any() && !Extras::NONE.any());
        // The shader's flags are these bits.
        let shader = include_str!("shaders/clouds.wgsl");
        assert!(shader.contains("const EXTRA_BOUNCE = 1u;"));
        assert!(shader.contains("const EXTRA_AIR = 2u;"));
    }

    #[test]
    fn the_shaders_cache_levels_are_the_plans() {
        // The levels' cells in the shader are the plan's, coarse first.
        let shader = include_str!("shaders/clouds.wgsl");
        let cells = cloud_cache::CELL_M.map(|c| format!("{c:.1}")).join(", ");
        assert!(
            shader.contains(&format!("const CACHE_CELL = array<f32, 3>({cells});")),
            "CACHE_CELL is {cells}"
        );
        assert_eq!(cloud_cache::MAX_LEVELS, 3);
    }

    #[test]
    fn each_regime_has_layers_over_the_altitudes_of_the_spec() {
        for regime in Regime::ALL {
            let (lay, count) = layers(regime, regime.default_cover());
            assert!((1..=2).contains(&count));
            for (row, _) in &lay[..count as usize] {
                assert!(row[0] >= 0.0 && row[1] > row[0], "{regime:?}: {row:?}");
            }
        }
        let (cumulus, _) = layers(Regime::Cumulus, 0.4);
        assert_eq!((cumulus[0].0[0], cumulus[0].0[1]), (600.0, 1800.0));
        let (deck, count) = layers(Regime::Deck, 0.7);
        assert_eq!(
            (count, deck[0].0[0], deck[0].0[1], deck[1].0[0]),
            (2, 450.0, 1100.0, 5000.0)
        );
        let (tower, _) = layers(Regime::Tower, 0.3);
        assert_eq!(tower[0].0[1], 6500.0);
        let (sea, _) = layers(Regime::Sea, 0.8);
        assert_eq!(sea[0].0[1], 900.0);
    }

    #[test]
    fn the_regimes_have_names_that_round_trip() {
        for regime in Regime::ALL {
            assert_eq!(Regime::from_name(regime.name()), Some(regime));
        }
        assert_eq!(Regime::from_name("fog"), None);
        assert_eq!(Regime::Sea.next(), Regime::Cumulus);
    }

    #[test]
    fn a_generation_read_later_is_shifted_by_the_drift_since_the_mean_of_its_fill() {
        // Filled over 6 to 8 s at 25 m/s east and 12 north, read at 10 s: 3 s since the mean.
        let shift = drift_since([25.0, 0.0, 12.0], 10.0, (6.0, 8.0));
        assert_eq!(shift, [75.0, 0.0, 36.0, 0.0]);
        // No wind, no shift; the same moment, no shift; the time going back shifts the other way.
        assert_eq!(drift_since([0.0; 3], 99.0, (1.0, 2.0)), [0.0; 4]);
        assert_eq!(drift_since([7.0, 0.0, 3.5], 5.0, (4.0, 6.0)), [0.0; 4]);
        assert_eq!(drift_since([10.0, 0.0, 0.0], 0.0, (4.0, 6.0))[0], -50.0);
    }

    #[test]
    fn a_seeded_weather_sample_feeds_the_cloud_pass_through_the_override_interface() {
        let sample = planet_gen::weather::WeatherSample {
            cover: 0.63,
            regimes: [0.1, 0.2, 0.6, 0.1],
            precipitation: 0.4,
            precipitation_kind: planet_gen::weather::Precipitation::Rain,
            wind: [4.0, 0.0, -3.0],
            fog: 0.2,
            storm: 0.5,
        };
        let time = planet_gen::weather::WeatherTime::new(3, 0.5);
        let weather = Weather::seeded(sample, time);
        let Weather::Override(over) = weather else {
            panic!("the seeded Weather is an override");
        };
        assert_eq!(over.regime, Regime::Tower);
        assert_eq!(over.cover, 0.63);
        assert_eq!(over.wind, [4.0, 0.0, -3.0]);
        assert_eq!(over.time_s, time.seconds());
        assert_eq!(
            weather,
            Weather::Override(WeatherOverride::from_seeded(sample, time)),
            "the pass sees the same interface as any override"
        );
    }

    #[test]
    fn a_change_of_regime_cover_or_wind_is_another_sky_and_the_time_is_not_in_the_key() {
        let base = WeatherOverride::new(Regime::Cumulus).with_cover(0.8);
        let key = WeatherKey::of(&base);
        assert_eq!(key, WeatherKey::of(&base.at_time(1234.5)));
        assert_ne!(key, WeatherKey::of(&base.with_cover(0.7)));
        assert_ne!(key, WeatherKey::of(&base.with_wind([25.0, 0.0, 12.0])));
        assert_ne!(
            key,
            WeatherKey::of(&WeatherOverride::new(Regime::Deck).with_cover(0.8))
        );
    }

    #[test]
    fn the_marchs_images_cost_by_resolution_and_the_full_set_is_56_bytes_a_pixel() {
        let (qhd, uhd) = ((2560, 1440), (3840, 2160));
        assert_eq!(march_image_bytes(1, qhd), 56 * 2560 * 1440);
        assert_eq!(march_image_bytes(1, qhd) / machine::MIB, 196); // 206 MB
        assert_eq!(march_image_bytes(1, uhd) / machine::MIB, 442); // 464 MB
        // Half is 20 bytes a pixel and quarter 11.
        assert_eq!(march_image_bytes(2, qhd), 20 * 2560 * 1440);
        assert_eq!(march_image_bytes(4, qhd), 11 * 2560 * 1440);
        // A block of 0 is the full resolution, 3 a 4.
        assert_eq!(march_image_bytes(0, qhd), march_image_bytes(1, qhd));
        assert_eq!(march_image_bytes(3, qhd), march_image_bytes(4, qhd));
    }

    #[test]
    fn the_budget_for_the_images_has_a_floor_and_a_ceiling_from_the_video_memory() {
        let with = |video_memory| machine::Profile {
            video_memory,
            ..machine::Profile::LOW_END
        };
        // A thirty-second of the video memory, held between 64 MiB and 1 GiB; unknown is 8 GiB's.
        assert_eq!(
            march_image_budget(&with(Some(4 * machine::GIB))),
            128 * machine::MIB
        );
        assert_eq!(
            march_image_budget(&with(Some(24 * machine::GIB))),
            768 * machine::MIB
        );
        assert_eq!(march_image_budget(&with(None)), 256 * machine::MIB);
        assert_eq!(
            march_image_budget(&with(Some(512 * machine::MIB))),
            64 * machine::MIB
        );
        assert_eq!(march_image_budget(&with(Some(0))), 64 * machine::MIB);
        assert_eq!(
            march_image_budget(&with(Some(256 * machine::GIB))),
            machine::GIB
        );
    }

    #[test]
    fn a_card_that_cannot_hold_the_full_resolution_is_given_a_ceiling_it_can() {
        let card = |gib: u64| machine::Profile {
            threads: 12,
            memory: 16 * machine::GIB,
            video_memory: Some(gib * machine::GIB),
            ray_queries: true,
        };
        let (fhd, qhd, uhd) = ((1920, 1080), (2560, 1440), (3840, 2160));
        // The ceiling: a big card holds the full resolution at every size here.
        for size in [fhd, qhd, uhd] {
            assert_eq!(
                CloudTier::for_machine_at(&card(24), true, size).block,
                1,
                "24 GiB at {size:?}"
            );
        }
        // The floor of the budget: a 4 GiB card with ray queries (an RTX 3050 4 GB) runs the full
        // resolution at 1080p (111 MiB of 128), half at 1440p (70) and quarter at 4K, never the 56
        // bytes a pixel of 2560 x 1440 (196 MiB), and allocates what it draws.
        assert_eq!(CloudTier::for_machine_at(&card(4), true, fhd).block, 1);
        let at_qhd = CloudTier::for_machine_at(&card(4), true, qhd);
        assert_eq!(at_qhd.block, 2);
        // 4K: half is 158 MiB, over the 128: the quarter's 87.
        assert_eq!(CloudTier::for_machine_at(&card(4), true, uhd).block, 4);
        // The half keeps its octaves, extras, cache and shadows: only the march's resolution moves.
        assert_eq!(
            CloudTier {
                block: 1,
                near_steps: CloudTier::CEILING.near_steps,
                light_steps: CloudTier::CEILING.light_steps,
                ..at_qhd
            },
            CloudTier::for_machine(&card(4), true)
        );
        assert!(march_image_bytes(at_qhd.block, qhd) <= march_image_budget(&card(4)));
        // Whatever the card: it fits its budget, or is the floor's quarter.
        for gib in [0, 1, 2, 4, 6, 8, 12, 16, 24, 48] {
            for size in [(640, 360), fhd, qhd, uhd, (7680, 4320)] {
                let tier = CloudTier::for_machine_at(&card(gib), true, size);
                assert!(
                    march_image_bytes(tier.block, size) <= march_image_budget(&card(gib))
                        || tier.block == 4,
                    "{gib} GiB at {size:?}: block {}",
                    tier.block
                );
            }
        }
        // The low end has no ray queries: the floor's quarter at any size (11 bytes a pixel).
        let low = machine::Profile::LOW_END;
        assert_eq!(
            CloudTier::for_machine_at(&low, false, uhd),
            CloudTier::FLOOR
        );
        // Where the video memory is not known: 1440p is as far as the full resolution goes.
        let unknown = machine::Profile {
            video_memory: None,
            ..card(0)
        };
        assert_eq!(CloudTier::for_machine_at(&unknown, true, qhd).block, 1);
        assert_eq!(CloudTier::for_machine_at(&unknown, true, uhd).block, 2);
    }

    #[test]
    fn the_shader_converts_voxels_to_metres_as_the_store_does() {
        let line = format!(
            "const AIR_VOXELS_PER_METRE = {:.1};",
            brick_store::VOXELS_PER_METRE
        );
        assert!(
            include_str!("shaders/atmosphere_model.wgsl").contains(&line)
                || include_str!("shaders/sky.wgsl").contains(&line)
        );
    }
}
