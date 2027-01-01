//! The Camera exposure (#486, `docs/look.md`): how far the camera opens, from the light there is.
//!
//! The setting comes from the sun's and the sky's light on level ground, not from the pixels:
//! `L_ref = 0.18 (E_sun sin(elevation) + E_sky) / π`, `EV100 = log2(L_ref 100 / 12.5) - 0.5`.
//! The pixels only trim it, up to [`trim_up_stops`] up and [`TRIM_DOWN_STOPS`] down (`post.wgsl`, whose
//! twin is [`exposure_window`]). Where the sky does not reach the camera, the setting moves to the night
//! limit by the share of the sky it sees ([`daylight_weight`]).
//!
//! The sky's light is a table over the sun's elevation and the air's haze, made once on the CPU
//! from the same air model as `shaders/atmosphere.wgsl` (transmittance, multiple scattering and the
//! sun-free sky), so that no frame reads anything back from the GPU.

use std::f64::consts::PI;
use std::sync::OnceLock;

use crate::atmosphere::{Atmosphere, DAWN_HAZE};

/// The radiance of 1 U (the sun's light is in these: a surface's radiance as a multiple of its
/// colour), in cd/m².
pub const CD_PER_M2_PER_U: f32 = 7_200.0;
/// The stops taken off the metered EV100: the picture is half a stop brighter than a meter's.
pub const EV100_COMPENSATION: f32 = 0.5;
/// The night limit: the camera never opens past this EV100, so a darker scene is darker.
pub const NIGHT_LIMIT_EV100: f32 = -2.0;
/// The most the camera closes, in EV100.
pub const EV100_CEILING: f32 = 15.6;
/// How far the pixels may open the camera past the light's setting, in stops. Dense shade takes
/// far more than daylight does: at 2.5 the floor under trees stayed near black at noon (#486).
pub const TRIM_UP_STOPS: f32 = 5.0;
/// The same once the sun is down. With the day's 5 stops, dusk under dense trees came out brighter
/// than noon and night looked like the day's shade (#486, picked by eye).
pub const TRIM_UP_NIGHT_STOPS: f32 = 3.5;
/// The sun's elevations, in degrees, between which the one goes over to the other: the whole
/// night's at the first, the whole day's at the second (the Golden hour of the look sheet).
pub const TRIM_UP_FADE_DEGREES: [f32; 2] = [3.0, 6.0];
/// How far the pixels may close the camera below the light's setting, in stops.
pub const TRIM_DOWN_STOPS: f32 = 2.5;
/// The EV100 of clear air with the sun overhead: the setting for the Planet's sunlit face.
pub const SUNLIT_FACE_EV100: f32 = 15.0;
/// The share of the sky (`post.wgsl`'s probe) at which the camera counts itself fully outdoors.
/// Under this it goes over to the night limit, smoothly, down to none at all.
pub const OPEN_SKY_SHARE: f32 = 0.25;
/// The share of the probe's rays that end in foliage at which the camera counts itself under a
/// canopy (#621): not at all up to the first, so that a tree by an open view changes nothing, and
/// fully from the second.
pub const CANOPY_SHARE: [f32; 2] = [0.2, 0.55];
/// The stops the camera opens further under a canopy by the Moon (#621): the forest floor is dim,
/// with trunks and the ground close by just visible. With no Moon there are none, so it stays
/// nearly black. The highlights still hold the camera to 4 stops over the night limit for a lamp
/// (`post.wgsl` `exposure_adapt`), so more than this changes nothing.
pub const CANOPY_MOON_STOPS: f32 = 4.0;
/// The stops it opens further under a canopy at the Golden hour, by day (#621): deep shade a
/// little brighter.
pub const CANOPY_GOLDEN_STOPS: f32 = 0.35;

/// The most light is multiplied by before it is stored ([`pre_exposure_stops`]), as a power of
/// two: what the brightest Material gives (12 U) is still far under half a float's end (65504).
pub const PRE_EXPOSURE_MAX_STOPS: u32 = 10;

/// The greatest value of a half float.
const HALF_MAX: f32 = 65_504.0;
/// The greatest glint scale of a water body (`water_waves.wgsl`), which the sun's disc in a
/// mirror is multiplied by.
const DISC_GLINT_MAX: f32 = 1.0;

/// **Pre-exposure** (#488): every half-float image that holds light stores it multiplied by two to
/// this power, and every read of one divides by it, so that moonlight (some millionths of a U off a dim surface) is not lost in the
/// steps of a half float. It is the whole stops of the camera's setting for `ev100` (the light's,
/// not the pixels' trim), never under 0, so that by day nothing changes, and never over
/// [`PRE_EXPOSURE_MAX_STOPS`]. A look with no atmosphere (`ev100` none) has no physical unit and
/// is stored as it is.
///
/// It also leaves room for the brightest thing a frame can hold, the key light's disc as a water
/// mirror shows it (`key_radiance` on a surface that faces it, over the solid angle of a disc of
/// `key_angular_radius`): at dusk that is thousands of U while the camera is already open, and it
/// is not to be clipped.
///
/// This is the one place that defines the scale.
pub fn pre_exposure_stops(
    ev100: Option<f32>,
    key_radiance: [f32; 3],
    key_angular_radius: f32,
) -> u32 {
    let Some(ev100) = ev100 else {
        return 0;
    };
    let wanted = exposure_stops_for_ev100(ev100)
        .floor()
        .clamp(0.0, PRE_EXPOSURE_MAX_STOPS as f32);
    let disc = key_radiance.into_iter().fold(0.0, f32::max) * DISC_GLINT_MAX
        / (2.0 * (1.0 - key_angular_radius.cos()).max(1e-6));
    let room = (HALF_MAX / disc.max(1.0)).log2().floor().max(0.0);
    wanted.min(room) as u32
}

/// What light is multiplied by when it is stored, at `stops` of pre-exposure. A power of two, so
/// that multiplying and dividing by it are exact.
pub fn pre_exposure_scale(stops: u32) -> f32 {
    (1u32 << stops.min(PRE_EXPOSURE_MAX_STOPS)) as f32
}

/// **What the light asks in precision** (#490): 2 to the camera's stops for `ev100`, the
/// pre-exposure's measure before it is cut to whole stops: 1 by day (and with no atmosphere, whose
/// light is in no unit), up to 2^[`PRE_EXPOSURE_MAX_STOPS`] at night. What is set in U, and not
/// relative to the light, is divided by it, so that it means the same in the night's light as in
/// the day's: the key light's fade, the denoiser's floors and the radiance cache's step. Neither
/// the room left for the disc nor a test's pin of the pre-exposure moves it.
pub fn light_precision(ev100: Option<f32>) -> f32 {
    ev100.map_or(1.0, |ev100| {
        exposure_stops_for_ev100(ev100)
            .clamp(0.0, PRE_EXPOSURE_MAX_STOPS as f32)
            .exp2()
    })
}

/// The camera's stops (the power of two that linear radiance in U is multiplied by) at `ev100`:
/// an exposure of `1 / (1.2 · 2^EV100)` on radiance in cd/m².
pub fn exposure_stops_for_ev100(ev100: f32) -> f32 {
    (CD_PER_M2_PER_U / 1.2).log2() - ev100
}

/// The EV100 for level ground lit by the sun (`sun_u`: the radiance of a surface that faces it,
/// at the sine `sin_elevation` over the horizon), the sky (`sky_u`: its light on level ground,
/// divided by π) and the night's lights (`night_u`, likewise: see [`night_light`]).
pub fn ev100_for_light(sun_u: f32, sin_elevation: f32, sky_u: f32, night_u: f32) -> f32 {
    ev100_within(NIGHT_LIMIT_EV100, sun_u, sin_elevation, sky_u, night_u)
}

/// [`ev100_for_light`] with the night limit `night_limit` in place of [`NIGHT_LIMIT_EV100`] (the
/// look-dev variants of the night, [`crate::night::NightLook`]).
fn ev100_within(night_limit: f32, sun_u: f32, sin_elevation: f32, sky_u: f32, night_u: f32) -> f32 {
    let light = sun_u * sin_elevation.max(0.0) + sky_u + night_u;
    let reference = 0.18 * light.max(0.0) * CD_PER_M2_PER_U;
    let metered = (reference * 100.0 / 12.5).max(1e-9).log2();
    (metered - EV100_COMPENSATION).clamp(night_limit, EV100_CEILING)
}

/// What the light outdoors asks of the camera.
#[derive(Clone, Copy, Debug)]
pub struct Outdoors<'a> {
    /// The air, with its haze.
    pub air: &'a Atmosphere,
    /// The cosine of the sun's angle from the local up.
    pub mu_s: f32,
    /// How many times thicker the Mie layer is than a clear day's.
    pub haze: f32,
    /// The night level, 0 (day) to 1 (night).
    pub night_level: f32,
    /// The Moon's light on a surface that faces it (none if there is no Moon) and the cosine of
    /// its angle from the up.
    pub moon_light: [f32; 3],
    pub moon_mu: f32,
    /// The night limit, [`NIGHT_LIMIT_EV100`] in the game.
    pub night_limit: f32,
    /// What the sun's light on the air is multiplied by ([`crate::night::twilight`]).
    pub twilight: f32,
}

/// The EV100 outdoors.
pub fn outdoor_ev100(light: &Outdoors) -> f32 {
    let sun = luminance(light.air.sun_light_on_ground(light.mu_s));
    let sky = sky_light(light.mu_s, light.haze) * light.twilight;
    let night = night_light(
        light.air,
        light.night_level,
        light.moon_light,
        light.moon_mu,
    );
    ev100_within(light.night_limit, sun, light.mu_s, sky, night)
}

/// How many stops the light outdoors is above the night's own, the sky's night floor and the Moon
/// with the sun gone: 0 in the night. The camera tells by it how bright the picture in front of it
/// will be once it is night, which the evening is faded towards (`post.wgsl` `exposure_adapt`).
pub fn stops_above_night(light: &Outdoors) -> f32 {
    let night = |level| night_light(light.air, level, light.moon_light, light.moon_mu);
    let sun = luminance(light.air.sun_light_on_ground(light.mu_s)) * light.mu_s.max(0.0);
    let sky = sky_light(light.mu_s, light.haze) * light.twilight;
    let now = sun + sky + night(light.night_level);
    (now.max(0.0) / night(1.0).max(1e-9)).max(1.0).log2()
}

/// The night's own light on level ground, divided by π, in U: the sky's night floor and the
/// Moon, as much of them as the night level says.
pub fn night_light(air: &Atmosphere, level: f32, moon_light: [f32; 3], moon_mu: f32) -> f32 {
    let level = level.clamp(0.0, 1.0);
    if level <= 0.0 {
        return 0.0;
    }
    // E/π = 2 ∫ L(μ) μ dμ over the sky's half, by midpoints.
    const STEPS: u32 = 16;
    let floor = (0..STEPS)
        .map(|k| {
            let mu = (k as f32 + 0.5) / STEPS as f32;
            let s = mu * mu * (3.0 - 2.0 * mu);
            let colour: [f32; 3] = std::array::from_fn(|c| {
                air.night_floor.horizon[c]
                    + (air.night_floor.zenith[c] - air.night_floor.horizon[c]) * s
            });
            2.0 * luminance(colour) * mu / STEPS as f32
        })
        .sum::<f32>();
    let moon = luminance(moon_light) * moon_mu.max(0.0);
    level * (floor + moon)
}

/// How much of the night's light on level ground ([`night_light`]) is the Moon's: 0 with no Moon
/// up.
pub fn moon_share(air: &Atmosphere, moon_light: [f32; 3], moon_mu: f32) -> f32 {
    let all = night_light(air, 1.0, moon_light, moon_mu);
    let glow = night_light(air, 1.0, [0.0; 3], 0.0);
    if all > glow { 1.0 - glow / all } else { 0.0 }
}

/// How much of the camera's setting is the daylight's, for a sky share of `share`: 1 in the open,
/// 0 where no sky reaches.
pub fn daylight_weight(share: f32) -> f32 {
    let x = (share / OPEN_SKY_SHARE).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The stops the camera opens further under a canopy (#621): `leaves` of the probe's rays end in
/// foliage ([`CANOPY_SHARE`]), `moonlit` is the Moon's share of the night's light, `golden` how
/// much of the Golden hour there is, and `daylight` the daylight's weight ([`daylight_weight`]).
/// `post.wgsl` has the same.
pub fn canopy_stops(leaves: f32, moonlit: f32, golden: f32, daylight: f32) -> f32 {
    let [from, to] = CANOPY_SHARE;
    let x = ((leaves - from) / (to - from)).clamp(0.0, 1.0);
    let canopy = x * x * (3.0 - 2.0 * x);
    canopy * (CANOPY_MOON_STOPS * moonlit.clamp(0.0, 1.0) + CANOPY_GOLDEN_STOPS * golden * daylight)
}

/// How far the pixels may open the camera past the light's setting with the sun
/// `elevation_degrees` over the horizon, in stops.
pub fn trim_up_stops(elevation_degrees: f32) -> f32 {
    let [night, day] = TRIM_UP_FADE_DEGREES;
    let x = ((elevation_degrees - night) / (day - night)).clamp(0.0, 1.0);
    TRIM_UP_NIGHT_STOPS + (TRIM_UP_STOPS - TRIM_UP_NIGHT_STOPS) * x * x * (3.0 - 2.0 * x)
}

/// How far the pixels may close the camera below the setting for `ev100`, in stops, where `air` (1
/// on the ground, 0 from the top of the air up: `post::lift_in_the_air`) of the air is over it.
/// From space the Planet's sunlit face is in the picture whatever the hour under the camera, so
/// there it closes [`TRIM_DOWN_STOPS`] below that face's setting.
pub fn trim_down_stops(ev100: f32, air: f32) -> f32 {
    TRIM_DOWN_STOPS + (1.0 - air) * (SUNLIT_FACE_EV100 - ev100).max(0.0)
}

/// The stops the camera may be at, least and most, for the outdoor setting `day_stops`, the
/// daylight's weight `daylight` and the hour's `trim_up` ([`trim_up_stops`]). In the open it is
/// from [`TRIM_DOWN_STOPS`] below the light's own setting to `trim_up` above it, and never past
/// the night limit. With no sky it reaches from the ceiling to the night limit, whatever the hour:
/// the pixels alone set it. `post.wgsl` has the same.
pub fn exposure_window(day_stops: f32, daylight: f32, trim_up: f32) -> [f32; 2] {
    let night = exposure_stops_for_ev100(NIGHT_LIMIT_EV100);
    let brightest = exposure_stops_for_ev100(EV100_CEILING);
    let mix = |a: f32, b: f32| a + (b - a) * daylight;
    let upper = (mix(night, day_stops) + trim_up).min(night);
    let lower = mix(brightest, (day_stops - TRIM_DOWN_STOPS).min(night));
    [lower.min(upper), upper]
}

fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

// ---- The sky's light on level ground: the table.

/// The table's sun elevations, in degrees: close together round the horizon, where the sky's
/// light changes by stops within a few degrees.
fn elevations() -> Vec<f32> {
    // A small Planet's air is lit long after sunset: the Planet's shadow covers all of it only
    // with the sun some 40 degrees down.
    let mut at = vec![-90.0];
    for (from, to, step) in [
        (-45.0, -20.0, 5.0),
        (-20.0, -10.0, 2.0),
        (-10.0, 12.0, 1.0),
        (12.0, 30.0, 3.0),
        (30.0, 90.0, 7.5),
    ] {
        let count = ((to - from) / step) as u32;
        at.extend((0..count).map(|k| from + step * k as f32));
    }
    at.push(90.0);
    at
}

/// The table's haze thickenings: clear, then doublings round the dawn's.
const HAZES: [f32; 5] = [
    1.0,
    0.5 * DAWN_HAZE,
    DAWN_HAZE,
    2.0 * DAWN_HAZE,
    4.0 * DAWN_HAZE,
];
/// The least the table holds, so that its logarithm is finite.
const LEAST_SKY: f32 = 1e-7;

struct SkyTable {
    elevations: Vec<f32>,
    /// ln of the sky's light, `[haze][elevation]`.
    rows: Vec<Vec<f32>>,
}

/// The sky's light on level ground divided by π, in U, for a sun at the cosine `mu_s` from the up
/// in air whose Mie layer is `haze` times a clear day's. From the table, which the first call
/// makes (on every core of the machine).
pub fn sky_light(mu_s: f32, haze: f32) -> f32 {
    let table = table();
    let elevation = mu_s.clamp(-1.0, 1.0).asin().to_degrees();
    let (e, te) = bracket(&table.elevations, elevation);
    let (h, th) = bracket(&HAZES, haze);
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let row = |h: usize| mix(table.rows[h][e], table.rows[h][e + 1], te);
    mix(row(h), row(h + 1), th).exp()
}

/// The pair of `nodes` round `x` and how far it is from the first to the second, held at the ends.
fn bracket(nodes: &[f32], x: f32) -> (usize, f32) {
    let after = nodes.partition_point(|&n| n <= x).clamp(1, nodes.len() - 1);
    let (a, b) = (nodes[after - 1], nodes[after]);
    (after - 1, ((x - a) / (b - a)).clamp(0.0, 1.0))
}

fn table() -> &'static SkyTable {
    static TABLE: OnceLock<SkyTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        let threads = machine::bulk_threads();
        let models = machine::par_map(&HAZES, 1, threads, |&haze| {
            Model::new(Atmosphere::PHYSICAL.with_haze(haze))
        });
        let elevations = elevations();
        let rows = models
            .iter()
            .map(|model| {
                machine::par_map(&elevations, 4, threads, |&elevation| {
                    model
                        .sky(f64::from(elevation).to_radians().sin())
                        .max(LEAST_SKY)
                        .ln()
                })
            })
            .collect();
        SkyTable { elevations, rows }
    })
}

// ---- The air model, on the CPU: `atmosphere_model.wgsl` and `atmosphere.wgsl`.

type V = [f64; 3];

const TRANSMITTANCE_SIZE: (usize, usize) = (128, 64);
const TRANSMITTANCE_STEPS: u32 = 64;
const MULTISCATTER_SIZE: usize = 32;
const MULTISCATTER_STEPS: u32 = 20;
/// The directions the sky's light is summed over (azimuth by sine of elevation, of equal solid
/// angle) and the steps along each: coarser than the GPU's table, within a few per cent of it.
const SKY_DIRECTIONS: (u32, u32) = (16, 12);
const SKY_STEPS: u32 = 32;
const STEP_CURVE: f64 = 10.0;

fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn mul(a: V, b: V) -> V {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

fn scale(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}

/// The distances along the ray (r, μ) to the sphere of `radius` about the centre, or (-1, -1).
fn sphere_roots(r: f64, mu: f64, radius: f64) -> (f64, f64) {
    let s = (1.0 - mu * mu).max(0.0).sqrt();
    let disc = (radius - r * s) * (radius + r * s);
    if disc < 0.0 {
        return (-1.0, -1.0);
    }
    let q = disc.sqrt();
    (-r * mu - q, -r * mu + q)
}

fn step_range(k: u32, steps: u32, t0: f64, t1: f64, reverse: bool) -> (f64, f64) {
    let len = t1 - t0;
    let denom = STEP_CURVE.exp() - 1.0;
    let n = f64::from(steps);
    let k = f64::from(k);
    let piece = |k: f64| len * ((STEP_CURVE * k / n).exp() - 1.0) / denom;
    if reverse {
        (t1 - piece(n - k), t1 - piece(n - k - 1.0))
    } else {
        (t0 + piece(k), t0 + piece(k + 1.0))
    }
}

struct Model {
    air: Atmosphere,
    bottom: f64,
    top: f64,
    transmittance: Vec<V>,
    multiscatter: Vec<V>,
}

impl Model {
    fn new(air: Atmosphere) -> Self {
        let bottom = f64::from(air.ground_radius);
        let mut model = Model {
            air,
            bottom,
            top: bottom + f64::from(air.top_height),
            transmittance: Vec::new(),
            multiscatter: Vec::new(),
        };
        let (w, h) = TRANSMITTANCE_SIZE;
        model.transmittance = (0..w * h)
            .map(|i| {
                let x_mu = (i % w) as f64 / (w - 1) as f64;
                let x_r = (i / w) as f64 / (h - 1) as f64;
                model.transmittance_texel(x_mu, x_r)
            })
            .collect();
        model.multiscatter = (0..MULTISCATTER_SIZE * MULTISCATTER_SIZE)
            .map(|i| model.multiscatter_texel(i % MULTISCATTER_SIZE, i / MULTISCATTER_SIZE))
            .collect();
        model
    }

    /// The air at radius `r`: what scatters by Rayleigh, by Mie and by the low haze, and all that
    /// it takes.
    fn medium(&self, r: f64) -> (V, V, V, V) {
        let h = (r - self.bottom).max(0.0);
        let air = &self.air;
        let dens_r = (-h / f64::from(air.rayleigh_height)).exp();
        let dens_m = (-h / f64::from(air.mie_height)).exp();
        let rayleigh = air.rayleigh.map(|c| f64::from(c) * dens_r);
        let mie = air.mie_scattering.map(|c| f64::from(c) * dens_m);
        let dens_l = (-h / f64::from(air.low_haze_height)).exp();
        let low = air.low_haze_scattering.map(|c| f64::from(c) * dens_l);
        (rayleigh, mie, low, air.extinction(h))
    }

    /// The transmittance to the top of the air of a texel of Bruneton's mapping.
    fn transmittance_texel(&self, x_mu: f64, x_r: f64) -> V {
        let h = ((self.top - self.bottom) * (self.top + self.bottom)).sqrt();
        let rho = h * x_r;
        let r = (rho * rho + self.bottom * self.bottom).sqrt();
        let d_min = self.top - r;
        let d_max = rho + h;
        let d = d_min + x_mu * (d_max - d_min);
        let mu = if d > 0.0 {
            ((h * h - rho * rho - d * d) / (2.0 * r * d)).clamp(-1.0, 1.0)
        } else {
            1.0
        };
        let s = (1.0 - mu * mu).max(0.0).sqrt();
        let mut depth = [0.0; 3];
        for k in 0..TRANSMITTANCE_STEPS {
            let (a, b) = step_range(k, TRANSMITTANCE_STEPS, 0.0, d, false);
            let tm = 0.5 * (a + b);
            let rt = (r * mu + tm).hypot(r * s);
            depth = add(depth, scale(self.medium(rt).3, b - a));
        }
        depth.map(|d| (-d).exp())
    }

    /// The sun's light that reaches radius `r`, whose sun is at zenith cosine `mu`.
    fn sun_transmittance(&self, r: f64, mu: f64) -> V {
        let r = r.max(self.bottom);
        if sphere_roots(r, mu, self.bottom).0 > 0.0 {
            return [0.0; 3];
        }
        let h = ((self.top - self.bottom) * (self.top + self.bottom)).sqrt();
        let rho = ((r - self.bottom) * (r + self.bottom)).max(0.0).sqrt();
        let s = (1.0 - mu * mu).max(0.0).sqrt();
        let disc = ((self.top - r * s) * (self.top + r * s)).max(0.0);
        let d = (-r * mu + disc.sqrt()).max(0.0);
        let d_min = self.top - r;
        let d_max = rho + h;
        let u = ((d - d_min) / (d_max - d_min).max(1e-3)).clamp(0.0, 1.0);
        let v = (rho / h).clamp(0.0, 1.0);
        bilinear(&self.transmittance, TRANSMITTANCE_SIZE, u, v)
    }

    fn multiscatter_light(&self, r: f64, mu_s: f64) -> V {
        let height = ((r - self.bottom) / (self.top - self.bottom)).clamp(0.0, 1.0);
        bilinear(
            &self.multiscatter,
            (MULTISCATTER_SIZE, MULTISCATTER_SIZE),
            (mu_s * 0.5 + 0.5).clamp(0.0, 1.0),
            height.cbrt(),
        )
    }

    fn multiscatter_texel(&self, x: usize, y: usize) -> V {
        let size = (MULTISCATTER_SIZE - 1) as f64;
        let mu_s = x as f64 / size * 2.0 - 1.0;
        let v = y as f64 / size;
        let r = self.bottom + (self.top - self.bottom) * v * v * v;
        let sun = [(1.0 - mu_s * mu_s).max(0.0).sqrt(), mu_s, 0.0];
        let albedo = self.air.ground_albedo.map(f64::from);
        let (mut l_sum, mut f_sum) = ([0.0; 3], [0.0; 3]);
        for a in 0..8 {
            for b in 0..8 {
                let theta = 2.0 * PI * (f64::from(a) + 0.5) / 8.0;
                let cos_phi = 1.0 - 2.0 * (f64::from(b) + 0.5) / 8.0;
                let sin_phi = (1.0_f64 - cos_phi * cos_phi).max(0.0).sqrt();
                let mu = cos_phi;
                let nu = theta.cos() * sin_phi * sun[0]
                    + cos_phi * sun[1]
                    + theta.sin() * sin_phi * sun[2];
                let ground = sphere_roots(r, mu, self.bottom);
                let hits = ground.0 > 0.0;
                let t1 = if hits {
                    ground.0
                } else {
                    sphere_roots(r, mu, self.top).1.max(0.0)
                };
                let s = (1.0 - mu * mu).max(0.0).sqrt();
                let reverse = (r * mu + t1).hypot(r * s) < r;
                let mut throughput = [1.0; 3];
                for k in 0..MULTISCATTER_STEPS {
                    let (from, to) = step_range(k, MULTISCATTER_STEPS, 0.0, t1, reverse);
                    let dt = to - from;
                    let tm = 0.5 * (from + to);
                    let rt = (r * mu + tm).hypot(r * s).max(self.bottom);
                    let (rayleigh, mie, low, extinction) = self.medium(rt);
                    let scattering = add(add(rayleigh, mie), low);
                    let step_t = extinction.map(|e| (-e * dt).exp());
                    let mu_s_t = ((r * mu_s + tm * nu) / rt).clamp(-1.0, 1.0);
                    let scattered = mul(
                        throughput,
                        mul(scattering, step_gain(extinction, dt, step_t)),
                    );
                    let lit = self.sun_transmittance(rt, mu_s_t);
                    l_sum = add(l_sum, scale(mul(lit, scattered), 1.0 / (4.0 * PI)));
                    f_sum = add(f_sum, scattered);
                    throughput = mul(throughput, step_t);
                }
                if hits {
                    let mu_s_g = ((r * mu_s + t1 * nu) / self.bottom).clamp(-1.0, 1.0);
                    let lit = self.sun_transmittance(self.bottom, mu_s_g);
                    let bounce = mul(mul(throughput, albedo), lit);
                    l_sum = add(l_sum, scale(bounce, mu_s_g.max(0.0) / PI));
                }
            }
        }
        std::array::from_fn(|c| {
            let f = (f_sum[c] / 64.0).min(0.99);
            l_sum[c] / 64.0 / (1.0 - f)
        })
    }

    /// The sun-free sky's light on level ground divided by π, as a luminance, for a sun at the
    /// cosine `mu_s` from the up.
    fn sky(&self, mu_s: f64) -> f32 {
        let (azimuths, rows) = SKY_DIRECTIONS;
        let r = self.bottom + f64::from(self.air.observer_height);
        let mut light = [0.0; 3];
        for row in 0..rows {
            let mu = (f64::from(row) + 0.5) / f64::from(rows);
            for column in 0..azimuths {
                let dphi = (f64::from(column) + 0.5) / f64::from(azimuths) * PI;
                let nu = mu * mu_s
                    + ((1.0 - mu * mu) * (1.0 - mu_s * mu_s)).max(0.0).sqrt() * dphi.cos();
                light = add(light, scale(self.radiance(r, mu, mu_s, nu), mu));
            }
        }
        // E/π = (1/π) Σ L μ 2π / count (each azimuth stands for itself and its mirror).
        let e = scale(light, 2.0 / f64::from(azimuths * rows));
        luminance(e.map(|v| v as f32))
    }

    /// The light along the ray (r, μ) to the top of the air.
    fn radiance(&self, r: f64, mu: f64, mu_s: f64, nu: f64) -> V {
        let t1 = sphere_roots(r, mu, self.top).1.max(0.0);
        let s = (1.0 - mu * mu).max(0.0).sqrt();
        let rayleigh_phase = 3.0 / (16.0 * PI) * (1.0 + nu * nu);
        let phase_of = |g: f32| {
            let g = f64::from(g);
            3.0 / (8.0 * PI) * (1.0 - g * g) / (2.0 + g * g) * (1.0 + nu * nu)
                / (1.0 + g * g - 2.0 * g * nu).max(1e-4).powf(1.5)
        };
        let mie_phase = phase_of(self.air.mie_g);
        let low_phase = phase_of(self.air.low_haze_g);
        let e = self.air.sun_light.map(|c| PI * f64::from(c));
        let mut light = [0.0; 3];
        let mut throughput = [1.0; 3];
        for k in 0..SKY_STEPS {
            let (a, b) = step_range(k, SKY_STEPS, 0.0, t1, false);
            let dt = b - a;
            let tm = 0.5 * (a + b);
            let rt = (r * mu + tm).hypot(r * s).max(self.bottom);
            let (rayleigh, mie, low, extinction) = self.medium(rt);
            let step_t = extinction.map(|x| (-x * dt).exp());
            let mu_s_t = ((r * mu_s + tm * nu) / rt).clamp(-1.0, 1.0);
            let lit = self.sun_transmittance(rt, mu_s_t);
            let phase = add(
                add(scale(rayleigh, rayleigh_phase), scale(mie, mie_phase)),
                scale(low, low_phase),
            );
            let multiple = self.multiscatter_light(rt, mu_s_t);
            let scattering = add(add(rayleigh, mie), low);
            let source = mul(e, add(mul(lit, phase), mul(multiple, scattering)));
            light = add(
                light,
                mul(mul(throughput, source), step_gain(extinction, dt, step_t)),
            );
            throughput = mul(throughput, step_t);
        }
        light
    }
}

fn step_gain(extinction: V, dt: f64, step_t: V) -> V {
    std::array::from_fn(|c| {
        if extinction[c] * dt < 1e-4 {
            dt * (1.0 - 0.5 * extinction[c] * dt)
        } else {
            (1.0 - step_t[c]) / extinction[c].max(1e-12)
        }
    })
}

/// A table read at (u, v) in 0..1, whose ends are the centres of its end texels.
fn bilinear(table: &[V], (w, h): (usize, usize), u: f64, v: f64) -> V {
    let x = u * (w - 1) as f64;
    let y = v * (h - 1) as f64;
    let (x0, y0) = ((x as usize).min(w - 2), (y as usize).min(h - 2));
    let (tx, ty) = (x - x0 as f64, y - y0 as f64);
    std::array::from_fn(|c| {
        let at = |x: usize, y: usize| table[y * w + x][c];
        let low = at(x0, y0) + (at(x0 + 1, y0) - at(x0, y0)) * tx;
        let high = at(x0, y0 + 1) + (at(x0 + 1, y0 + 1) - at(x0, y0 + 1)) * tx;
        low + (high - low) * ty
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_precision_is_one_by_day_and_the_pre_exposures_scale_at_night() {
        assert_eq!(light_precision(None), 1.0);
        assert_eq!(light_precision(Some(SUNLIT_FACE_EV100)), 1.0);
        let night = light_precision(Some(NIGHT_LIMIT_EV100));
        assert_eq!(night, pre_exposure_scale(PRE_EXPOSURE_MAX_STOPS));
    }

    /// The clear day's low haze veils far ground and leaves the sky as it was (#792): at noon,
    /// with a low sun and at golden hour, towards the sun, across it and away from it.
    #[test]
    fn the_low_haze_leaves_the_clear_sky_as_it_was() {
        let air = Atmosphere::PHYSICAL;
        let with = Model::new(air);
        let without = Model::new(Atmosphere {
            low_haze_scattering: [0.0; 3],
            low_haze_absorption: [0.0; 3],
            ..air
        });
        let r = with.bottom + 150.0;
        let y = |c: V| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        for sun in [60f64, 24.0, 6.0] {
            for (up, azimuth) in [
                (90f64, 0f64),
                (30.0, 90.0),
                (3.0, 0.0),
                (3.0, 90.0),
                (3.0, 180.0),
            ] {
                let (mu, mu_s) = (up.to_radians().sin(), sun.to_radians().sin());
                let across = ((1.0 - mu * mu) * (1.0 - mu_s * mu_s)).max(0.0).sqrt();
                let nu = mu * mu_s + across * azimuth.to_radians().cos();
                let now = with.radiance(r, mu, mu_s, nu);
                let was = without.radiance(r, mu, mu_s, nu);
                let at = format!("sun {sun}, {up} up, azimuth {azimuth}");
                let brightness = y(now) / y(was);
                let allowed = if up > 45.0 { 0.05 } else { 0.10 };
                assert!((brightness - 1.0).abs() < allowed, "{at}: {brightness}");
                // No shift towards pink or lilac, or any other colour.
                for c in [0, 2] {
                    let colour = (now[c] / now[1]) / (was[c] / was[1]);
                    assert!((colour - 1.0).abs() < 0.03, "{at}, colour {c}: {colour}");
                }
            }
        }
    }

    fn clear_day_ev100(elevation_degrees: f32) -> f32 {
        outdoor_ev100(&Outdoors {
            night_limit: NIGHT_LIMIT_EV100,
            twilight: crate::night::twilight(elevation_degrees, 1.0),
            air: &Atmosphere::PHYSICAL,
            mu_s: elevation_degrees.to_radians().sin(),
            haze: 1.0,
            night_level: 0.0,
            moon_light: [0.0; 3],
            moon_mu: 0.0,
        })
    }

    #[test]
    fn a_full_moon_overhead_leaves_the_camera_at_its_night_limit() {
        let air = Atmosphere {
            night_floor: crate::night::SKY_GLOW,
            ..Atmosphere::PHYSICAL
        };
        let through = air.sun_transmittance(air.observer_height, 1.0);
        let moon_light = std::array::from_fn(|c| crate::night::MOON_LIGHT[c] * through[c]);
        let ev100 = outdoor_ev100(&Outdoors {
            night_limit: NIGHT_LIMIT_EV100,
            twilight: crate::night::twilight(-30.0, 1.0),
            air: &air,
            mu_s: (-30.0f32).to_radians().sin(),
            haze: 1.0,
            night_level: 1.0,
            moon_light,
            moon_mu: 1.0,
        });
        assert_eq!(ev100, NIGHT_LIMIT_EV100);
        // And most of that light is the Moon's, none of it at a new Moon.
        let full = moon_share(&air, moon_light, 1.0);
        assert!(full > 0.9 && full < 1.0, "{full}");
        assert_eq!(moon_share(&air, [0.0; 3], 1.0), 0.0);
        assert_eq!(moon_share(&air, moon_light, -0.5), 0.0);
    }

    #[test]
    fn the_ev100_of_noon_golden_hour_and_dusk_is_the_approved_frames() {
        // The low sun's was 11.85 before the low haze (#792), which takes a tenth of a stop of its light.
        for (elevation, approved) in [(60.0, 14.85), (6.0, 11.74), (-2.0, 9.99)] {
            let got = clear_day_ev100(elevation);
            println!("sun {elevation}: EV100 {got:.3} (approved {approved})");
            assert!((got - approved).abs() <= 0.1, "{elevation}: {got}");
        }
    }

    #[test]
    fn the_camera_never_opens_past_the_night_limit_even_with_the_trim() {
        assert_eq!(clear_day_ev100(-90.0), NIGHT_LIMIT_EV100);
        let limit = exposure_stops_for_ev100(NIGHT_LIMIT_EV100);
        for day in [-3.0, 0.0, 8.0, limit - 1.0, limit] {
            for daylight in [0.0, 0.3, 1.0] {
                for trim_up in [TRIM_UP_NIGHT_STOPS, TRIM_UP_STOPS] {
                    let [lower, upper] = exposure_window(day, daylight, trim_up);
                    assert!(upper <= limit && lower <= upper, "{day} {daylight}");
                }
            }
        }
    }

    #[test]
    fn from_space_the_camera_can_close_to_the_planets_sunlit_face_at_any_hour() {
        let overhead = clear_day_ev100(90.0);
        assert!((overhead - SUNLIT_FACE_EV100).abs() < 0.1, "{overhead}");
        for elevation in [-90.0, -2.0, 6.0, 60.0] {
            let here = clear_day_ev100(elevation);
            assert_eq!(trim_down_stops(here, 1.0), TRIM_DOWN_STOPS);
            let lowest = here + trim_down_stops(here, 0.0);
            assert!(lowest >= SUNLIT_FACE_EV100 + TRIM_DOWN_STOPS - 1e-3);
        }
    }

    #[test]
    fn the_light_is_no_stops_above_the_nights_own_by_night_and_less_as_the_evening_goes() {
        let above = |elevation: f32| {
            let level = if elevation < -6.0 { 1.0 } else { 0.0 };
            stops_above_night(&Outdoors {
                night_limit: NIGHT_LIMIT_EV100,
                twilight: crate::night::twilight(elevation, 1.0),
                air: &Atmosphere::PHYSICAL,
                mu_s: elevation.to_radians().sin(),
                haze: 1.0,
                night_level: level,
                moon_light: crate::night::MOON_LIGHT,
                moon_mu: 0.7,
            })
        };
        // What the twilight's fade leaves of the sky is still some hundredths of a stop.
        assert!(above(-30.0) < 0.1, "{}", above(-30.0));
        let mut before = f32::MAX;
        for k in 0..=8 {
            let here = above(-3.0 * k as f32);
            assert!(here >= 0.0 && here <= before, "{k}: {here} {before}");
            before = here;
        }
        assert!(above(0.0) > 12.0, "{}", above(0.0));
    }

    #[test]
    fn a_caves_setting_is_the_same_at_noon_and_at_midnight() {
        let noon = exposure_stops_for_ev100(clear_day_ev100(60.0));
        let midnight = exposure_stops_for_ev100(NIGHT_LIMIT_EV100);
        assert_eq!(
            exposure_window(noon, 0.0, trim_up_stops(60.0)),
            exposure_window(midnight, 0.0, trim_up_stops(-60.0))
        );
        assert_eq!(daylight_weight(0.0), 0.0);
    }

    #[test]
    fn the_trim_outdoors_is_five_stops_up_and_two_and_a_half_down_and_a_lit_cave_goes_further() {
        let noon = exposure_stops_for_ev100(clear_day_ev100(60.0));
        assert_eq!(
            exposure_window(noon, 1.0, trim_up_stops(60.0)),
            [noon - 2.5, noon + 5.0]
        );
        // With no Moon the light's setting is at the night limit, so there is nothing to open.
        let night = exposure_stops_for_ev100(NIGHT_LIMIT_EV100);
        assert_eq!(
            exposure_window(night, 1.0, trim_up_stops(-60.0)),
            [night - 2.5, night]
        );
        // Next to a lamp or lava in a cave the camera closes as far as the ceiling.
        let [lower, _] = exposure_window(noon, 0.0, trim_up_stops(60.0));
        assert!(lower < exposure_stops_for_ev100(NIGHT_LIMIT_EV100) - 2.5);
        assert_eq!(lower, exposure_stops_for_ev100(EV100_CEILING));
    }

    #[test]
    fn the_camera_opens_less_once_the_sun_is_down_and_as_far_as_ever_from_the_golden_hour_up() {
        for up in [6.0, 10.0, 60.0] {
            assert_eq!(trim_up_stops(up), TRIM_UP_STOPS, "{up}");
        }
        for down in [3.0, 0.0, -2.0, -60.0] {
            assert_eq!(trim_up_stops(down), TRIM_UP_NIGHT_STOPS, "{down}");
        }
        // Smooth and never backwards on the way.
        let fade: Vec<f32> = (0..=70)
            .map(|k| trim_up_stops(2.5 + k as f32 * 0.05))
            .collect();
        assert!(fade.windows(2).all(|w| w[1] >= w[0] && w[1] - w[0] < 0.05));
    }

    #[test]
    fn a_canopy_opens_the_camera_only_by_the_moon_or_at_the_golden_hour() {
        // Under trees: by a full Moon and at the Golden hour.
        assert_eq!(canopy_stops(0.8, 1.0, 0.0, 1.0), CANOPY_MOON_STOPS);
        assert_eq!(canopy_stops(0.8, 0.0, 1.0, 1.0), CANOPY_GOLDEN_STOPS);
        // No Moon and noon: nothing changes under trees.
        assert_eq!(canopy_stops(0.8, 0.0, 0.0, 1.0), 0.0);
        // Open land with a tree by it, and a cave (no leaves): nothing changes at any hour.
        for leaves in [0.0, CANOPY_SHARE[0]] {
            assert_eq!(canopy_stops(leaves, 1.0, 1.0, 1.0), 0.0, "{leaves}");
        }
    }

    #[test]
    fn the_air_takes_the_same_share_of_sky_for_open_as_the_camera() {
        let line = format!("const OPEN_SKY_SHARE = {OPEN_SKY_SHARE:?};");
        assert!(crate::shaders::ATMOSPHERE.contains(&line), "{line}");
    }

    #[test]
    fn pre_exposure_is_the_cameras_whole_stops_and_leaves_room_for_the_keys_disc() {
        let moon = 0.03;
        // No physical unit, or a day: stored as it is.
        assert_eq!(pre_exposure_stops(None, [0.0; 3], moon), 0);
        assert_eq!(pre_exposure_stops(Some(14.85), [10.0; 3], 0.0047), 0);
        // The night limit: all the stops there are.
        assert_eq!(
            pre_exposure_stops(Some(-1.0), [7e-6; 3], moon),
            PRE_EXPOSURE_MAX_STOPS
        );
        assert_eq!(pre_exposure_stops(Some(8.0), [0.0; 3], moon), 4);
        // A low sun with the camera already open: its disc in a mirror stays in a half float.
        let (key, radius) = ([0.5_f32, 0.3, 0.1], 0.0047_f32);
        let stops = pre_exposure_stops(Some(-1.0), key, radius);
        let disc = 0.5 * DISC_GLINT_MAX / (2.0 * (1.0 - radius.cos()));
        assert!(stops < PRE_EXPOSURE_MAX_STOPS, "{stops}");
        assert!(disc * pre_exposure_scale(stops) <= HALF_MAX, "{stops}");
        let glint = format!("const WATER_C_GLINT: f32 = {DISC_GLINT_MAX:?};");
        assert!(
            include_str!("shaders/water_waves.wgsl").contains(&glint),
            "{glint}"
        );
    }

    #[test]
    fn a_thicker_haze_takes_the_low_suns_light_and_the_tables_ends_hold() {
        let low = 3.0_f32.to_radians().sin();
        assert!(sky_light(low, 1.0).is_finite() && sky_light(low, 100.0) > 0.0);
        assert!(sky_light(1.0, 1.0) > sky_light(low, 1.0));
        assert!(sky_light(low, 1.0) > sky_light(-1.0, 1.0));
    }
}
