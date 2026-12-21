//! The Planet's atmosphere (#53): Hillaire 2020's lookup tables, which both views read.
//!
//! The model is the air as three layers of particles: Rayleigh (the blue of the sky), Mie (haze) and
//! ozone (which takes the red out of a low sun's light, and so keeps a sunset's sky blue overhead).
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

use bytemuck::{Pod, Zeroable};

use crate::profiler::Profiler;
use crate::tracer::{STORAGE_READ, buffer_binding, layout_entry};

/// The tables' sizes. Keep in step with `atmosphere_model.wgsl`.
pub const TRANSMITTANCE_SIZE: (u32, u32) = (256, 64);
pub const MULTISCATTER_SIZE: u32 = 32;
pub const SKY_VIEW_SIZE: (u32, u32) = (192, 108);
pub const GROUND_SKY_SIZE: (u32, u32) = (64, 32);
pub const AERIAL_SIZE: u32 = 32;
/// Words of the sky's cumulative distribution: the rows', each row's texels', then the total.
pub const SKY_CDF_WORDS: u64 =
    (GROUND_SKY_SIZE.1 + GROUND_SKY_SIZE.1 * GROUND_SKY_SIZE.0 + 1) as u64;

/// The least height above the ground that the tables are made for, in metres.
const MIN_CAMERA_HEIGHT: f64 = 0.5;

/// The home Planet's radius at sea level, ADR 0015: 100 km (it was 320 km, ADR 0008). A run of
/// another radius sets it with `set_planet_radius`.
pub const PLANET_RADIUS_M: f32 = 100_000.0;

/// One setting of the art direction's tint on the physical tables (#53, your decision of
/// 2026-11-18): the air is Hillaire's, and this is what the look adds to the light of the sky and
/// of the air between the camera and a surface. It is not physical, and it is in the tables, so both
/// views read the same tinted sky and the same tinted haze from the same functions (`sky.wgsl`) and
/// the Reference still matches Primary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TintKey {
    /// What the sky's radiance is multiplied by at the horizon and at the zenith (linear RGB), and
    /// between them by a smoothstep of the sine of the elevation (a soft, wide gradient). Below the
    /// horizon it is the horizon's. It applies to the sky seen by the camera, to the sun-free sky
    /// that surfaces see (so the light that bounces off the sky is tinted too), and to the light the
    /// air adds along a camera ray to a surface (by that ray's elevation).
    pub sky_horizon: [f32; 3],
    pub sky_zenith: [f32; 3],
    /// An extra haze on the camera ray to a surface: the distance in metres at which a horizontal
    /// ray at the ground is half faded (optical depth ln 2). The density per metre at the ground is
    /// derived from it, [`haze_height`](Self::haze_height) and the Planet's radius, so the look's
    /// visibility does not depend on the radius (#422 review). 0 for none.
    pub haze_visibility: f32,
    /// How far the tinted light is taken toward the grey of the same luminance, 0 to 1: 0 is the
    /// tint's own colours, and more is paler, milkier, more pastel. It applies wherever the tint
    /// does.
    pub pastel: f32,
    /// The scale height of the extra haze above the ground, in metres: its density falls off as
    /// `exp(-h / haze_height)` with altitude `h`. At or under 0 the haze is uniform with height,
    /// as it was before #422.
    pub haze_height: f32,
    /// How far the far haze turns from the sky's warm near colour to the key's
    /// [`haze_far`](Self::haze_far) chroma (of the same luminance), 0 to 1: 0 fades to the sky in
    /// the ray's direction (as before #422), and more leans cool with distance, like aerial
    /// perspective.
    pub haze_cool: f32,
    /// The far haze's colour (linear RGB, scaled to the near colour's luminance before mixing),
    /// per time-of-day key: violet and lilac at night and dusk, pale blue-violet by day.
    pub haze_far: [f32; 3],
}

impl TintKey {
    /// No tint: the physical tables.
    pub const NONE: TintKey = TintKey {
        sky_horizon: [1.0; 3],
        sky_zenith: [1.0; 3],
        haze_visibility: 0.0,
        pastel: 0.0,
        haze_height: 0.0,
        haze_cool: 0.0,
        haze_far: [1.0; 3],
    };

    fn lerp(self, other: TintKey, t: f32) -> TintKey {
        let mix3 = |a: [f32; 3], b: [f32; 3]| std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t);
        TintKey {
            sky_horizon: mix3(self.sky_horizon, other.sky_horizon),
            sky_zenith: mix3(self.sky_zenith, other.sky_zenith),
            haze_visibility: self.haze_visibility
                + (other.haze_visibility - self.haze_visibility) * t,
            pastel: self.pastel + (other.pastel - self.pastel) * t,
            haze_height: self.haze_height + (other.haze_height - self.haze_height) * t,
            haze_cool: self.haze_cool + (other.haze_cool - self.haze_cool) * t,
            haze_far: mix3(self.haze_far, other.haze_far),
        }
    }

    /// The extra haze's density per metre at the ground for a Planet of radius `ground_radius`,
    /// derived from [`haze_visibility`](Self::haze_visibility) and
    /// [`haze_height`](Self::haze_height): the same visibility at every radius (#422 review).
    pub fn haze_per_metre(&self, ground_radius: f32) -> f32 {
        if self.haze_visibility <= 0.0 {
            return 0.0;
        }
        haze_ground_density(
            f64::from(self.haze_visibility),
            f64::from(self.haze_height),
            f64::from(ground_radius),
        ) as f32
    }
}

/// The tint by the time of day (your direction of 2026-11-18: more violet, mauve and purple
/// when it is dark, hazier and more orange in the sun): five settings at five heights of the sun,
/// blended between by a smoothstep of the sun's elevation, so nothing pops as the sun moves. The
/// sun's elevation is the one number that picks the setting, so it is a function of the frame's
/// sun alone, and the tables (which are the same in both views) hold it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint {
    /// The settings at [`Tint::ELEVATIONS`]: night, dusk, hero light B's sun, the afternoon and midday.
    pub keys: [TintKey; 5],
}

impl Tint {
    /// The sun's elevations of the settings, in degrees: at or under the first it is night (violet),
    /// at the second dusk (mauve), at the third hero light B's sun (the gradient's mauve and peach),
    /// at the fourth the afternoon, and at or over the fifth midday (a hazy, light orange).
    pub const ELEVATIONS: [f32; 5] = [-8.0, 0.0, 8.0, 28.0, 60.0];

    /// No tint: the physical tables.
    pub const NONE: Tint = Tint::constant(TintKey::NONE);

    /// The same setting at every height of the sun.
    pub const fn constant(key: TintKey) -> Tint {
        Tint { keys: [key; 5] }
    }

    /// The setting for a sun whose cosine with the up is `mu_s`: continuous in it.
    pub fn at(&self, mu_s: f32) -> TintKey {
        let elevation = mu_s.clamp(-1.0, 1.0).asin().to_degrees();
        let e = Self::ELEVATIONS;
        if elevation <= e[0] {
            return self.keys[0];
        }
        for i in 0..4 {
            if elevation <= e[i + 1] {
                let x = (elevation - e[i]) / (e[i + 1] - e[i]);
                return self.keys[i].lerp(self.keys[i + 1], x * x * (3.0 - 2.0 * x));
            }
        }
        self.keys[4]
    }
}

/// The picked hero haze layer (#422, pick D on 2026-12-16): a 1 km exponential layer of the extra
/// haze whose ground visibility at midday is 18 km, with the time-of-day keys' visibilities scaled
/// from that (night x1.35, dusk x1.30, hero 8 degrees x1.20, afternoon x1.08, midday x1.00). The
/// density is derived from the visibility and the Planet's radius (`TintKey::haze_per_metre`), so
/// the look is the same at every radius (#422 review).
const HERO_HAZE_HEIGHT: f32 = 1_000.0;
const HERO_HAZE_COOL: f32 = 0.75;
const HERO_HAZE_VISIBILITIES: [f32; 5] = [24_300.0, 23_400.0, 21_600.0, 19_440.0, 18_000.0];

/// The far haze chromas per time-of-day key (#422 review): violet and lilac at night and dusk,
/// pale blue-violet by day (R > G keeps night and dusk out of azure/slate).
const HAZE_FAR_NIGHT: [f32; 3] = [1.05, 0.90, 1.20];
const HAZE_FAR_DUSK: [f32; 3] = [1.15, 0.87, 1.18];
const HAZE_FAR_DAY: [f32; 3] = [0.86, 1.0, 1.42];

/// The hero tint (see [`Atmosphere::HERO`]). The look is hazy, soft and pastel (the direction of
/// 2026-11-18): every setting takes its colours part of the way to grey, lifting them toward
/// white. Since the pick of #422 (D, 2026-12-16) the extra haze is a 1 km exponential layer whose
/// ground half-fade at midday is 18 km (clearer air than the old 1/160 per metre uniform haze),
/// with the time-of-day keys' visibilities from the look board and a far colour that leans toward
/// violet and lilac at night and dusk and pale blue-violet by day.
const HERO_TINT: Tint = Tint {
    keys: [
        // Night: the sky and the haze lean violet, a pastel violet and lilac. Set by eye on the
        // look-dev sheet's time-of-day strip (the physical sky is a dim blue-grey). Haze ground
        // visibility 24.3 km (x1.35 of midday); its far colour is lilac, not azure.
        TintKey {
            sky_horizon: [1.0, 0.45, 1.8],
            sky_zenith: [0.5, 0.25, 1.2],
            haze_visibility: HERO_HAZE_VISIBILITIES[0],
            pastel: 0.35,
            haze_height: HERO_HAZE_HEIGHT,
            haze_cool: HERO_HAZE_COOL,
            haze_far: HAZE_FAR_NIGHT,
        },
        // Dusk: pastel mauve and purple. Haze ground visibility 23.4 km (x1.30 of midday); its far
        // colour is a violet-mauve.
        TintKey {
            sky_horizon: [1.8, 0.85, 1.7],
            sky_zenith: [0.8, 0.45, 1.15],
            haze_visibility: HERO_HAZE_VISIBILITIES[1],
            pastel: 0.38,
            haze_height: HERO_HAZE_HEIGHT,
            haze_cool: HERO_HAZE_COOL,
            haze_far: HAZE_FAR_DUSK,
        },
        // Hero light B's sun (8 degrees): warmer at the horizon, and bluer overhead, than the air
        // makes it (an 8-degree sun on a thick shell of air gives a pale, cool sky where the
        // gradient was mauve). Fitted to the gradient before the soft, pastel look; the pastel is
        // set by eye. Haze ground visibility 21.6 km (x1.20 of midday).
        TintKey {
            sky_horizon: [1.916, 0.928, 0.687],
            sky_zenith: [0.769, 0.714, 1.206],
            haze_visibility: HERO_HAZE_VISIBILITIES[2],
            pastel: 0.3,
            haze_height: HERO_HAZE_HEIGHT,
            haze_cool: HERO_HAZE_COOL,
            haze_far: HAZE_FAR_DAY,
        },
        // The afternoon: a warm, hazy sky, not a clear blue one. Haze ground visibility 19.44 km
        // (x1.08 of midday).
        TintKey {
            sky_horizon: [4.2, 1.8, 0.7],
            sky_zenith: [3.8, 1.5, 0.65],
            haze_visibility: HERO_HAZE_VISIBILITIES[3],
            pastel: 0.2,
            haze_height: HERO_HAZE_HEIGHT,
            haze_cool: HERO_HAZE_COOL,
            haze_far: HAZE_FAR_DAY,
        },
        // Midday: a light, hazy orange, peach and apricot, with the most haze. Ground visibility
        // 18 km.
        TintKey {
            sky_horizon: [5.0, 2.1, 0.8],
            sky_zenith: [5.0, 1.8, 0.65],
            haze_visibility: HERO_HAZE_VISIBILITIES[4],
            pastel: 0.15,
            haze_height: HERO_HAZE_HEIGHT,
            haze_cool: HERO_HAZE_COOL,
            haze_far: HAZE_FAR_DAY,
        },
    ],
};

/// The night sky's own light (#203): what the air shows when the sun's glow has gone, which the
/// physical model leaves black. The art direction wants lilac, violet and mauve when it is dark, not
/// a physical dark blue, so the night has a floor: a soft gradient, as much of it as the sky's
/// night level ([`AtmosphereView::night_level`]) says, added to the sky and to the haze that far
/// ground fades into. Both views read it from the tables, as they read the tint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NightFloor {
    /// The floor's radiance at the horizon and at the zenith (linear RGB, in the units of the sun's
    /// light on a surface), and between them by a smoothstep of the sine of the elevation, as the
    /// tint is.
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

/// The hero night floor: a pastel lilac, brighter and mauve at the horizon, where the haze is, and
/// a deeper violet overhead. Set by eye on the look-dev sheet's night shots, with the moon's light
/// (`daylight::MOON_LIGHT`) and the exposure that settles on them.
const HERO_NIGHT_FLOOR: NightFloor = NightFloor {
    horizon: [0.040, 0.026, 0.062],
    zenith: [0.012, 0.007, 0.030],
};

/// One key of the look sheet's 50% warm haze (#469): the hero tint's sky multipliers halfway to
/// identity (`[1, 1, 1]`), the pastel factor halved, the haze density halved by doubling the
/// visibility (the haze's ground density scales as `1 / visibility`; the 100 km Planet's
/// curvature makes the exact density differ slightly from half), and its height (1 km), cool blend
/// and far chroma as today's.
const fn half_hero_key(key: TintKey) -> TintKey {
    TintKey {
        sky_horizon: [
            (1.0 + key.sky_horizon[0]) * 0.5,
            (1.0 + key.sky_horizon[1]) * 0.5,
            (1.0 + key.sky_horizon[2]) * 0.5,
        ],
        sky_zenith: [
            (1.0 + key.sky_zenith[0]) * 0.5,
            (1.0 + key.sky_zenith[1]) * 0.5,
            (1.0 + key.sky_zenith[2]) * 0.5,
        ],
        haze_visibility: key.haze_visibility * 2.0,
        pastel: key.pastel * 0.5,
        haze_height: key.haze_height,
        haze_cool: key.haze_cool,
        haze_far: key.haze_far,
    }
}

/// The look sheet's "warm haze kept" tint (#469): the hero tint at 50% strength at every time of
/// day (see [`half_hero_key`]), with no night floor (that stays off in the research light).
const RESEARCH_D_TINT: Tint = Tint {
    keys: [
        half_hero_key(HERO_TINT.keys[0]),
        half_hero_key(HERO_TINT.keys[1]),
        half_hero_key(HERO_TINT.keys[2]),
        half_hero_key(HERO_TINT.keys[3]),
        half_hero_key(HERO_TINT.keys[4]),
    ],
};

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
    /// The look's tint on the sky and the haze (see [`Tint`]).
    pub tint: Tint,
    /// The night sky's own light (see [`NightFloor`]).
    pub night_floor: NightFloor,
}

impl Atmosphere {
    /// The Planet's air at the home 100 km, as the model makes it with no tint, tuned towards
    /// hero light B's look: the horizon-to-zenith colours, the warmth of the sun on the ground and
    /// the depth of the haze of the gradient it replaces (the look-dev sheet shows the two side
    /// by side). It is the approved 320 km air scaled to the home radius (#397): every length in
    /// the air is scaled by `r / 320 km` and every scattering coefficient by its inverse, so the
    /// optical depths, the halo's thickness relative to the Planet and the sunset's reddening stay
    /// the same at every radius from 50 to 200 km. A white sun above the air; Earth's Rayleigh
    /// colours to within 40 % (blue-ish, a little redder than Earth's), a scale height of 19.7 km
    /// at 320 km (6 156 m at home), and almost no ozone; and, in place of Mie's thin high haze, a
    /// dense layer 35 m thick at 320 km (10.94 m at home) whose extinction is the gradient's
    /// 1/300 per metre at the ground. Found by `tune` in `tests/atmosphere.rs`.
    pub const PHYSICAL: Atmosphere = Atmosphere {
        ground_radius: PLANET_RADIUS_M,
        top_height: 31_250.0,
        rayleigh: [27.2e-6, 48.0e-6, 83.2e-6],
        rayleigh_height: 6_156.25,
        mie_scattering: [8.96e-3, 8.96e-3, 8.96e-3],
        mie_absorption: [0.96e-3, 0.96e-3, 0.96e-3],
        mie_height: 10.9375,
        mie_g: 0.0,
        ozone: [0.1824e-6, 0.5248e-6, 0.02368e-6],
        ozone_height: 7_812.5,
        ozone_half_width: 4_687.5,
        sun_light: [4.87, 4.87, 4.87],
        ground_albedo: [0.5, 0.5, 0.5],
        observer_height: 2.0,
        tint: Tint::NONE,
        night_floor: NightFloor::NONE,
    };

    /// The air of hero light B: [`Atmosphere::PHYSICAL`] with your tint (see [`Tint`]), which
    /// by the hero sun reads like the gradient and haze of #148 and #202, softer and paler (the
    /// look-dev sheet shows today's gradient, the untinted air and this).
    pub const HERO: Atmosphere = Atmosphere {
        tint: HERO_TINT,
        night_floor: HERO_NIGHT_FLOOR,
        ..Self::PHYSICAL
    };

    /// The look sheet's research air (#469, research #465): [`Atmosphere::PHYSICAL`] without the
    /// hero tint or night floor, with Hillaire's Earth Rayleigh coefficients (per metre:
    /// `5.802e-6, 13.558e-6, 33.1e-6`, scale height 8 km; the ratio 1 : 2.34 : 5.7), one thin Mie
    /// haze layer (scattering `3.996e-6`, absorption `4.4e-6`, scale height 1.2 km, `mie_g = 0.77`)
    /// in place of the dense 10.9 m isotropic Mie layer, and the white sun at 4.87 U. The ozone and
    /// top height stay those of the home 100 km planet in [`Atmosphere::PHYSICAL`]; `at_radius`
    /// still scales every length and coefficient for another radius. **Look-dev only** (#469).
    pub const RESEARCH_B: Atmosphere = Atmosphere {
        rayleigh: [5.802e-6, 13.558e-6, 33.1e-6],
        rayleigh_height: 8_000.0,
        mie_scattering: [3.996e-6, 3.996e-6, 3.996e-6],
        mie_absorption: [4.4e-6, 4.4e-6, 4.4e-6],
        mie_height: 1_200.0,
        mie_g: 0.77,
        tint: Tint::NONE,
        night_floor: NightFloor::NONE,
        ..Self::PHYSICAL
    };

    /// The look sheet's "warm haze kept" air (#469): [`Atmosphere::RESEARCH_B`] plus today's 1 km
    /// tinted haze layer at 50% strength and the hero sky tint halfway to identity (`RESEARCH_D_TINT`).
    /// **Look-dev only**.
    pub const RESEARCH_D: Atmosphere = Atmosphere {
        tint: RESEARCH_D_TINT,
        ..Self::RESEARCH_B
    };

    /// The same air on a Planet of `radius_m` radius (metres at sea level, #397): every length
    /// that is a property of the air scales with the radius and every scattering and absorption
    /// coefficient with its inverse, so the optical depths and the air's thickness relative to the
    /// Planet are the same at every radius. The extra haze's visibility is already derived from
    /// the ground radius (`TintKey::haze_per_metre`), so the tint stays as it is.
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
            ozone: self.ozone.map(|c| c * inv),
            ozone_height: self.ozone_height * k,
            ozone_half_width: self.ozone_half_width * k,
            ..*self
        }
    }

    /// The air's extinction (scattering and absorption) at height `h` metres, per colour channel.
    pub fn extinction(&self, h: f64) -> [f64; 3] {
        let dens_r = (-h / f64::from(self.rayleigh_height)).exp();
        let dens_m = (-h / f64::from(self.mie_height)).exp();
        let dens_o = (1.0
            - (h - f64::from(self.ozone_height)).abs() / f64::from(self.ozone_half_width))
        .max(0.0);
        std::array::from_fn(|c| {
            f64::from(self.rayleigh[c]) * dens_r
                + f64::from(self.mie_scattering[c] + self.mie_absorption[c]) * dens_m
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
}

impl AtmosphereView {
    /// The cosine of the sun's angle from the zenith.
    pub fn mu_s(&self) -> f32 {
        let [ux, uy, uz] = self.up;
        let [sx, sy, sz] = self.sun_direction;
        (ux * sx + uy * sy + uz * sz).clamp(-1.0, 1.0)
    }
}

/// The sky's horizontal irradiance over pi, per colour channel, in U (the units of the sky's
/// radiance), from the 64 x 32 sun-free table rows (`TableId::SunFreeSkyClear`, row-major from
/// the horizon row j = 0 at mu = 0.5/32 to the zenith row j = 31 at mu = 31.5/32). Each row has
/// 64 equal azimuth steps over pi, mirrored, so a texel's solid-angle share is `pi / 1024` and
/// `E / pi = (1 / 1024) * sum(luma * mu)`; a uniform sky of radiance 1 gives 1. Pure, for the
/// light-driven exposure of the look sheet (#469).
pub fn sky_horizontal_illuminance_over_pi(rows: &[[f32; 3]]) -> [f32; 3] {
    const W: usize = GROUND_SKY_SIZE.0 as usize;
    const H: usize = GROUND_SKY_SIZE.1 as usize;
    let mut sum = [0.0f64; 3];
    if rows.len() == W * H {
        for j in 0..H {
            let mu = (j as f64 + 0.5) / H as f64;
            for row in &rows[j * W..(j + 1) * W] {
                for c in 0..3 {
                    sum[c] += f64::from(row[c]) * mu;
                }
            }
        }
    }
    sum.map(|v| (v / 1024.0) as f32)
}

/// The pale blue-violet the day keys' far haze leans to (#422), scaled to a luminance of 1 so
/// that it keeps the near colour's brightness: `dot(chroma, luminance) = 1.00056`.
pub const HAZE_FAR_BLUE_VIOLET: [f32; 3] = [0.86, 1.0, 1.42];

/// The sine of the elevation over which the far haze blends from the sky at the horizon to its
/// full cool colour (#422 review): no cooler line is left where far ground and clouds meet the
/// sky at the horizon.
pub const HAZE_HORIZON_SOFT: f32 = 0.08;

/// Luminance of a linear RGB colour, as the haze's far colour is matched to its near colour.
pub fn haze_luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// How much of the far haze's cool colour shows at a ray whose cosine with the local up is `mu`:
/// 0 at the horizon (the far haze is the sky there, so no line is left between earth and sky) and
/// 1 from [`HAZE_HORIZON_SOFT`] radians of elevation up or down.
pub fn haze_horizon_weight(mu: f32) -> f32 {
    let x = (mu.abs() / HAZE_HORIZON_SOFT).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The far colour of the extra haze (#422): `near` taken `cool` of the way to `far_chroma` of the
/// same luminance, blended to `near` at the horizon by [`haze_horizon_weight`]. At `cool` 0 or on
/// the horizon it is `near`, so the haze fades to the sky behind it.
pub fn haze_far_colour(near: [f32; 3], cool: f32, far_chroma: [f32; 3], mu: f32) -> [f32; 3] {
    let lum = haze_luminance(near);
    let chroma_lum = haze_luminance(far_chroma).max(1e-6);
    let weight = cool * haze_horizon_weight(mu);
    std::array::from_fn(|c| near[c] + (far_chroma[c] * (lum / chroma_lum) - near[c]) * weight)
}

/// The extra haze's added light along a ray of extra optical depth `tau` whose cosine with the
/// local up is `mu` (#422): the source colour runs from the warm `near` colour at the camera to
/// the cooler `haze_far_colour` deeper in the layer, integrated in closed form:
/// `far (1 - e^-tau) + (near - far) tau e^-tau`.
pub fn haze_added_colour(
    near: [f32; 3],
    cool: f32,
    far_chroma: [f32; 3],
    mu: f32,
    tau: f64,
) -> [f32; 3] {
    let far = haze_far_colour(near, cool, far_chroma, mu);
    let e = (-tau).exp() as f32;
    let tau = tau as f32;
    std::array::from_fn(|c| far[c] * (1.0 - e) + (near[c] - far[c]) * tau * e)
}

/// The compressed complementary error function `erfcx(x) = exp(x^2) erfc(x)` for `x >= 0`, from
/// Numerical Recipes' `erfc` approximation (relative error about 1e-7), without the overflowing
/// `exp(x^2)`. The CPU twin of `erfcx` in `atmosphere_model.wgsl`.
pub fn erfcx(x: f64) -> f64 {
    let x = x.max(0.0);
    let t = 2.0 / (2.0 + x);
    let poly = -1.26551223
        + t * (1.00002368
            + t * (0.37409196
                + t * (0.09678418
                    + t * (-0.18628806
                        + t * (0.27886807
                            + t * (-1.13520398
                                + t * (1.48851587 + t * (-0.82215223 + t * 0.17087277))))))));
    t * poly.exp()
}

fn haze_radius_at(r: f64, mu: f64, t: f64) -> f64 {
    let s = (1.0 - mu * mu).max(0.0).sqrt();
    (r * mu + t).hypot(r * s)
}

/// The extra haze's column along the straight ray from distance `a` to `b` from a camera of radius
/// `r` whose direction has cosine `mu` with the local up, for a layer of scale height `height`
/// metres (#422): `integral exp(-h/H) ds`. Closed form, no marching: the height is a quadratic
/// in the ray's distance (to the second order of the sphere's geometry) and the integral is
/// evaluated by `erfcx`; at `height <= 0` the density is uniform and the column is `b - a`.
/// `ground_radius` is the radius of the ground. The CPU twin of `haze_layer_integral` in
/// `atmosphere_model.wgsl`.
pub fn haze_layer_integral(
    ground_radius: f64,
    r: f64,
    mu: f64,
    a: f64,
    b: f64,
    height: f64,
) -> f64 {
    if b <= a {
        return 0.0;
    }
    if height <= 0.0 {
        return b - a;
    }
    let tangent = -r * mu;
    if tangent > a && tangent < b {
        haze_integral_piece_impl(ground_radius, r, mu, a, tangent, height)
            + haze_integral_piece_impl(ground_radius, r, mu, tangent, b, height)
    } else {
        haze_integral_piece_impl(ground_radius, r, mu, a, b, height)
    }
}

fn haze_integral_piece_impl(
    ground_radius: f64,
    r: f64,
    mu: f64,
    a: f64,
    b: f64,
    height: f64,
) -> f64 {
    let d = b - a;
    if d <= 0.0 {
        return 0.0;
    }
    let (ra, rb) = (haze_radius_at(r, mu, a), haze_radius_at(r, mu, b));
    // Integrate from whichever end is lower (closer to the tangent), outwards: the height then
    // increases monotonically from the dense end.
    let r_low = ra.min(rb);
    let h_low = (r_low - ground_radius).max(0.0);
    if h_low / height > 30.0 {
        return 0.0;
    }
    let s0 = (1.0 - mu * mu).max(0.0).sqrt();
    let sin_low = (r * s0) / r_low;
    let mu_low = (1.0 - sin_low * sin_low).max(0.0).sqrt();
    let c = (sin_low * sin_low) / (2.0 * r_low);
    let a_coef = c / height;
    let b_coef = mu_low / height;
    let exp_h = (-h_low / height).exp();
    if a_coef <= 1e-30 || a_coef * d * d < 1e-3 {
        let bd = b_coef * d;
        if bd < 1e-4 {
            return d * exp_h;
        }
        return exp_h * (1.0 - (-bd).exp()) / b_coef;
    }
    let sqrt_a = a_coef.sqrt();
    let x1 = b_coef / (2.0 * sqrt_a);
    let x2 = x1 + sqrt_a * d;
    let span = a_coef * d * d + b_coef * d;
    let integral =
        (std::f64::consts::PI / (4.0 * a_coef)).sqrt() * (erfcx(x1) - (-span).exp() * erfcx(x2));
    exp_h * integral
}

/// The ground-level density per metre of the extra haze that half-fades a horizontal ray at the
/// ground at `visibility_m` metres: `ln 2` over the layer's column along that ray (#422). With
/// `height_m <= 0` (uniform) it is `ln 2 / visibility_m`.
pub fn haze_ground_density(visibility_m: f64, height_m: f64, ground_radius: f64) -> f64 {
    if height_m <= 0.0 {
        return std::f64::consts::LN_2 / visibility_m;
    }
    let column = haze_layer_integral(
        ground_radius,
        ground_radius,
        0.0,
        0.0,
        visibility_m,
        height_m,
    );
    std::f64::consts::LN_2 / column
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
    tint_horizon: [f32; 4],
    tint_zenith: [f32; 4],
    night_horizon: [f32; 4],
    night_zenith: [f32; 4],
    /// The extra haze's shape (#422): the scale height in metres (x), and how far its far colour
    /// turns to `haze_far` (y).
    haze: [f32; 4],
    /// The extra haze's far colour chroma, per time-of-day key (linear RGB, normalised to the
    /// near luminance in the shader).
    haze_far: [f32; 4],
}

impl Atmosphere {
    pub fn uniform(&self, view: &AtmosphereView) -> AtmosphereUniform {
        let v3 = |c: [f32; 3], w: f32| [c[0], c[1], c[2], w];
        // A camera on or under the ground is held half a metre above it: at exactly the ground's
        // radius the horizon is a degenerate angle and the sky-view table has bands in it.
        let camera_radius =
            (f64::from(self.ground_radius) + view.camera_height.max(MIN_CAMERA_HEIGHT)) as f32;
        // The tint of this sun's height: the same in both views, as the tables hold it.
        let tint = self.tint.at(view.mu_s());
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
            sun_light: v3(self.sun_light, 0.0),
            ground: v3(self.ground_albedo, 0.0),
            tint_horizon: v3(tint.sky_horizon, tint.haze_per_metre(self.ground_radius)),
            tint_zenith: v3(tint.sky_zenith, tint.pastel),
            night_horizon: v3(self.night_floor.horizon, view.night_level),
            night_zenith: v3(self.night_floor.zenith, 0.0),
            haze: [tint.haze_height, tint.haze_cool, 0.0, 0.0],
            haze_far: [tint.haze_far[0], tint.haze_far[1], tint.haze_far[2], 0.0],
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
    aerial_scatter: Table,
    aerial_transmittance: Table,
    /// The cumulative distribution of the sun-free sky's brightness (see `sky.wgsl`).
    cdf: wgpu::Buffer,
    kernels: Kernels,
    /// What the once-only and the slow tables were filled for: the air, and the sun's cosine.
    filled_for: Option<Atmosphere>,
    ground_filled_for: Option<(Atmosphere, u32, u32)>,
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
            aerial_scatter: table_3d(device, "aerial perspective (added)", AERIAL_SIZE),
            aerial_transmittance: table_3d(device, "aerial perspective (let through)", AERIAL_SIZE),
            cdf,
            kernels,
            filled_for: None,
            ground_filled_for: None,
        }
    }

    /// The layout entries of the bindings 11 to 17 of the views' bind groups, which
    /// [`AtmosphereTables::entries`] fills (`sky.wgsl`).
    pub fn layout_entries() -> [wgpu::BindGroupLayoutEntry; 7] {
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
        ]
    }

    /// The bind group entries for [`AtmosphereTables::layout_entries`].
    pub fn entries(&self) -> [wgpu::BindGroupEntry<'_>; 7] {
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
        ]
    }

    /// The tables for `air` seen as `view`, as one timed pass, "atmosphere": the transmittance and
    /// multi-scattering tables only when the air changed, the sun-free sky when the air or the
    /// sun's height did, and the sky-view and aerial perspective tables every time (the camera
    /// moves). `camera` is the buffer of the camera's uniform, whose rays the aerial perspective
    /// volume is of. The uniform is written now, so the pass must be submitted before the next
    /// call.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        camera: &wgpu::Buffer,
        air: &Atmosphere,
        view: &AtmosphereView,
    ) {
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&air.uniform(view)));
        let once = self.filled_for != Some(*air);
        let ground_key = (*air, view.mu_s().to_bits(), view.night_level.to_bits());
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
        // Fifteen vec4s: `Atmo` in atmosphere_model.wgsl (the extra haze's shape and far chroma
        // are the last two).
        assert_eq!(size_of::<AtmosphereUniform>(), 15 * 16);
    }

    #[test]
    fn the_hero_haze_half_fades_at_eighteen_km_at_the_ground_at_midday_at_every_radius() {
        let air = Atmosphere::HERO;
        let key = air.tint.at(Tint::ELEVATIONS[4].to_radians().sin());
        assert_eq!(key.haze_height, HERO_HAZE_HEIGHT);
        assert_eq!(key.haze_cool, HERO_HAZE_COOL);
        for radius in [50_000.0f32, 100_000.0, 200_000.0, 320_000.0] {
            let air = Atmosphere {
                ground_radius: radius,
                ..air
            };
            let r = f64::from(radius);
            let density = f64::from(key.haze_per_metre(radius));
            let height = f64::from(key.haze_height);
            let tau_at =
                |metres: f64| density * haze_layer_integral(r, r, 0.0, 0.0, metres, height);
            let tau = tau_at(18_000.0);
            assert!(
                (tau / std::f64::consts::LN_2 - 1.0).abs() < 0.01,
                "radius {radius} m: tau at 18 km is {tau}, ln 2 is {}",
                std::f64::consts::LN_2
            );
            // A horizontal ray at the ground is half faded at 18 km: nearer is clearer, farther
            // is hazier.
            assert!(
                tau_at(10_000.0) < std::f64::consts::LN_2,
                "radius {radius} m"
            );
            assert!(
                tau_at(30_000.0) > std::f64::consts::LN_2,
                "radius {radius} m"
            );
            let _ = &air;
        }
    }

    #[test]
    fn the_hero_tint_keys_are_the_board_pick_and_derive_their_densities() {
        let air = Atmosphere::HERO;
        let ground = f64::from(air.ground_radius);
        let scales = [1.35, 1.30, 1.20, 1.08, 1.0];
        for (i, scale) in scales.into_iter().enumerate() {
            let key = air.tint.keys[i];
            let want_visibility = 18_000.0 * scale;
            assert!(
                (f64::from(key.haze_visibility) - want_visibility).abs() < 1.0,
                "key {i}: visibility {} against {want_visibility}",
                key.haze_visibility
            );
            assert_eq!(key.haze_height, HERO_HAZE_HEIGHT);
            assert_eq!(key.haze_cool, HERO_HAZE_COOL);
            let want = haze_ground_density(want_visibility, 1_000.0, ground);
            let got = f64::from(key.haze_per_metre(air.ground_radius));
            assert!(
                (got / want - 1.0).abs() < 1e-5,
                "key {i}: density {got} against {want} from the board's formula"
            );
        }
        // Night and dusk lean violet/lilac (R > G, B > R), not azure (where R < G) (#422 review).
        for key in [air.tint.keys[0], air.tint.keys[1]] {
            assert!(
                key.haze_far[0] > key.haze_far[1] && key.haze_far[2] > key.haze_far[0],
                "not violet: {:?}",
                key.haze_far
            );
        }
    }

    #[test]
    fn the_hero_haze_is_thinner_at_three_km_than_at_the_ground() {
        let air = Atmosphere::HERO;
        let key = air.tint.at(Tint::ELEVATIONS[4].to_radians().sin());
        let ground = f64::from(air.ground_radius);
        let height = f64::from(key.haze_height);
        let density = f64::from(key.haze_per_metre(air.ground_radius));
        let horizontal = |altitude: f64| {
            density * haze_layer_integral(ground, ground + altitude, 0.0, 0.0, 15_000.0, height)
        };
        let (low, high) = (horizontal(0.0), horizontal(3_000.0));
        assert!(high > 0.0);
        assert!(
            high < 0.1 * low,
            "the layer at 3 km is not measurably thinner: {high} against {low}"
        );
        // The layer's density falls as exp(-h / 1 km): a short vertical column at 3 km is about
        // e^-3 of one at the ground.
        let vertical =
            |altitude: f64| haze_layer_integral(ground, ground + altitude, 1.0, 0.0, 1.0, height);
        let ratio = vertical(3_000.0) / vertical(0.0);
        assert!(
            (ratio / (-3.0f64).exp() - 1.0).abs() < 0.01,
            "the density ratio at 3 km is {ratio}, e^-3 is {}",
            (-3.0f64).exp()
        );
    }

    #[test]
    fn the_far_haze_is_cooler_than_the_near_haze_and_meets_the_sky_at_the_horizon() {
        let air = Atmosphere::HERO;
        let key = air.tint.at(Tint::ELEVATIONS[4].to_radians().sin());
        // The warm horizon colour of the look (linear RGB): a near ray sees it, a ray that goes
        // deep into the extra haze turns pale blue-violet.
        let warm = key.sky_horizon;
        let (cool, chroma) = (key.haze_cool, key.haze_far);
        let mu = 0.5;
        let blue_over_red = |c: [f32; 3]| c[2] / c[0];
        let near = haze_added_colour(warm, cool, chroma, mu, 0.05);
        let far = haze_added_colour(warm, cool, chroma, mu, 6.0);
        assert!(
            blue_over_red(far) > 2.5 * blue_over_red(near),
            "far {far:?} against near {near:?}"
        );
        let mut last = blue_over_red(near);
        for tau in [0.25, 1.0, 3.0, 6.0] {
            let c = haze_added_colour(warm, cool, chroma, mu, tau);
            let now = blue_over_red(c);
            assert!(
                now > last,
                "the haze did not get cooler with depth {tau}: {c:?}"
            );
            last = now;
        }
        // The far colour keeps the near colour's luminance: it is paler, not darker.
        let far_colour = haze_far_colour(warm, cool, chroma, mu);
        assert!(
            (haze_luminance(far_colour) - haze_luminance(warm)).abs()
                < 0.002 * haze_luminance(warm),
            "{far_colour:?} against {warm:?}"
        );
        // At the horizon the far haze is the sky itself, so no cooler line is left where far
        // ground or clouds meet it; above the soft elevation it is the full cool colour.
        assert_eq!(haze_far_colour(warm, cool, chroma, 0.0), warm);
        assert_eq!(
            haze_far_colour(warm, cool, chroma, HAZE_HORIZON_SOFT),
            far_colour
        );
        assert!(haze_horizon_weight(0.5) == 1.0);
    }

    #[test]
    fn the_shaders_and_the_brick_store_count_voxels_to_the_metre_alike() {
        // sky.wgsl's `AIR_VOXELS_PER_METRE` is the shaders' copy of the one definition (ADR 0007).
        let shader = include_str!("shaders/sky.wgsl");
        assert!(shader.contains(&format!(
            "const AIR_VOXELS_PER_METRE = {:?};",
            brick_store::VOXELS_PER_METRE
        )));
        let model = include_str!("shaders/atmosphere_model.wgsl");
        assert!(model.contains(&format!(
            "const HAZE_HORIZON_SOFT = {:?};",
            HAZE_HORIZON_SOFT
        )));
    }

    #[test]
    fn the_sun_is_whole_at_noon_reddened_at_the_horizon_and_gone_at_night() {
        let air = Atmosphere::HERO;
        let noon = air.sun_transmittance(2.0, 1.0);
        let low = air.sun_transmittance(2.0, 0.139);
        let night = air.sun_transmittance(2.0, -0.2);
        // Overhead the air lets most of it through, and the most of the red.
        assert!(
            noon[0] > 0.7 && noon[0] > noon[1] && noon[1] > noon[2],
            "{noon:?}"
        );
        // Low, less of every colour, and the blue the least: the sun is redder.
        for c in 0..3 {
            assert!(low[c] < noon[c], "{c}: {low:?} {noon:?}");
        }
        assert!(
            low[0] / low[2] > 2.0 * noon[0] / noon[2],
            "{low:?} {noon:?}"
        );
        assert_eq!(night, [0.0; 3]);
    }

    #[test]
    fn the_air_scales_with_the_radius_so_the_same_sky_holds_at_50_100_and_200_km() {
        let home = Atmosphere::HERO;
        for radius in [50_000.0f32, 100_000.0, 200_000.0] {
            let air = home.at_radius(radius);
            let k = radius / PLANET_RADIUS_M;
            assert_eq!(air.ground_radius, radius);
            // The air's thickness relative to the Planet is the approved sky's at every radius,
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
                (haze_luminance(noon) - haze_luminance(home_noon)).abs() < 1e-3,
                "{radius} m: {noon:?} against {home_noon:?}"
            );
            assert!(
                low[0] / low[2] > 1.9 * noon[0] / noon[2],
                "{radius} m: {low:?} {noon:?}"
            );
        }
    }

    #[test]
    fn the_sun_is_bright_just_above_the_horizon_and_gone_just_below_it() {
        let air = Atmosphere::HERO;
        let above = air.sun_transmittance(2.0, 0.01);
        let below = air.sun_transmittance(2.0, -0.01);
        assert!(above[0] > 0.0, "{above:?}");
        assert_eq!(below, [0.0; 3]);
    }

    #[test]
    fn the_research_air_is_earths_rayleigh_and_one_thin_haze_with_no_tint() {
        let air = Atmosphere::RESEARCH_B;
        assert_eq!(air.rayleigh, [5.802e-6, 13.558e-6, 33.1e-6]);
        assert_eq!(air.rayleigh_height, 8_000.0);
        assert_eq!(air.mie_scattering, [3.996e-6; 3]);
        assert_eq!(air.mie_absorption, [4.4e-6; 3]);
        assert_eq!(air.mie_height, 1_200.0);
        assert_eq!(air.mie_g, 0.77);
        assert_eq!(air.sun_light, [4.87; 3]);
        assert_eq!(air.tint, Tint::NONE);
        assert_eq!(air.night_floor, NightFloor::NONE);
        // The home planet's ozone and top stay, and the dense isotropic Mie layer is gone.
        assert_eq!(air.ozone, Atmosphere::PHYSICAL.ozone);
        assert_eq!(air.top_height, Atmosphere::PHYSICAL.top_height);
        assert_ne!(air.mie_g, Atmosphere::PHYSICAL.mie_g);
        // Rayleigh's Earth ratio is 1 : 2.34 : 5.7.
        assert!((air.rayleigh[1] / air.rayleigh[0] - 2.336_78).abs() < 1e-4);
        assert!((air.rayleigh[2] / air.rayleigh[0] - 5.704_93).abs() < 1e-4);
    }

    #[test]
    fn the_warm_haze_variant_is_half_of_todays_tint_and_haze() {
        let d = Atmosphere::RESEARCH_D;
        let b = Atmosphere::RESEARCH_B;
        let hero = Atmosphere::HERO;
        assert_eq!(d.night_floor, NightFloor::NONE);
        assert_eq!(d.rayleigh, b.rayleigh);
        assert_eq!(d.mie_g, b.mie_g);
        assert_eq!(d.mie_height, b.mie_height);
        for i in 0..5 {
            let hk = hero.tint.keys[i];
            let dk = d.tint.keys[i];
            for c in 0..3 {
                assert!(
                    (dk.sky_horizon[c] - (1.0 + hk.sky_horizon[c]) * 0.5).abs() < 1e-6,
                    "key {i} horizon channel {c}"
                );
                assert!(
                    (dk.sky_zenith[c] - (1.0 + hk.sky_zenith[c]) * 0.5).abs() < 1e-6,
                    "key {i} zenith channel {c}"
                );
            }
            assert!((dk.pastel - hk.pastel * 0.5).abs() < 1e-6);
            assert!((dk.haze_visibility - hk.haze_visibility * 2.0).abs() < 1e-3);
            assert_eq!(dk.haze_height, 1_000.0);
            assert_eq!(dk.haze_cool, 0.75);
            assert_eq!(dk.haze_far, hk.haze_far);
        }
        // At noon the tint is halfway between identity and today's, so not identity and not today.
        assert_ne!(d.tint.keys[4].sky_horizon, [1.0; 3]);
        assert_ne!(d.tint.keys[4].sky_horizon, hero.tint.keys[4].sky_horizon);
    }

    #[test]
    fn the_sky_illuminance_integrates_a_uniform_sky_to_one_over_pi() {
        let rows = vec![[1.0f32, 1.0, 1.0]; 64 * 32];
        let got = sky_horizontal_illuminance_over_pi(&rows);
        for c in got {
            assert!((c - 1.0).abs() < 1e-5, "{got:?}");
        }
        // A red-only sky stays red; scaling the sky scales the illuminance.
        let red = vec![[2.0f32, 0.0, 0.0]; 64 * 32];
        let got = sky_horizontal_illuminance_over_pi(&red);
        assert!((got[0] - 2.0).abs() < 1e-5 && got[1] == 0.0 && got[2] == 0.0);
        // A wrong-size table gives zero rather than reading past the rows.
        assert_eq!(
            sky_horizontal_illuminance_over_pi(&[[1.0; 3]; 10]),
            [0.0; 3]
        );
        // Only the horizon row lit: its mu is 0.5/32, and 64 texels / 1024 = 1/16, so 1/1024.
        let mut low = vec![[0.0f32; 3]; 64 * 32];
        for row in &mut low[..64] {
            *row = [8.0, 0.0, 0.0];
        }
        let got = sky_horizontal_illuminance_over_pi(&low);
        assert!((got[0] - 8.0 * 0.5 / 32.0 / 16.0).abs() < 1e-6, "{got:?}");
    }
}
