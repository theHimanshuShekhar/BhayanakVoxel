//! The Planet's atmosphere (#53): Hillaire 2020's lookup tables, which both views read.
//!
//! The model is the air as layers of particles: Rayleigh (the blue of the sky), haze, and ozone
//! (which takes the red out of a low sun's light, and so keeps a sunset's sky blue overhead). The
//! haze is in two parts: a Mie layer, which the dawn and the Weather thicken, and a low haze near
//! the ground that a clear day has too (#792).
//! `shaders/atmosphere_model.wgsl` is the model and how a table is indexed, `atmosphere.wgsl` the
//! kernels that fill the tables, `sky.wgsl` what the views read. This file is the parameters, the
//! tables' textures and the pass that fills them ([`AtmosphereTables`]), and the CPU's twin of one
//! number the shaders need before any table exists: how much of the sun's light a surface on the
//! ground gets ([`Atmosphere::sun_light_on_ground`]).
//!
//! The tables are:
//! - **transmittance**: how much light the air lets through to the top of the atmosphere, by the
//!   radius and the angle from the zenith (once);
//! - **multi-scattering**: the light that has scattered more than once, which the single-scattering
//!   march adds to its sun (once);
//! - **sky-view**: the sky from the camera, by direction (every frame the view changes);
//! - **aerial perspective**: a volume over the image, holding the light that the air adds along
//!   each pixel's ray out to a distance, and what it lets through (every frame the view changes);
//! - **sun-free sky**: the sky from the ground without the sun, by direction, and the cumulative
//!   distribution of its brightness: what the Reference's escaped rays read and sample (when the
//!   sun's height changes).
//!
//! Distances here are metres, the Planet's; the shaders of the views work in Voxels.

use std::sync::atomic::{AtomicBool, Ordering};

use bytemuck::{Pod, Zeroable};

use crate::profiler::Profiler;
use crate::tracer::{STORAGE_READ, buffer_binding, layout_entry};

/// The tables' sizes. Keep in step with `atmosphere_model.wgsl`.
pub const TRANSMITTANCE_SIZE: (u32, u32) = (256, 64);
pub const MULTISCATTER_SIZE: u32 = 32;
pub const SKY_VIEW_SIZE: (u32, u32) = (192, 108);
pub const GROUND_SKY_SIZE: (u32, u32) = (64, 32);
/// The binding the views read the water's mirror sky at (#487, `sky.wgsl`).
pub(crate) const MIRROR_SKY_BINDING: u32 = 30;
pub const AERIAL_SIZE: u32 = 32;
/// Words of the sky's cumulative distribution: the rows', each row's texels', then the total.
pub const SKY_CDF_WORDS: u64 =
    (GROUND_SKY_SIZE.1 + GROUND_SKY_SIZE.1 * GROUND_SKY_SIZE.0 + 1) as u64;

/// The least height above the ground that the tables are made for, in metres.
const MIN_CAMERA_HEIGHT: f64 = 0.5;

/// The home Planet's radius at sea level, ADR 0015: 100 km (it was 320 km, ADR 0008). A run of
/// another radius sets it with `set_planet_radius`.
pub const PLANET_RADIUS_M: f32 = 100_000.0;

/// How many times thicker the Mie layer is in the dawn haze than on a clear day. With the low haze,
/// level ground half-fades at about 12 km at dawn and about 13 km on a clear day (`docs/look.md`).
pub const DAWN_HAZE: f32 = 3.5;
/// The share of the low haze (#792) that is left in the full dawn haze: the dawn's thick Mie layer
/// takes the place of the rest, so that the dawn is a third thicker than it was before the low haze
/// and not 70 % thicker.
pub const DAWN_LOW_HAZE: f32 = 0.47;
/// The sun's elevation, in degrees, from which the morning is clear again.
pub const DAWN_CLEAR_ELEVATION_DEGREES: f32 = 25.0;
/// The sun's elevation, in degrees, under which the night is clear: the haze gathers from here to
/// sunrise.
pub const DAWN_GATHER_ELEVATION_DEGREES: f32 = -18.0;
/// The steps the dawn haze is rounded to: the tables that hold the air are filled again only when
/// a step is crossed, and one step is under 2 % of the layer.
const DAWN_STEPS: f32 = 128.0;

/// How many times thicker the Mie layer is at `time_of_day` (0 midnight, 0.25 the equinox's
/// sunrise, 0.5 noon; wrapped) with the sun `sun_elevation_degrees` over the horizon: 1 (clear) to
/// [`DAWN_HAZE`].
///
/// It is thick at sunrise and clear again once the sun is [`DAWN_CLEAR_ELEVATION_DEGREES`] up, and
/// it gathers from [`DAWN_GATHER_ELEVATION_DEGREES`] before sunrise. Only the morning has it: a
/// time of day of 0.5 or more is clear. The ramps at the start and the end of the morning keep it
/// from jumping at midnight and at noon where the sun there is low (high latitudes).
pub fn dawn_haze(time_of_day: f64, sun_elevation_degrees: f32) -> f32 {
    if !time_of_day.is_finite() || !sun_elevation_degrees.is_finite() {
        return 1.0;
    }
    let t = time_of_day.rem_euclid(1.0) as f32;
    let smooth = |from: f32, to: f32, x: f32| {
        let u = ((x - from) / (to - from)).clamp(0.0, 1.0);
        u * u * (3.0 - 2.0 * u)
    };
    let morning = smooth(0.0, 0.1, t) * (1.0 - smooth(0.4, 0.5, t));
    let low = smooth(DAWN_GATHER_ELEVATION_DEGREES, 0.0, sun_elevation_degrees)
        * (1.0 - smooth(0.0, DAWN_CLEAR_ELEVATION_DEGREES, sun_elevation_degrees));
    let share = (morning * low * DAWN_STEPS).round() / DAWN_STEPS;
    1.0 + (DAWN_HAZE - 1.0) * share
}

/// The night sky's own light (#203, #490): what the air shows when the sun's glow has gone, which
/// the physical model leaves black. A soft gradient, as much of it as the sky's night level
/// ([`AtmosphereView::night_level`]) says, added to the sky and to the haze that far ground fades
/// into. Both views read it from the tables. It is neutral: the night's violet is a grade
/// ([`crate::night`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NightFloor {
    /// The floor's radiance at the horizon and at the zenith (linear RGB, in the units of the sun's
    /// light on a surface), and between them by a smoothstep of the sine of the elevation.
    pub horizon: [f32; 3],
    pub zenith: [f32; 3],
}

impl NightFloor {
    /// No floor: the physical night.
    pub const NONE: NightFloor = NightFloor {
        horizon: [0.0; 3],
        zenith: [0.0; 3],
    };
}

/// The air, as the model reads it. Rates are per metre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Atmosphere {
    /// The ground sphere's radius, and how high the air reaches above it.
    pub ground_radius: f32,
    pub top_height: f32,
    /// Rayleigh scattering at the ground (per colour channel) and its scale height.
    pub rayleigh: [f32; 3],
    pub rayleigh_height: f32,
    /// Mie scattering and absorption at the ground, the scale height of both, and the phase
    /// function's asymmetry (0 scatters evenly, towards 1 forwards).
    pub mie_scattering: [f32; 3],
    pub mie_absorption: [f32; 3],
    pub mie_height: f32,
    pub mie_g: f32,
    /// The low haze (#792): a second, lower part of the haze. Its scattering and absorption at the
    /// ground, its scale height, and its own phase asymmetry. The two add up to the same for all
    /// colours, so far ground loses the same share of each, but it scatters blue light far more
    /// than red, as a fine haze does: what it adds then has the colour of the clear sky, which
    /// therefore stays as it was. It scatters far less forwards than the Mie layer, so that there
    /// is no glare round the sun.
    pub low_haze_scattering: [f32; 3],
    pub low_haze_absorption: [f32; 3],
    pub low_haze_height: f32,
    pub low_haze_g: f32,
    /// Ozone absorption at the middle of its layer, the layer's height there and its half width.
    pub ozone: [f32; 3],
    pub ozone_height: f32,
    pub ozone_half_width: f32,
    /// The sun's light above the air, as the radiance of a surface that faces it, as a multiple of
    /// the surface's colour (look.rs): what the air then takes from it is the sun on the ground.
    pub sun_light: [f32; 3],
    /// The ground's albedo, for the light that the multiple scattering bounces off it.
    pub ground_albedo: [f32; 3],
    /// How high above the ground the sun-free sky is seen from: a surface's height, a couple of
    /// metres.
    pub observer_height: f32,
    /// The night sky's own light (see [`NightFloor`]).
    pub night_floor: NightFloor,
}

impl Atmosphere {
    /// The Planet's air at the home 100 km, the one both views and the game use (#486,
    /// `docs/look.md`): Earth's Rayleigh coefficients (1 : 2.34 : 5.7, scale height 8 km), a
    /// Mie layer of 3.996 scattering and 4.4 absorption per Mm, 1.2 km high, `mie_g` 0.77, and a
    /// low haze that takes 30 per Mm of every colour, scatters 7, 13 and 23 of it (red, green,
    /// blue) and absorbs the rest, 600 m high, g 0.1 (#792): a clear day's level ground loses 10 %
    /// of its green at 2 km, 23 % at 5 km and 41 % at 10 km. No colour is painted on;
    /// [`dawn_haze`] thickens the Mie layer in the morning. The sun above it is white, 4.87 U (about 110 000 lux at
    /// 1 U = 7 200 cd/m²). The ozone and the top height are still the 320 km air's scaled to
    /// 100 km (#397).
    pub const PHYSICAL: Atmosphere = Atmosphere {
        ground_radius: PLANET_RADIUS_M,
        top_height: 31_250.0,
        rayleigh: [5.802e-6, 13.558e-6, 33.1e-6],
        rayleigh_height: 8_000.0,
        mie_scattering: [3.996e-6, 3.996e-6, 3.996e-6],
        mie_absorption: [4.4e-6, 4.4e-6, 4.4e-6],
        mie_height: 1_200.0,
        mie_g: 0.77,
        low_haze_scattering: [7.0e-6, 13.0e-6, 23.0e-6],
        low_haze_absorption: [23.0e-6, 17.0e-6, 7.0e-6],
        low_haze_height: 600.0,
        low_haze_g: 0.1,
        ozone: [0.1824e-6, 0.5248e-6, 0.02368e-6],
        ozone_height: 7_812.5,
        ozone_half_width: 4_687.5,
        sun_light: [4.87, 4.87, 4.87],
        ground_albedo: [0.5, 0.5, 0.5],
        observer_height: 2.0,
        night_floor: crate::night::SKY_GLOW,
    };

    /// The same air on a Planet of `radius_m` radius (metres at sea level, #397): every length
    /// that is a property of the air scales with the radius and every scattering and absorption
    /// coefficient with its inverse, so the optical depths and the air's thickness relative to the
    /// Planet are the same at every radius.
    pub fn at_radius(&self, radius_m: f32) -> Atmosphere {
        if radius_m == self.ground_radius || radius_m <= 0.0 {
            return *self;
        }
        let k = radius_m / self.ground_radius;
        let inv = 1.0 / k;
        Atmosphere {
            ground_radius: radius_m,
            top_height: self.top_height * k,
            rayleigh: self.rayleigh.map(|c| c * inv),
            rayleigh_height: self.rayleigh_height * k,
            mie_scattering: self.mie_scattering.map(|c| c * inv),
            mie_absorption: self.mie_absorption.map(|c| c * inv),
            mie_height: self.mie_height * k,
            low_haze_scattering: self.low_haze_scattering.map(|c| c * inv),
            low_haze_absorption: self.low_haze_absorption.map(|c| c * inv),
            low_haze_height: self.low_haze_height * k,
            ozone: self.ozone.map(|c| c * inv),
            ozone_height: self.ozone_height * k,
            ozone_half_width: self.ozone_half_width * k,
            ..*self
        }
    }

    /// The same air with its Mie layer `thickening` times as thick (its scattering and its
    /// absorption, at the same height): the dawn haze and the Weather's humidity. 1 is the air
    /// as it is. The low haze gives way to it, down to [`DAWN_LOW_HAZE`] of itself at
    /// [`DAWN_HAZE`] and beyond; the air as a whole only gets thicker.
    pub fn with_haze(&self, thickening: f32) -> Atmosphere {
        let share = ((thickening - 1.0) / (DAWN_HAZE - 1.0)).clamp(0.0, 1.0);
        let low = 1.0 - (1.0 - DAWN_LOW_HAZE) * share;
        Atmosphere {
            mie_scattering: self.mie_scattering.map(|c| c * thickening),
            mie_absorption: self.mie_absorption.map(|c| c * thickening),
            low_haze_scattering: self.low_haze_scattering.map(|c| c * low),
            low_haze_absorption: self.low_haze_absorption.map(|c| c * low),
            ..*self
        }
    }

    /// The air's extinction (scattering and absorption) at height `h` metres, per colour channel.
    pub fn extinction(&self, h: f64) -> [f64; 3] {
        let dens_r = (-h / f64::from(self.rayleigh_height)).exp();
        let dens_m = (-h / f64::from(self.mie_height)).exp();
        let dens_l = (-h / f64::from(self.low_haze_height)).exp();
        let dens_o = (1.0
            - (h - f64::from(self.ozone_height)).abs() / f64::from(self.ozone_half_width))
        .max(0.0);
        std::array::from_fn(|c| {
            f64::from(self.rayleigh[c]) * dens_r
                + f64::from(self.mie_scattering[c] + self.mie_absorption[c]) * dens_m
                + f64::from(self.low_haze_scattering[c] + self.low_haze_absorption[c]) * dens_l
                + f64::from(self.ozone[c]) * dens_o
        })
    }

    /// The share of the sun's light that the air lets through to a point `height` metres above the
    /// ground when the sun's direction makes the cosine `mu_s` with the up there: 0 once the
    /// Planet is in the way. The CPU's twin of the transmittance table.
    pub fn sun_transmittance(&self, height: f32, mu_s: f32) -> [f32; 3] {
        let bottom = f64::from(self.ground_radius);
        let top = bottom + f64::from(self.top_height);
        let r = bottom + f64::from(height);
        let mu = f64::from(mu_s).clamp(-1.0, 1.0);
        let s = (1.0 - mu * mu).sqrt();
        // The ground blocks the sun when the ray meets it ahead.
        if mu < 0.0 && (bottom - r * s) * (bottom + r * s) >= 0.0 {
            return [0.0; 3];
        }
        let disc = (top - r * s) * (top + r * s);
        let length = (-r * mu + disc.max(0.0).sqrt()).max(0.0);
        // The same stepping as the shader's table: steps that grow from the ground.
        const STEPS: u32 = 4096;
        let curve = 10.0_f64;
        let denom = curve.exp() - 1.0;
        let mut depth = [0.0_f64; 3];
        for k in 0..STEPS {
            let a = length * ((curve * f64::from(k) / f64::from(STEPS)).exp() - 1.0) / denom;
            let b = length * ((curve * f64::from(k + 1) / f64::from(STEPS)).exp() - 1.0) / denom;
            let tm = 0.5 * (a + b);
            let rt = (r * mu + tm).hypot(r * s);
            let ext = self.extinction((rt - bottom).max(0.0));
            for c in 0..3 {
                depth[c] += ext[c] * (b - a);
            }
        }
        depth.map(|d| (-d).exp() as f32)
    }

    /// The sun's radiance on a surface on the ground that faces it (a multiple of the surface's
    /// colour), for a sun at the cosine `mu_s` from the up: what [`Look::sun`](crate::Look) is
    /// without the atmosphere.
    pub fn sun_light_on_ground(&self, mu_s: f32) -> [f32; 3] {
        let t = self.sun_transmittance(self.observer_height, mu_s);
        std::array::from_fn(|c| self.sun_light[c] * t[c])
    }

    /// How much of a sun's or a moon's light reaches the ground as it sets, from 1 with its whole
    /// disc over the horizon to 0 with its centre on it, where [`Atmosphere::sun_transmittance`]
    /// cuts it off. Clear air takes little of a low body's light on a small Planet, so without this
    /// the light and its shadows would go out in one step.
    pub fn disc_up(&self, mu: f32, angular_radius: f32) -> f32 {
        let dip = (self.ground_radius / (self.ground_radius + self.observer_height))
            .clamp(-1.0, 1.0)
            .acos();
        let x = ((mu.clamp(-1.0, 1.0).asin() + dip) / angular_radius).clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    }
}

/// What changes with the view: where the camera is in the air, and where the sun is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmosphereView {
    /// The camera's height above the ground, in metres.
    pub camera_height: f64,
    /// The local up and the direction to the sun, unit vectors.
    pub up: [f32; 3],
    pub sun_direction: [f32; 3],
    /// The image's width over its height, which the aerial perspective volume's rays follow.
    pub aspect: f32,
    /// How much of the night sky's floor there is, 0 to 1 (see [`NightFloor`]).
    pub night_level: f32,
    /// What the sun's light on the air is multiplied by ([`crate::night::twilight`]).
    pub twilight: f32,
    /// The stops of pre-exposure that the tables which hold light are stored at
    /// ([`crate::camera_exposure::pre_exposure_stops`]).
    pub pre_exposure: u32,
}

impl AtmosphereView {
    /// The cosine of the sun's angle from the zenith.
    pub fn mu_s(&self) -> f32 {
        let [ux, uy, uz] = self.up;
        let [sx, sy, sz] = self.sun_direction;
        (ux * sx + uy * sy + uz * sz).clamp(-1.0, 1.0)
    }
}

/// `Atmo` in `atmosphere_model.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct AtmosphereUniform {
    radii: [f32; 4],
    rayleigh: [f32; 4],
    mie_scattering: [f32; 4],
    mie_absorption: [f32; 4],
    ozone: [f32; 4],
    sun_direction: [f32; 4],
    up: [f32; 4],
    sun_light: [f32; 4],
    ground: [f32; 4],
    night_horizon: [f32; 4],
    night_zenith: [f32; 4],
    low_haze_scattering: [f32; 4],
    low_haze_absorption: [f32; 4],
}

impl Atmosphere {
    pub fn uniform(&self, view: &AtmosphereView) -> AtmosphereUniform {
        let v3 = |c: [f32; 3], w: f32| [c[0], c[1], c[2], w];
        // A camera on or under the ground is held half a metre above it: at exactly the ground's
        // radius the horizon is a degenerate angle and the sky-view table has bands in it.
        let camera_radius =
            (f64::from(self.ground_radius) + view.camera_height.max(MIN_CAMERA_HEIGHT)) as f32;
        AtmosphereUniform {
            radii: [
                self.ground_radius,
                self.ground_radius + self.top_height,
                camera_radius,
                view.aspect,
            ],
            rayleigh: v3(self.rayleigh, self.rayleigh_height),
            mie_scattering: v3(self.mie_scattering, self.mie_height),
            mie_absorption: v3(self.mie_absorption, self.mie_g),
            ozone: v3(self.ozone, self.ozone_height),
            sun_direction: v3(view.sun_direction, self.ozone_half_width),
            up: v3(view.up, self.observer_height),
            sun_light: v3(self.sun_light.map(|c| c * view.twilight), 0.0),
            ground: v3(
                self.ground_albedo,
                crate::camera_exposure::pre_exposure_scale(view.pre_exposure),
            ),
            night_horizon: v3(self.night_floor.horizon, view.night_level),
            night_zenith: v3(self.night_floor.zenith, 0.0),
            low_haze_scattering: v3(self.low_haze_scattering, self.low_haze_height),
            low_haze_absorption: v3(self.low_haze_absorption, self.low_haze_g),
        }
    }
}

/// The tables' textures and the kernels that fill them.
pub struct AtmosphereTables {
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    transmittance: Table,
    multiscatter: Table,
    sky_view: Table,
    ground_sky: Table,
    /// The sun-free sky as the air made it, with no clouds (#336): the clouds' pass composites
    /// them over black into `ground_sky`, which the views read, from this.
    ground_sky_clear: Table,
    /// The water's mirror table (#487): the clouds over the clear sky all the way round in azimuth,
    /// of the size of [`crate::WaterTier::mirror_sky`]. None where that is `ground_sky`'s.
    mirror: Option<Table>,
    /// Whether `mirror` holds this frame's clouds: the views read it then, and `ground_sky` else.
    mirror_live: AtomicBool,
    aerial_scatter: Table,
    aerial_transmittance: Table,
    /// The cumulative distribution of the sun-free sky's brightness (see `sky.wgsl`).
    cdf: wgpu::Buffer,
    kernels: Kernels,
    /// What the once-only and the slow tables were filled for: the air, and the sun's cosine.
    filled_for: Option<Atmosphere>,
    ground_filled_for: Option<(Atmosphere, u32, u32, u32, u32)>,
}

/// A table's texture and a view of all of it.
struct Table {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
}

/// A table that tests read back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableId {
    Transmittance,
    MultiScatter,
    SkyView,
    /// The sun-free sky, by the azimuth from the sun and the sine of the elevation.
    SunFreeSky,
    /// The sun-free sky with no clouds in it (#336): what the air made, the clouds' own ambient.
    SunFreeSkyClear,
    /// The light the air adds along the camera's rays: all the aerial perspective volume's slices,
    /// near to far, each [`AERIAL_SIZE`] rows of as many rays.
    AerialScatter,
    /// What the air lets through along those rays, laid out as [`TableId::AerialScatter`].
    AerialTransmittance,
}

struct Kernel {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

struct Kernels {
    transmittance: Kernel,
    multiscatter: Kernel,
    sky_view: Kernel,
    ground_sky: Kernel,
    cdf: Kernel,
    aerial: Kernel,
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

fn table(
    device: &wgpu::Device,
    label: &str,
    size: wgpu::Extent3d,
    dimension: wgpu::TextureDimension,
) -> Table {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension,
        format: FORMAT,
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Table { texture, view }
}

fn table_2d(device: &wgpu::Device, label: &str, (w, h): (u32, u32)) -> Table {
    table(
        device,
        label,
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        wgpu::TextureDimension::D2,
    )
}

fn table_3d(device: &wgpu::Device, label: &str, side: u32) -> Table {
    table(
        device,
        label,
        wgpu::Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: side,
        },
        wgpu::TextureDimension::D3,
    )
}

fn sampled(binding: u32, dimension: wgpu::TextureViewDimension) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: dimension,
            multisampled: false,
        },
    )
}

fn written(binding: u32, dimension: wgpu::TextureViewDimension) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: FORMAT,
            view_dimension: dimension,
        },
    )
}

fn kernel(device: &wgpu::Device, name: &str, entries: &[wgpu::BindGroupLayoutEntry]) -> Kernel {
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(name),
        entries,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("atmosphere"),
        source: wgpu::ShaderSource::Wgsl(crate::shaders::ATMOSPHERE.into()),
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
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    });
    Kernel { layout, pipeline }
}

impl AtmosphereTables {
    pub fn new(device: &wgpu::Device) -> Self {
        use wgpu::TextureViewDimension::{D2, D3};
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("atmosphere"),
            size: size_of::<AtmosphereUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atmosphere tables"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let cdf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky distribution"),
            size: SKY_CDF_WORDS.div_ceil(4) * 16,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_entry =
            |binding| layout_entry(binding, buffer_binding(wgpu::BufferBindingType::Uniform));
        let sampler_entry = |binding| {
            layout_entry(
                binding,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            )
        };
        let kernels = Kernels {
            transmittance: kernel(
                device,
                "transmittance_kernel",
                &[uniform_entry(0), written(5, D2)],
            ),
            multiscatter: kernel(
                device,
                "multiscatter_kernel",
                &[
                    uniform_entry(0),
                    sampler_entry(2),
                    sampled(3, D2),
                    written(6, D2),
                ],
            ),
            sky_view: kernel(
                device,
                "sky_view_kernel",
                &[
                    uniform_entry(0),
                    sampler_entry(2),
                    sampled(3, D2),
                    sampled(4, D2),
                    written(7, D2),
                ],
            ),
            ground_sky: kernel(
                device,
                "ground_sky_kernel",
                &[
                    uniform_entry(0),
                    sampler_entry(2),
                    sampled(3, D2),
                    sampled(4, D2),
                    written(8, D2),
                    written(13, D2),
                ],
            ),
            cdf: kernel(
                device,
                "cdf_kernel",
                &[
                    uniform_entry(0),
                    sampled(11, D2),
                    layout_entry(
                        12,
                        buffer_binding(wgpu::BufferBindingType::Storage { read_only: false }),
                    ),
                ],
            ),
            aerial: kernel(
                device,
                "aerial_kernel",
                &[
                    uniform_entry(0),
                    uniform_entry(1),
                    sampler_entry(2),
                    sampled(3, D2),
                    sampled(4, D2),
                    written(9, D3),
                    written(10, D3),
                    layout_entry(14, buffer_binding(STORAGE_READ)),
                ],
            ),
        };
        Self {
            uniform,
            sampler,
            transmittance: table_2d(device, "transmittance", TRANSMITTANCE_SIZE),
            multiscatter: table_2d(
                device,
                "multi-scattering",
                (MULTISCATTER_SIZE, MULTISCATTER_SIZE),
            ),
            sky_view: table_2d(device, "sky view", SKY_VIEW_SIZE),
            ground_sky: table_2d(device, "sun-free sky", GROUND_SKY_SIZE),
            ground_sky_clear: table_2d(device, "sun-free sky, clear", GROUND_SKY_SIZE),
            mirror: None,
            mirror_live: AtomicBool::new(false),
            aerial_scatter: table_3d(device, "aerial perspective (added)", AERIAL_SIZE),
            aerial_transmittance: table_3d(device, "aerial perspective (let through)", AERIAL_SIZE),
            cdf,
            kernels,
            filled_for: None,
            ground_filled_for: None,
        }
    }

    /// Makes the water's mirror table the size the tier says, or drops it at `ground_sky`'s size.
    pub(crate) fn set_mirror_size(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        let want = (size != GROUND_SKY_SIZE).then_some(size);
        let have = self
            .mirror
            .as_ref()
            .map(|t| (t.texture.width(), t.texture.height()));
        if want != have {
            self.mirror = want.map(|size| table_2d(device, "sun-free sky, mirror", size));
            self.set_mirror_live(false);
        }
    }

    /// The water's mirror table, if the tier has one of its own, and its size.
    pub(crate) fn mirror_table(&self) -> Option<(&wgpu::TextureView, (u32, u32))> {
        self.mirror
            .as_ref()
            .map(|t| (&t.view, (t.texture.width(), t.texture.height())))
    }

    /// Whether the views read the mirror table (the clouds' pass filled it) or `ground_sky`.
    pub(crate) fn set_mirror_live(&self, live: bool) {
        self.mirror_live.store(live, Ordering::Relaxed);
    }

    /// The layout entries of the bindings 11 to 17 and 30 of the views' bind groups, which
    /// [`AtmosphereTables::entries`] fills (`sky.wgsl`).
    pub fn layout_entries() -> [wgpu::BindGroupLayoutEntry; 8] {
        use wgpu::TextureViewDimension::{D2, D3};
        [
            layout_entry(11, buffer_binding(wgpu::BufferBindingType::Uniform)),
            sampled(12, D2),
            sampled(13, D3),
            sampled(14, D3),
            sampled(15, D2),
            layout_entry(16, buffer_binding(STORAGE_READ)),
            layout_entry(
                17,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            ),
            sampled(MIRROR_SKY_BINDING, D2),
        ]
    }

    /// The bind group entries for [`AtmosphereTables::layout_entries`].
    pub fn entries(&self) -> [wgpu::BindGroupEntry<'_>; 8] {
        let mirror = match &self.mirror {
            Some(table) if self.mirror_live.load(Ordering::Relaxed) => &table.view,
            _ => &self.ground_sky.view,
        };
        let view = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        [
            wgpu::BindGroupEntry {
                binding: 11,
                resource: self.uniform.as_entire_binding(),
            },
            view(12, &self.sky_view.view),
            view(13, &self.aerial_scatter.view),
            view(14, &self.aerial_transmittance.view),
            view(15, &self.ground_sky.view),
            wgpu::BindGroupEntry {
                binding: 16,
                resource: self.cdf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 17,
                resource: wgpu::BindingResource::Sampler(&self.sampler),
            },
            view(MIRROR_SKY_BINDING, mirror),
        ]
    }

    /// The tables for `air` seen as `view`, as one timed pass, "atmosphere": the transmittance and
    /// multi-scattering tables only when the air changed, the sun-free sky when the air or the
    /// sun's height did, and the sky-view and aerial perspective tables every time (the camera
    /// moves). `camera` is the buffer of the camera's uniform, whose rays the aerial perspective
    /// volume is of, and `sky_share` the buffer of its sky share (`sky_probe.wgsl`), written before
    /// this pass in the same submit. The uniform is written now, so the pass must be submitted before the next
    /// call.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        camera: &wgpu::Buffer,
        sky_share: &wgpu::Buffer,
        air: &Atmosphere,
        view: &AtmosphereView,
    ) {
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&air.uniform(view)));
        let once = self.filled_for != Some(*air);
        let ground_key = (
            *air,
            view.mu_s().to_bits(),
            view.night_level.to_bits(),
            view.twilight.to_bits(),
            view.pre_exposure,
        );
        let ground = once || self.ground_filled_for != Some(ground_key);
        self.filled_for = Some(*air);
        self.ground_filled_for = Some(ground_key);

        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let tex = |view| wgpu::BindingResource::TextureView(view);
        let uniform = self.uniform.as_entire_binding();
        let sampler = wgpu::BindingResource::Sampler(&self.sampler);
        let group = |kernel: &Kernel, entries: &[wgpu::BindGroupEntry]| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &kernel.layout,
                entries,
            })
        };
        let k = &self.kernels;
        let transmittance = group(
            &k.transmittance,
            &[
                entry(0, uniform.clone()),
                entry(5, tex(&self.transmittance.view)),
            ],
        );
        let multiscatter = group(
            &k.multiscatter,
            &[
                entry(0, uniform.clone()),
                entry(2, sampler.clone()),
                entry(3, tex(&self.transmittance.view)),
                entry(6, tex(&self.multiscatter.view)),
            ],
        );
        let sky_view = group(
            &k.sky_view,
            &[
                entry(0, uniform.clone()),
                entry(2, sampler.clone()),
                entry(3, tex(&self.transmittance.view)),
                entry(4, tex(&self.multiscatter.view)),
                entry(7, tex(&self.sky_view.view)),
            ],
        );
        let ground_sky = group(
            &k.ground_sky,
            &[
                entry(0, uniform.clone()),
                entry(2, sampler.clone()),
                entry(3, tex(&self.transmittance.view)),
                entry(4, tex(&self.multiscatter.view)),
                entry(8, tex(&self.ground_sky.view)),
                entry(13, tex(&self.ground_sky_clear.view)),
            ],
        );
        let cdf = group(
            &k.cdf,
            &[
                entry(0, uniform.clone()),
                entry(11, tex(&self.ground_sky.view)),
                entry(12, self.cdf.as_entire_binding()),
            ],
        );
        let aerial = group(
            &k.aerial,
            &[
                entry(0, uniform.clone()),
                entry(1, camera.as_entire_binding()),
                entry(2, sampler.clone()),
                entry(3, tex(&self.transmittance.view)),
                entry(4, tex(&self.multiscatter.view)),
                entry(9, tex(&self.aerial_scatter.view)),
                entry(10, tex(&self.aerial_transmittance.view)),
                entry(14, sky_share.as_entire_binding()),
            ],
        );

        let mut pass = profiler.compute_pass(encoder, "atmosphere");
        let mut run = |kernel: &Kernel, group: &wgpu::BindGroup, (x, y): (u32, u32)| {
            pass.set_pipeline(&kernel.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(x, y, 1);
        };
        if once {
            run(
                &k.transmittance,
                &transmittance,
                (
                    TRANSMITTANCE_SIZE.0.div_ceil(8),
                    TRANSMITTANCE_SIZE.1.div_ceil(8),
                ),
            );
            run(
                &k.multiscatter,
                &multiscatter,
                (MULTISCATTER_SIZE.div_ceil(8), MULTISCATTER_SIZE.div_ceil(8)),
            );
        }
        if ground {
            run(
                &k.ground_sky,
                &ground_sky,
                (GROUND_SKY_SIZE.0.div_ceil(8), GROUND_SKY_SIZE.1.div_ceil(8)),
            );
            run(&k.cdf, &cdf, (1, 1));
        }
        run(
            &k.sky_view,
            &sky_view,
            (SKY_VIEW_SIZE.0.div_ceil(8), SKY_VIEW_SIZE.1.div_ceil(8)),
        );
        run(
            &k.aerial,
            &aerial,
            (AERIAL_SIZE.div_ceil(8), AERIAL_SIZE.div_ceil(8)),
        );
    }

    /// The texture of a table that tests read back, and its size.
    pub(crate) fn texture(&self, id: TableId) -> (&wgpu::Texture, (u32, u32)) {
        match id {
            TableId::Transmittance => (&self.transmittance.texture, TRANSMITTANCE_SIZE),
            TableId::MultiScatter => (
                &self.multiscatter.texture,
                (MULTISCATTER_SIZE, MULTISCATTER_SIZE),
            ),
            TableId::SkyView => (&self.sky_view.texture, SKY_VIEW_SIZE),
            TableId::SunFreeSky => (&self.ground_sky.texture, GROUND_SKY_SIZE),
            TableId::SunFreeSkyClear => (&self.ground_sky_clear.texture, GROUND_SKY_SIZE),
            TableId::AerialScatter => (&self.aerial_scatter.texture, (AERIAL_SIZE, AERIAL_SIZE)),
            TableId::AerialTransmittance => (
                &self.aerial_transmittance.texture,
                (AERIAL_SIZE, AERIAL_SIZE),
            ),
        }
    }

    /// The sun-free sky with no clouds (the cloud pass takes its ambient from it) and the table the
    /// views read (which the cloud pass writes the clouds over black into), as views.
    pub(crate) fn sky_tables(&self) -> (&wgpu::TextureView, &wgpu::TextureView) {
        (&self.ground_sky_clear.view, &self.ground_sky.view)
    }

    /// The sampling distribution of the sun-free table, made again from the table as it is now: the
    /// cloud pass changes the table after the atmosphere pass made it (#336), so the sky's importance
    /// sampling (the Reference's, and the bounce's) follows the clouds.
    pub(crate) fn encode_cdf(&self, device: &wgpu::Device, pass: &mut wgpu::ComputePass<'_>) {
        let cdf = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.kernels.cdf.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: wgpu::BindingResource::TextureView(&self.ground_sky.view),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: self.cdf.as_entire_binding(),
                },
            ],
        });
        pass.set_pipeline(&self.kernels.cdf.pipeline);
        pass.set_bind_group(0, &cdf, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }

    /// The buffer of the sky's cumulative distribution, for tests that read it back.
    pub(crate) fn cdf(&self) -> &wgpu::Buffer {
        &self.cdf
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uniform_is_the_size_the_shader_declares() {
        // Thirteen vec4s: `Atmo` in atmosphere_model.wgsl.
        assert_eq!(size_of::<AtmosphereUniform>(), 13 * 16);
    }

    /// The share of level ground's colour that `metres` of the air at the ground take, in green
    /// light, in percent.
    fn share_lost(air: &Atmosphere, metres: f64) -> f64 {
        100.0 * (1.0 - (-air.extinction(0.0)[1] * metres).exp())
    }

    #[test]
    fn the_air_scales_with_the_radius_so_the_same_sky_holds_at_50_100_and_200_km() {
        let home = Atmosphere::PHYSICAL;
        for radius in [50_000.0f32, 100_000.0, 200_000.0] {
            let air = home.at_radius(radius);
            let k = radius / PLANET_RADIUS_M;
            assert_eq!(air.ground_radius, radius);
            // The air's thickness relative to the Planet is the home Planet's at every radius,
            // and its optical depth at a corresponding height is the same.
            assert!((air.top_height / radius - home.top_height / PLANET_RADIUS_M).abs() < 1e-6);
            assert!(
                (air.rayleigh_height / radius - home.rayleigh_height / PLANET_RADIUS_M).abs()
                    < 1e-6
            );
            for height in [0.0, 2_000.0, 20_000.0] {
                let here = home.extinction(height);
                let there = air.extinction(height * f64::from(k));
                for c in 0..3 {
                    // The extinction per metre scales by 1/k, and the path by k, so the optical
                    // depth over the same fraction of the air is the same.
                    let scaled = there[c] * f64::from(k);
                    assert!(
                        (scaled - here[c]).abs() <= 1e-12 + here[c].abs() * 1e-9,
                        "{radius} m at {height} m, channel {c}: {} against {}",
                        scaled,
                        here[c]
                    );
                }
            }
            // The sun's transmittance at corresponding heights matches, and the reddening at a low
            // sun is the same.
            let noon = air.sun_transmittance(2.0 * k, 1.0);
            let low = air.sun_transmittance(2.0 * k, 0.139);
            let home_noon = home.sun_transmittance(2.0, 1.0);
            assert!(
                (0..3).all(|c| (noon[c] - home_noon[c]).abs() < 1e-3),
                "{radius} m: {noon:?} against {home_noon:?}"
            );
            let home_low = home.sun_transmittance(2.0, 0.139);
            assert!(
                (0..3).all(|c| (low[c] - home_low[c]).abs() < 1e-3)
                    && low[0] / low[2] > noon[0] / noon[2],
                "{radius} m: {low:?} against {home_low:?}, noon {noon:?}"
            );
        }
    }

    #[test]
    fn a_hill_loses_the_approved_share_to_the_haze_on_a_clear_day_and_more_at_dawn() {
        let clear = Atmosphere::PHYSICAL;
        let dawn = clear.with_haze(dawn_haze(0.25, 0.0));
        // The clear day's shares at 2, 5 and 10 km are the ones the owner approved (#792).
        for (metres, clear_percent, dawn_percent) in [
            (2_000.0, 10.0, 11.0),
            (5_000.0, 23.0, 25.0),
            (10_000.0, 41.0, 44.0),
            (20_000.0, 65.0, 68.0),
        ] {
            for (air, expected, name) in [
                (clear, clear_percent, "clear"),
                (dawn, dawn_percent, "dawn"),
            ] {
                let lost = share_lost(&air, metres);
                println!("{name}: {lost:.1} % lost at {metres} m");
                assert!(
                    (lost - expected).abs() < 2.0,
                    "{name}: {lost} % lost at {metres} m, {expected} % expected"
                );
            }
        }
        assert_eq!(Atmosphere::PHYSICAL.with_haze(1.0), Atmosphere::PHYSICAL);
    }

    #[test]
    fn the_low_haze_is_on_low_ground_and_takes_every_colour_alike() {
        let air = Atmosphere::PHYSICAL;
        let without = Atmosphere {
            low_haze_scattering: [0.0; 3],
            low_haze_absorption: [0.0; 3],
            ..air
        };
        let added =
            |height: f64, c: usize| air.extinction(height)[c] - without.extinction(height)[c];
        for c in 0..3 {
            assert!((added(0.0, c) - 30.0e-6).abs() < 1e-9, "{}", added(0.0, c));
        }
        // High ground is clearer: at 2 km the low haze is all but gone.
        assert!(
            added(2_000.0, 1) < 0.05 * added(0.0, 1),
            "{}",
            added(2_000.0, 1)
        );
        // A fine haze: it scatters blue more than green, and green more than red (#792).
        let [r, g, b] = air.low_haze_scattering;
        assert!(r < g && g < b, "{r} {g} {b}");
    }

    #[test]
    fn the_dawn_thins_the_low_haze_and_is_still_a_third_thicker_than_it_was() {
        let air = Atmosphere::PHYSICAL;
        let dawn = air.with_haze(DAWN_HAZE);
        for c in 0..3 {
            let ratio = dawn.low_haze_scattering[c] / air.low_haze_scattering[c];
            assert!((ratio - DAWN_LOW_HAZE).abs() < 1e-6, "{ratio}");
        }
        // The dawn before the low haze: the Mie layer alone, 3.5 times as thick.
        let before = Atmosphere {
            low_haze_scattering: [0.0; 3],
            low_haze_absorption: [0.0; 3],
            ..air
        }
        .with_haze(DAWN_HAZE);
        let thicker = dawn.extinction(0.0)[1] / before.extinction(0.0)[1];
        assert!((1.25..1.40).contains(&thicker), "{thicker}");
        // More haze is never less air, whatever the Weather multiplies in.
        let mut last = 0.0;
        for step in 0..200 {
            let now = air.with_haze(1.0 + 0.1 * step as f32).extinction(0.0)[1];
            assert!(now > last, "{step}: {now} {last}");
            last = now;
        }
    }

    #[test]
    fn the_dawn_haze_is_thick_at_sunrise_and_clear_at_25_degrees_up_and_all_evening() {
        assert_eq!(dawn_haze(0.25, 0.0), DAWN_HAZE);
        for elevation in [25.0, 40.0, 65.0] {
            assert_eq!(dawn_haze(0.33, elevation), 1.0);
        }
        // It only thins as the morning's sun climbs.
        let mut last = DAWN_HAZE;
        for e in 0..=25 {
            let now = dawn_haze(0.25 + f64::from(e) * 0.003, e as f32);
            assert!(now <= last, "{e}: {now} over {last}");
            last = now;
        }
        for i in 0..50 {
            let t = 0.5 + f64::from(i) * 0.01;
            for elevation in [-30.0, -5.0, 0.0, 6.0, 20.0] {
                assert_eq!(dawn_haze(t, elevation), 1.0, "{t} {elevation}");
            }
        }
        // The same input, the same haze, a day later too.
        assert_eq!(dawn_haze(0.27, 4.0), dawn_haze(0.27, 4.0));
        assert_eq!(dawn_haze(1.27, 4.0), dawn_haze(0.27, 4.0));
        assert_eq!(dawn_haze(f64::NAN, 4.0), 1.0);
    }

    #[test]
    fn the_dawn_haze_never_jumps_over_a_day_at_any_latitude() {
        let fit = crate::daylight::SkyFit::at_spawn(45.0);
        for latitude in [0.0, 45.0, 60.0, 75.0] {
            for date in [0, 4, 8, 12] {
                let at = |i: i32| {
                    let t = f64::from(i) / 4000.0;
                    crate::daylight::DaySky::on(&fit, t, date, latitude).dawn_haze()
                };
                for i in 0..4000 {
                    let step = (at(i + 1) - at(i)).abs();
                    assert!(step < 0.08, "{latitude} {date} {i}: {step}");
                }
            }
        }
    }
}
