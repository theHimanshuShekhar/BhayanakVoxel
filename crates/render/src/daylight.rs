//! The day and the night (#203): where the sun and the moon are at a time of day, how dark the sky
//! is, and how the sun's moving is told from the sun's being put somewhere else.
//!
//! The time of day is a fraction of a day in `[0, 1)`, as `sim::WorldClock` keeps it (0 is
//! midnight, 0.25 sunrise, 0.5 noon, 0.75 sunset). This module has no clock in it: [`DaySky::at`] is
//! a function of the fraction alone, so the same time is the same sky, which is what a golden of a
//! time of day holds.
//!
//! **The sky is in the camera's local frame**, as the game's sun already was ([`Sun::local`]): `x` is
//! to the camera's side, `y` its local up (the Planet's radial up over a Planet) and `z` its `back`.
//! The time of day is the same everywhere on the Planet, and every view of it sees the sun, the moon
//! and the stars from its own up. [`LocalFrame`] turns a vector of that frame into the world's.
//!
//! **The sun's path** is a circle in the sky tilted so that the sun reaches [`MAX_ELEVATION`] at noon.
//! It is fitted so that at [`hero_time_of_day`] the sun is exactly where hero light B puts it
//! ([`crate::sun::DEFAULT_AZIMUTH`] and [`crate::sun::DEFAULT_ELEVATION`]) on its way down in the
//! evening: a clock set to that time gives the look the owner picked in #148.
//!
//! **The moon** is on the same circle, [`MOON_PHASE_OFFSET`] ahead of the point opposite the sun, so
//! that it is up from a little before sunset to a little before sunrise: always a full moon (it is
//! a disc in the sky, not a place). The stars turn with the sky about the circle's axis.
//!
//! **The sun's latitude and date (#339, #329).** [`DaySky::on`] is the sky of a place: a function of
//! the time of day, the date in the Year and the latitude of the point under the camera
//! ([`latitude_degrees`], which has no height in it: the tilt follows the point under the camera at
//! every height, from the ground to orbit and during Zoom, with no blend). The time of day is still
//! one for the whole Planet; the sun's path is tilted by the latitude and the date, so that the
//! winter sun is lower than the summer's, there is polar day and night, and the two hemispheres
//! have opposite seasons. It stays in the camera's own frame, as the hero fit above is.
//!
//! The path is the real one's where that matters and today's where today's look is. The sun is on a
//! circle about the sky's pole. The pole is as high above the horizon as the place's *effective
//! latitude*: the latitude, leaned by [`LEAN_DEGREES`] at the equator so that the noon sun stays at
//! the hero fit's [`MAX_ELEVATION`] there, the lean fading by mid-latitudes. The circle is the sun's
//! declination from the celestial equator, [`AXIAL_TILT_DEGREES`] times the sine of the Year's
//! phase. The noon sun is `90 - |effective latitude - declination|` degrees high at every place, as it
//! is on Earth. The declination goes into the path's *shape* only from [`HERO_LATITUDE_DEGREES`] to
//! the polar circle, where the path is the real thing: a sun that does not set, or does not rise.
//! Before that the season tilts a great circle (12 hours of day all year, the sun rising due east).
//! That is the compromise that lets the hero look hold: the sun at golden hour is near where its
//! path meets the horizon, and a tilt moves it little (a tenth of a degree for each degree), while a
//! declination of 22 degrees in the shape would move it by more than 4.
//!
//! [`DaySky::at`] is the sky with no place: today's, the same for every place and day, which the
//! goldens that name a time of day alone hold. [`DaySky::on`] is within a degree of it at the
//! equator on the equinox, and at [`PINNED_DATE`] and [`HERO_LATITUDE_DEGREES`], the date that look-dev
//! and the goldens pin and the latitude of the hero look, its sun at [`hero_time_of_day`] is
//! within 0.2 degrees of the old one's.
//!
//! **Jump and drift.** A running clock moves the sun a little every frame, and a clock that is set
//! (or a step of many minutes) puts it somewhere else. The light's caches follow the first and must
//! forget at once for the second, so [`Daylight`] says which a step was. See [`Daylight::step`].

use crate::camera::Camera;
use crate::sun::{DEFAULT_ANGULAR_RADIUS, DEFAULT_AZIMUTH, DEFAULT_ELEVATION, Sun};

/// The sun's elevation at noon, in degrees (above the afternoon's 28 degrees and the 60 of the
/// tint's midday setting, see `atmosphere::Tint`).
pub const MAX_ELEVATION: f64 = 65.0;

/// How far along the sky's circle, in degrees, the moon is ahead of the point opposite the sun: it
/// rises 15 degrees of the sky's turn (a 24th of a day) before the sun sets.
pub const MOON_PHASE_OFFSET: f64 = 15.0;

/// Half the moon's angular size in radians: the radius of its disc in the sky and of the light it
/// casts. About 3.4 degrees, a big, soft moon (twelve times the real one's), as the sun is.
pub const MOON_ANGULAR_RADIUS: f32 = 0.06;

/// The moon's light on a surface that faces it above the air, as a multiple of the surface's
/// colour (the sun's `Atmosphere::sun_light` is the same kind of number): dim and cool, a twentieth
/// of the sun's, which the exposure then lifts.
pub const MOON_LIGHT: [f32; 3] = [0.018, 0.020, 0.038];

/// The moon's disc as the sky shows it: its radiance (the units of the sky's own), pale and cool.
/// The disc is added to the sky and the light it stands for is the key light's, so nothing counts it
/// twice (see `tracer::KeyLight`).
pub const MOON_DISC: [f32; 3] = [0.30, 0.29, 0.38];

/// How far the sun's step in one frame may go, in radians, and still be a drift: 2 degrees. A
/// clock at the default day moves the sun 0.003 degrees a frame; a sped-up cycle of a minute 0.1.
pub const JUMP_ANGLE: f32 = 2.0 * std::f32::consts::PI / 180.0;

/// The shortest day a clock may be given, in seconds: at 60 frames a second a day of this length
/// moves the sun 1.5 degrees a frame, which is a drift. A day of 3 seconds would move it 2.0, exactly
/// [`JUMP_ANGLE`], and a shorter one would jump on every frame. The bench's `--day-seconds` and the
/// overlay's day length slider are both floored here.
pub const SHORTEST_DAY_SECONDS: f64 = 4.0;

/// The planet's axial tilt in degrees (#320): half Earth's swing, the sun's declination at the
/// solstices.
pub const AXIAL_TILT_DEGREES: f64 = 23.0;

/// Days in a Year of the World clock (`sim::YEAR_DAYS`: the renderer does not depend on `sim`, and
/// the client holds the two equal).
pub const YEAR_DAYS: u32 = 16;

/// The date that look-dev and the goldens pin, and a new Planet starts at: day 3 after the spring
/// equinox, late spring (`sim::NEW_PLANET_DAY`).
pub const PINNED_DATE: u32 = 3;

/// How far the sky's pole is leaned at the equator, in degrees: the 25 that today's path has (its
/// noon sun is [`MAX_ELEVATION`] high, 90 less this). It fades with the cosine of the latitude, to
/// the power [`LEAN_FADE_POWER`], so that mid-latitudes and the poles are the true geometry.
pub const LEAN_DEGREES: f64 = 90.0 - MAX_ELEVATION;

/// The power of the latitude's cosine that fades the equator's lean: 8, which leaves 1.6 degrees of
/// it at 45 and none at the poles, so that a winter sun and a summer one are the same height either
/// side of the equator to within about 3 degrees.
pub const LEAN_FADE_POWER: i32 = 8;

/// The latitude of the hero look, in degrees: where, at [`PINNED_DATE`], the sun's path is today's
/// great circle to within a tenth of a degree (the effective latitude there, less the declination
/// of the pinned day, is the 25 degrees of today's lean). It is the latitude that look-dev and the
/// goldens pin. The Planet's Spawn is at its own, on temperate land.
pub const HERO_LATITUDE_DEGREES: f64 = 46.0;

/// The polar circle: where the sun does not set at the solstice, 90 degrees less the tilt.
const POLAR_CIRCLE_DEGREES: f64 = 90.0 - AXIAL_TILT_DEGREES;

const DEGREES: f64 = std::f64::consts::PI / 180.0;

/// The circle the sun and the moon go along, in the local frame.
struct Orbit {
    /// The point of the circle at angle 0 (sunrise), a unit vector on the horizon.
    rise: [f64; 3],
    /// The point at a quarter of the way round (noon).
    noon: [f64; 3],
    /// The horizontal unit vector, a quarter of a turn from `rise`, that the noon sun leans towards:
    /// the way of the equator, south in the north.
    across: [f64; 3],
}

impl Orbit {
    fn new() -> Self {
        let (sin_e, cos_e) = (MAX_ELEVATION * DEGREES).sin_cos();
        // On the way down in the evening the sun is at the hero elevation when the angle round the
        // circle is pi - asin(sin(hero) / sin(max)); its horizontal part is then
        // -cos(a) rise + sin(a) cos(max) across, where `across` is `rise` turned a quarter of a turn
        // towards -azimuth. Solve for the azimuth of `rise` that puts that at the hero azimuth.
        let hero = f64::from(DEFAULT_ELEVATION);
        let s0 = hero.sin() / sin_e;
        let c0 = (1.0 - s0 * s0).sqrt();
        let lean = (s0 * cos_e).atan2(c0);
        let rise_azimuth = f64::from(DEFAULT_AZIMUTH) - std::f64::consts::PI + lean;
        let at = |azimuth: f64| [azimuth.sin(), 0.0, azimuth.cos()];
        let rise = at(rise_azimuth);
        let across = at(rise_azimuth + std::f64::consts::FRAC_PI_2);
        let noon = [cos_e * across[0], sin_e, cos_e * across[2]];
        Self { rise, noon, across }
    }

    /// The point of the circle at `angle` radians (0 sunrise, a quarter noon, a half sunset).
    fn at(&self, angle: f64) -> [f64; 3] {
        let (s, c) = angle.sin_cos();
        std::array::from_fn(|a| c * self.rise[a] + s * self.noon[a])
    }

    /// The circle's axis: the vector that the sky turns about.
    fn axis(&self) -> [f64; 3] {
        cross(self.rise, self.noon)
    }

    /// The point `angle` radians along the path of a place (0 sunrise, a quarter noon, a half
    /// sunset): the circle `path.declination` from the celestial equator about the pole that is
    /// `path.pole` above the horizon, on the side of `-across`. With a pole of 25 degrees and no
    /// declination it is [`Orbit::at`], today's.
    fn on(&self, angle: f64, path: &Path) -> [f64; 3] {
        let (s, c) = angle.sin_cos();
        let (sin_pole, cos_pole) = path.pole.sin_cos();
        let (sin_dec, cos_dec) = path.declination.sin_cos();
        std::array::from_fn(|a| {
            let up = if a == 1 { 1.0 } else { 0.0 };
            let noon = cos_pole * up + sin_pole * self.across[a];
            let pole = sin_pole * up - cos_pole * self.across[a];
            cos_dec * (c * self.rise[a] + s * noon) + sin_dec * pole
        })
    }

    /// The vector that the sky of a path turns about: its pole, which is `cross(rise, noon)` of
    /// the same path.
    fn pole(&self, path: &Path) -> [f64; 3] {
        let (sin_pole, cos_pole) = path.pole.sin_cos();
        std::array::from_fn(|a| {
            sin_pole * if a == 1 { 1.0 } else { 0.0 } - cos_pole * self.across[a]
        })
    }
}

/// The path of the sun and the moon at a place and date.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Path {
    /// How high above the horizon the sky's pole is, in radians.
    pole: f64,
    /// How far the circle is from the celestial equator, in radians.
    declination: f64,
}

impl Path {
    /// The path at `latitude_degrees` (clamped to the poles) when the sun's declination is
    /// `declination` radians: see the module's account of the model.
    fn at(latitude_degrees: f64, declination: f64) -> Path {
        let latitude = clamp_latitude(latitude_degrees);
        let effective = latitude + LEAN_DEGREES * (latitude * DEGREES).cos().powi(LEAN_FADE_POWER);
        // The declination goes into the circle's shape from the hero latitude to the polar circle,
        // and tilts the path before that: either way the noon sun is the same height.
        let shape = smooth(HERO_LATITUDE_DEGREES, POLAR_CIRCLE_DEGREES, latitude.abs());
        Path {
            pole: effective * DEGREES - (1.0 - shape) * declination,
            declination: shape * declination,
        }
    }
}

fn smooth(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The angle round the circle at a time of day: 0 at sunrise.
fn angle_of(time_of_day: f64) -> f64 {
    (time_of_day - 0.25) * std::f64::consts::TAU
}

/// The time of day at which the sun is where hero light B has it (8 degrees up, at azimuth 110),
/// on its way down in the evening: a golden hour a little before sunset.
pub fn hero_time_of_day() -> f64 {
    let sin_e = (MAX_ELEVATION * DEGREES).sin();
    0.75 - (f64::from(DEFAULT_ELEVATION).sin() / sin_e).asin() / std::f64::consts::TAU
}

/// The sky at a time of day, in the local frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DaySky {
    /// The time of day it is the sky of, in `[0, 1)`.
    pub time_of_day: f64,
    /// Unit vectors to the sun and to the moon.
    pub sun: [f32; 3],
    pub moon: [f32; 3],
    /// How dark the sky is, 0 (day) to 1 (night): the share of the night sky's own light (the
    /// lilac floor that the atmosphere adds, `atmosphere::Atmosphere::night`) that is there. It
    /// follows the sun's elevation, and is 0 while any of the sun's light is in the air.
    pub night: f32,
    /// How visible the stars are, 0 to 1: they come out as the twilight goes.
    pub stars: f32,
    /// How visible the moon's disc is, 0 to 1: pale at sunset, gone in the daylight.
    pub moon_visible: f32,
    /// The sky's turn, in radians, about [`DaySky::axis`]: where the stars are. Since sunrise for
    /// [`DaySky::at`]'s sky, and the sun's hour angle for [`DaySky::on`]'s.
    pub turn: f32,
    /// The unit vector that the sky turns about, in the local frame.
    pub axis: [f32; 3],
}

/// The latitude, in degrees, of the point on the Planet under `position` (a position from the
/// Planet's centre, in Voxels, at any height): the angle above the equator's plane, north (`+y`)
/// positive. It does not depend on the height, so the tilt of the sun follows the point under the
/// camera from the ground to orbit, and in a Zoom. At the centre, where no point is under it, it is
/// the equator.
pub fn latitude_degrees(position: [f64; 3]) -> f64 {
    let length = position.iter().map(|c| c * c).sum::<f64>().sqrt();
    if length > 0.0 && length.is_finite() {
        (position[1] / length).clamp(-1.0, 1.0).asin() / DEGREES
    } else {
        0.0
    }
}

/// The latitude clamped to the poles; not-finite is the equator.
fn clamp_latitude(degrees: f64) -> f64 {
    if degrees.is_finite() {
        degrees.clamp(-90.0, 90.0)
    } else {
        0.0
    }
}

/// The sun's declination on `date` at `time_of_day`, in radians: the tilt times the sine of the
/// Year's phase. The phase is 0 at the start of day 0 (the spring equinox: spring is days 0 to 3) and
/// runs on through every day, a sixteenth of the Year each, so that day 4 starts at the summer
/// solstice, day 8 at the autumn equinox and day 12 at the winter solstice.
fn declination(date: u32, time_of_day: f64) -> f64 {
    let phase = (f64::from(date % YEAR_DAYS) + time_of_day) / f64::from(YEAR_DAYS);
    AXIAL_TILT_DEGREES * DEGREES * (std::f64::consts::TAU * phase).sin()
}

/// The time of day at which the sun, going up or down through [`DEFAULT_ELEVATION`] (hero light B's
/// 8 degrees) on `date` at `latitude_degrees`, is at golden hour: in the morning if `rising`, else
/// in the evening. `None` where the sun never crosses it (polar day or night, or a noon sun
/// below it). At [`HERO_LATITUDE_DEGREES`] on [`PINNED_DATE`] it is within minutes of
/// [`hero_time_of_day`] (or its mirror): a place elsewhere has its own, and a Planet's start is the
/// morning one of its Spawn's.
pub fn golden_hour(date: u32, latitude_degrees: f64, rising: bool) -> Option<f64> {
    let hero = DEFAULT_ELEVATION.to_degrees();
    let above = |t: f64| DaySky::on(t, date, latitude_degrees).sun_elevation_degrees() > hero;
    if !above(0.5) {
        return None;
    }
    // Walk away from noon until the sun is under the hero elevation, then close in on the
    // crossing.
    const STEPS: u32 = 720;
    let sign = if rising { -1.0 } else { 1.0 };
    let at = |k: u32| 0.5 + sign * 0.5 * f64::from(k) / f64::from(STEPS);
    let first = (1..=STEPS).find(|&k| !above(at(k)))?;
    let (mut high, mut low) = (at(first - 1), at(first));
    for _ in 0..40 {
        let mid = 0.5 * (high + low);
        if above(mid) {
            high = mid;
        } else {
            low = mid;
        }
    }
    Some(0.5 * (high + low))
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl DaySky {
    /// The sky at `time_of_day` (wrapped into `[0, 1)`).
    pub fn at(time_of_day: f64) -> DaySky {
        let t = if time_of_day.is_finite() {
            time_of_day.rem_euclid(1.0)
        } else {
            0.0
        };
        let orbit = Orbit::new();
        let angle = angle_of(t);
        let sun = orbit.at(angle).map(|c| c as f32);
        let moon = orbit
            .at(angle + std::f64::consts::PI + MOON_PHASE_OFFSET * DEGREES)
            .map(|c| c as f32);
        let elevation = sun[1].clamp(-1.0, 1.0).asin().to_degrees();
        DaySky {
            time_of_day: t,
            sun,
            moon,
            // The tint is at its night setting by -8 degrees, and the physical sky still holds the
            // sun's glow to -40: the floor comes in under it as the glow goes, from -4 to -24.
            night: 1.0 - smoothstep(-24.0, -4.0, elevation),
            stars: 1.0 - smoothstep(-18.0, -6.0, elevation),
            moon_visible: 1.0 - smoothstep(0.0, 30.0, elevation),
            turn: angle as f32,
            axis: unit(orbit.axis()).map(|c| c as f32),
        }
    }

    /// The sky of a place (#339): at `time_of_day` (wrapped into `[0, 1)`), on `date` (the day in
    /// the Year, wrapped at [`YEAR_DAYS`]), at `latitude_degrees` (north positive, clamped to the
    /// poles; not-finite is the equator). In the camera's own frame, like [`DaySky::at`]: the
    /// bearing of the sun does not depend on the place, only its path's tilt does.
    ///
    /// The declination follows the Year, [`AXIAL_TILT_DEGREES`] times the sine of its phase, which
    /// is 0 at the start of day 0 (the equinox), a quarter at the start of day 4 (the northern
    /// summer's solstice) and runs on through every day, so that the sun never jumps at midnight or
    /// at the New Year. The moon stays on the sun's circle, a half turn and [`MOON_PHASE_OFFSET`] ahead
    /// of it: always full. Night, the stars and the moon's disc follow the sun's elevation, as for
    /// [`DaySky::at`].
    pub fn on(time_of_day: f64, date: u32, latitude_degrees: f64) -> DaySky {
        let t = if time_of_day.is_finite() {
            time_of_day.rem_euclid(1.0)
        } else {
            0.0
        };
        let orbit = Orbit::new();
        let path = Path::at(latitude_degrees, declination(date, t));
        let angle = angle_of(t);
        let sun = orbit.on(angle, &path).map(|c| c as f32);
        let moon = orbit
            .on(
                angle + std::f64::consts::PI + MOON_PHASE_OFFSET * DEGREES,
                &path,
            )
            .map(|c| c as f32);
        let elevation = sun[1].clamp(-1.0, 1.0).asin().to_degrees();
        DaySky {
            time_of_day: t,
            sun,
            moon,
            night: 1.0 - smoothstep(-24.0, -4.0, elevation),
            stars: 1.0 - smoothstep(-18.0, -6.0, elevation),
            moon_visible: 1.0 - smoothstep(0.0, 30.0, elevation),
            turn: angle as f32,
            axis: unit(orbit.pole(&path)).map(|c| c as f32),
        }
    }

    /// The sun's elevation above the local horizon, in degrees.
    pub fn sun_elevation_degrees(&self) -> f32 {
        self.sun[1].clamp(-1.0, 1.0).asin().to_degrees()
    }

    /// The moon's elevation above the local horizon, in degrees.
    pub fn moon_elevation_degrees(&self) -> f32 {
        self.moon[1].clamp(-1.0, 1.0).asin().to_degrees()
    }

    /// The matrix (three rows) from the local frame's vectors to the stars' own: the stars are
    /// fixed in the sky that turns about the circle's axis, so a direction of the local frame is
    /// turned back by the sky's turn to find the star there.
    fn star_rows(&self) -> [[f32; 3]; 3] {
        let axis = unit(self.axis.map(f64::from));
        rotation_rows(axis, -f64::from(self.turn))
    }
}

/// Rows of the rotation by `angle` radians about the unit `axis` (Rodrigues).
fn rotation_rows(axis: [f64; 3], angle: f64) -> [[f32; 3]; 3] {
    let (s, c) = angle.sin_cos();
    let [x, y, z] = axis;
    let t = 1.0 - c;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
    .map(|row| row.map(|v| v as f32))
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = a.iter().map(|c| c * c).sum::<f64>().sqrt();
    a.map(|c| c / l)
}

/// The frame that the sky's directions are in: the vectors the local `x`, `y` and `z` are in the
/// world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalFrame {
    pub side: [f64; 3],
    pub up: [f64; 3],
    pub back: [f64; 3],
}

impl LocalFrame {
    /// `camera`'s frame: its local up, its zero-yaw `back` and the side that [`Sun::local`] uses.
    pub fn of(camera: &Camera) -> Self {
        let (up, back) = (camera.horizon_up, camera.back);
        Self {
            side: cross(up, back),
            up,
            back,
        }
    }

    /// The world's vector for the local one `v`.
    pub fn to_world(&self, v: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|a| {
            (self.side[a] * f64::from(v[0])
                + self.up[a] * f64::from(v[1])
                + self.back[a] * f64::from(v[2])) as f32
        })
    }

    /// The local vector of the world's `w`: the inverse of [`LocalFrame::to_world`].
    pub fn to_local(&self, w: [f32; 3]) -> [f32; 3] {
        let dot = |axis: [f64; 3]| (0..3).map(|a| axis[a] * f64::from(w[a])).sum::<f64>() as f32;
        [dot(self.side), dot(self.up), dot(self.back)]
    }
}

/// The moon as the views have it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moon {
    /// The unit vector towards the moon.
    pub direction: [f32; 3],
    /// Half the angle its disc spans, in radians; the light's penumbra is the same width.
    pub angular_radius: f32,
    /// The light above the air (see [`MOON_LIGHT`]).
    pub light: [f32; 3],
    /// How visible the disc is, 0 to 1.
    pub visible: f32,
}

/// What the night adds to the sky, in the world's directions: the moon, the lilac floor and the
/// stars. [`Night::NONE`] is a sky with none of it, which is every sky the renderer drew before
/// #203: nothing of the night is read then, and a frame is the one it was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Night {
    pub moon: Option<Moon>,
    /// How much of the night sky's own light there is, 0 to 1 (see [`DaySky::night`]).
    pub level: f32,
    /// How visible the stars are, 0 to 1.
    pub stars: f32,
    /// The rows of the matrix from a world direction to the stars' own.
    pub star_rows: [[f32; 3]; 3],
}

impl Night {
    /// No night: no moon, no floor, no stars.
    pub const NONE: Night = Night {
        moon: None,
        level: 0.0,
        stars: 0.0,
        star_rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    };
}

impl DaySky {
    /// The sun of this sky in the world, with the default angular size.
    pub fn sun_in(&self, frame: &LocalFrame) -> Sun {
        Sun::new(frame.to_world(self.sun), DEFAULT_ANGULAR_RADIUS).expect("a unit vector")
    }

    /// The night of this sky in the world.
    pub fn night_in(&self, frame: &LocalFrame) -> Night {
        let local = self.star_rows();
        // The stars' matrix takes a local vector; to take a world one, it is applied after the
        // frame's own inverse (the rows of the local axes).
        let inverse = [frame.side, frame.up, frame.back];
        let rows = std::array::from_fn(|r| {
            std::array::from_fn(|c| {
                (0..3)
                    .map(|k| f64::from(local[r][k]) * inverse[k][c])
                    .sum::<f64>() as f32
            })
        });
        Night {
            moon: Some(Moon {
                direction: frame.to_world(self.moon),
                angular_radius: MOON_ANGULAR_RADIUS,
                light: MOON_LIGHT,
                visible: self.moon_visible,
            }),
            level: self.night,
            stars: self.stars,
            star_rows: rows,
        }
    }
}

/// What a step of the sky was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drive {
    pub sky: DaySky,
    /// The sun was **put** somewhere (the clock was set, a step took it far, or this is the first
    /// sky), and did not move on from where it was. A jump makes the radiance cache forget at once
    /// and the history of the denoiser and the upscaler start again; the slow drift of a running
    /// clock does neither, and is followed by the caches' normal updates.
    pub jumped: bool,
}

/// Tells a step of the sky that is a drift from one that is a jump.
#[derive(Clone, Debug, Default)]
pub struct Daylight {
    last: Option<(DaySky, u32)>,
}

impl Daylight {
    pub fn new() -> Self {
        Self::default()
    }

    /// The sky at `time_of_day` for the clock whose `sim::WorldClock::epoch` is `epoch`, and whether it is a
    /// jump from the sky of the last step. It is a jump if
    /// - it is the first step;
    /// - the clock was set since the last (its epoch moved), whatever the time was set to; or
    /// - the sun went further than [`JUMP_ANGLE`] in the step (a fast clock's big step, or the catch-up
    ///   of the shown sky after a Still Reference view held it, as the client does). The angle is
    ///   between the two sun directions, so a time that wraps
    ///   past midnight is a small step and a whole day is none.
    ///
    /// A slower step is a drift. The time of day alone does not say which: the same two times are a
    /// drift for a clock that ran and a jump for one that was set.
    pub fn step(&mut self, time_of_day: f64, epoch: u32) -> Drive {
        self.step_sky(DaySky::at(time_of_day), epoch)
    }

    /// [`Daylight::step`] for a place's sky ([`DaySky::on`]): a jump too if the sun went further
    /// than [`JUMP_ANGLE`] because the camera went over the Planet (a Zoom, a fast flight) and not
    /// because the clock ran.
    pub fn step_on(
        &mut self,
        time_of_day: f64,
        date: u32,
        latitude_degrees: f64,
        epoch: u32,
    ) -> Drive {
        self.step_sky(DaySky::on(time_of_day, date, latitude_degrees), epoch)
    }

    /// The step to `sky` for the clock of `epoch`: [`Daylight::step`] for any sky.
    pub fn step_sky(&mut self, sky: DaySky, epoch: u32) -> Drive {
        let jumped = match &self.last {
            None => true,
            Some((last, last_epoch)) => {
                *last_epoch != epoch || angle_between(last.sun, sky.sun) > JUMP_ANGLE
            }
        };
        self.last = Some((sky, epoch));
        Drive { sky, jumped }
    }
}

/// The angle between two unit vectors, in radians.
pub fn angle_between(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dot: f32 = (0..3).map(|i| a[i] * b[i]).sum();
    // The chord is exact for small angles where the cosine is not.
    let chord = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    if dot > 0.0 {
        2.0 * (chord / 2.0).clamp(0.0, 1.0).asin()
    } else {
        dot.clamp(-1.0, 1.0).acos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f32; 3], b: [f32; 3], tolerance: f32) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < tolerance)
    }

    #[test]
    fn the_shortest_day_moves_the_sun_less_than_a_jump_a_frame_at_60_hz() {
        let degrees_a_frame = 360.0 / (SHORTEST_DAY_SECONDS * 60.0);
        assert!(
            degrees_a_frame < f64::from(JUMP_ANGLE.to_degrees()) - 0.1,
            "{degrees_a_frame}"
        );
    }

    #[test]
    fn at_the_hero_time_the_sun_is_where_hero_light_b_has_it() {
        let sky = DaySky::at(hero_time_of_day());
        let hero = Sun::default().direction();
        assert!(near(sky.sun, hero, 1e-5), "{:?} {hero:?}", sky.sun);
        assert!((sky.sun_elevation_degrees() - 8.0).abs() < 1e-3);
        // On its way down: the hero time is between noon and sunset.
        assert!((0.5..0.75).contains(&hero_time_of_day()));
    }

    #[test]
    fn the_sun_rises_at_a_quarter_peaks_at_noon_and_sets_at_three_quarters() {
        let elevation = |t| DaySky::at(t).sun_elevation_degrees();
        assert!(elevation(0.25).abs() < 1e-3);
        assert!((elevation(0.5) - 65.0).abs() < 1e-3);
        assert!(elevation(0.75).abs() < 1e-3);
        assert!((elevation(0.0) + 65.0).abs() < 1e-3, "midnight is deepest");
        assert!(elevation(0.4) > 0.0 && elevation(0.6) > 0.0);
        assert!(elevation(0.1) < 0.0 && elevation(0.9) < 0.0);
    }

    #[test]
    fn the_sun_is_up_for_half_the_day() {
        let up = (0..1000)
            .filter(|n| DaySky::at(f64::from(*n) / 1000.0).sun[1] > 0.0)
            .count();
        assert!((499..=501).contains(&up), "{up}");
    }

    #[test]
    fn a_time_of_day_is_a_sky_and_a_day_later_is_the_same_one() {
        assert_eq!(DaySky::at(0.3), DaySky::at(0.3));
        let a = DaySky::at(0.3);
        let b = DaySky::at(1.3);
        assert!(near(a.sun, b.sun, 1e-5) && near(a.moon, b.moon, 1e-5));
        assert!((a.night - b.night).abs() < 1e-6);
        assert!(near(DaySky::at(-0.1).sun, DaySky::at(0.9).sun, 1e-5));
        // A time that is not a number is midnight.
        assert_eq!(DaySky::at(f64::NAN), DaySky::at(0.0));
    }

    #[test]
    fn the_directions_are_unit_vectors() {
        for n in 0..200 {
            let sky = DaySky::at(f64::from(n) / 200.0);
            for v in [sky.sun, sky.moon] {
                let l: f32 = v.iter().map(|c| c * c).sum::<f32>().sqrt();
                assert!((l - 1.0).abs() < 1e-5, "{l}");
            }
        }
    }

    #[test]
    fn the_moon_is_up_from_before_sunset_to_before_sunrise() {
        let moon = |t| DaySky::at(t).moon_elevation_degrees();
        // At sunset it has risen; at midnight it is as high as the sun is at noon (the offset
        // takes it a little off the sun's opposite point); at sunrise it has set.
        assert!(moon(0.75) > 5.0, "{}", moon(0.75));
        assert!(moon(0.0) > 55.0, "{}", moon(0.0));
        assert!(moon(0.25) < -5.0, "{}", moon(0.25));
        // Up for as long as the sun is down.
        let up = (0..1000)
            .filter(|n| DaySky::at(f64::from(*n) / 1000.0).moon[1] > 0.0)
            .count();
        assert!((499..=501).contains(&up), "{up}");
        // Never at the sun's place: a disc of its own in the sky.
        for n in 0..200 {
            let sky = DaySky::at(f64::from(n) / 200.0);
            assert!(angle_between(sky.sun, sky.moon) > 2.5, "{n}");
        }
    }

    #[test]
    fn the_night_is_dark_at_midnight_and_gone_by_the_afternoon() {
        let midnight = DaySky::at(0.0);
        assert_eq!((midnight.night, midnight.stars), (1.0, 1.0));
        let noon = DaySky::at(0.5);
        assert_eq!((noon.night, noon.stars, noon.moon_visible), (0.0, 0.0, 0.0));
        let hero = DaySky::at(hero_time_of_day());
        assert_eq!((hero.night, hero.stars), (0.0, 0.0));
        // The stars come out after the floor begins and while the sun is under the horizon.
        let dusk = DaySky::at(0.75 + 0.01);
        assert!(dusk.sun_elevation_degrees() < 0.0);
        assert!(dusk.night < 0.2 && dusk.stars < 0.01, "{dusk:?}");
        // The moon is faintly there at sunset and fully when it is dark.
        assert!(DaySky::at(0.75).moon_visible > 0.9);
        assert_eq!(midnight.moon_visible, 1.0);
    }

    #[test]
    fn the_night_comes_on_smoothly_with_the_sun_going_down() {
        // No step of a thousandth of a day changes any level by more than a few hundredths.
        let mut last = DaySky::at(0.0);
        for n in 1..=1000 {
            let sky = DaySky::at(f64::from(n) / 1000.0);
            for (a, b) in [
                (last.night, sky.night),
                (last.stars, sky.stars),
                (last.moon_visible, sky.moon_visible),
            ] {
                assert!((a - b).abs() < 0.06, "{n}: {a} {b}");
            }
            last = sky;
        }
    }

    #[test]
    fn the_sky_turns_the_stars_with_the_sun_about_the_circles_axis() {
        // A star direction that the matrix finds for the sun's direction at one time is the one
        // for it a quarter-day later at the sun's position then.
        let sky = DaySky::at(0.3);
        let later = DaySky::at(0.55);
        let apply = |rows: [[f32; 3]; 3], v: [f32; 3]| -> [f32; 3] {
            std::array::from_fn(|r| (0..3).map(|c| rows[r][c] * v[c]).sum())
        };
        let star = apply(sky.star_rows(), sky.sun);
        let star_later = apply(later.star_rows(), later.sun);
        assert!(near(star, star_later, 1e-5), "{star:?} {star_later:?}");
        // And a rotation keeps lengths.
        let l: f32 = star.iter().map(|c| c * c).sum::<f32>().sqrt();
        assert!((l - 1.0).abs() < 1e-5);
    }

    #[test]
    fn a_frame_takes_the_local_sky_to_the_world_and_back() {
        let mut camera = Camera::looking_at([0.0, 5.0, 0.0], [0.0; 3]);
        camera.position = [100.0, 0.0, 0.0];
        camera.carry_up([1.0, 0.0, 0.0]);
        let frame = LocalFrame::of(&camera);
        let sky = DaySky::at(0.3);
        let world = frame.to_world(sky.sun);
        assert!(near(frame.to_local(world), sky.sun, 1e-5));
        // The sun is as high above this camera's horizon as above an uncarried one's.
        let up = camera.horizon_up.map(|c| c as f32);
        let height: f32 = (0..3).map(|i| world[i] * up[i]).sum();
        assert!((height - sky.sun[1]).abs() < 1e-5);
        // The same as `Sun::local` for the angles of the sun.
        let (azimuth, elevation) = Sun::new(sky.sun, 0.1).unwrap().angles();
        let by_angles = Sun::local(&camera, azimuth, elevation, 0.1).direction();
        assert!(near(world, by_angles, 1e-5), "{world:?} {by_angles:?}");
    }

    #[test]
    fn the_stars_of_a_world_direction_are_those_of_its_local_one() {
        let mut camera = Camera::looking_at([0.0, 5.0, 0.0], [0.0; 3]);
        camera.position = [0.0, 0.0, 100.0];
        camera.carry_up([0.0, 0.0, 1.0]);
        let frame = LocalFrame::of(&camera);
        let sky = DaySky::at(0.9);
        let night = sky.night_in(&frame);
        let local = sky.star_rows();
        let v = [0.3, 0.8, -0.5];
        let w = frame.to_world(v);
        let by_world: [f32; 3] =
            std::array::from_fn(|r| (0..3).map(|c| night.star_rows[r][c] * w[c]).sum());
        let by_local: [f32; 3] = std::array::from_fn(|r| (0..3).map(|c| local[r][c] * v[c]).sum());
        assert!(near(by_world, by_local, 1e-5), "{by_world:?} {by_local:?}");
    }

    #[test]
    fn night_none_is_nothing_of_the_night() {
        assert_eq!(Night::NONE.moon, None);
        assert_eq!((Night::NONE.level, Night::NONE.stars), (0.0, 0.0));
    }

    #[test]
    fn the_first_step_is_a_jump_and_a_small_one_after_it_is_a_drift() {
        let mut daylight = Daylight::new();
        assert!(daylight.step(0.3, 0).jumped);
        // A day of 30 minutes at 60 Hz: 1/108000 of a day a frame.
        let mut t = 0.3;
        for _ in 0..600 {
            t += 1.0 / 108_000.0;
            assert!(!daylight.step(t, 0).jumped, "{t}");
        }
    }

    #[test]
    fn setting_the_clock_is_a_jump_whatever_the_time_it_is_set_to() {
        let mut daylight = Daylight::new();
        daylight.step(0.3, 0);
        // Set to where it is: the epoch moved, so the sun was put.
        assert!(daylight.step(0.3, 1).jumped);
        assert!(!daylight.step(0.3, 1).jumped);
        // Set a long way off, and a hair off.
        assert!(daylight.step(0.8, 2).jumped);
        assert!(daylight.step(0.8001, 3).jumped);
    }

    #[test]
    fn a_big_step_of_a_running_clock_is_a_jump_and_a_fast_one_is_not() {
        let mut daylight = Daylight::new();
        daylight.step(0.3, 0);
        // A step of a twentieth of a day moves the sun 18 degrees of its circle: a jump.
        assert!(daylight.step(0.35, 0).jumped);
        // A day of 60 seconds, a frame at 60 Hz: 1/3600 of a day, 0.1 degree: a drift.
        let mut t = 0.35;
        for _ in 0..100 {
            t += 1.0 / 3600.0;
            assert!(!daylight.step(t, 0).jumped);
        }
    }

    #[test]
    fn the_wrap_at_midnight_is_a_drift_and_a_whole_day_is_no_step_at_all() {
        let mut daylight = Daylight::new();
        daylight.step(0.99999, 0);
        assert!(!daylight.step(0.00001, 0).jumped);
        // A running clock that went a whole day between two steps put the sun where it was.
        daylight.step(0.4, 0);
        assert!(!daylight.step(0.4, 0).jumped);
    }

    #[test]
    fn the_jump_angle_is_two_degrees_and_a_step_just_over_it_is_a_jump() {
        // Round the circle one degree of the sky's turn is 1/360 of a day.
        let one_degree = 1.0 / 360.0;
        let mut daylight = Daylight::new();
        daylight.step(0.5, 0);
        assert!(!daylight.step(0.5 + 1.5 * one_degree, 0).jumped);
        daylight.step(0.5, 0);
        assert!(daylight.step(0.5 + 2.5 * one_degree, 0).jumped);
    }

    fn on(time: f64, date: u32, latitude: f64) -> DaySky {
        DaySky::on(time, date, latitude)
    }

    /// The sun's elevation at noon, in degrees.
    fn noon(date: u32, latitude: f64) -> f32 {
        on(0.5, date, latitude).sun_elevation_degrees()
    }

    /// How many thousandths of the day the sun is above the horizon.
    fn up(date: u32, latitude: f64) -> usize {
        (0..1000)
            .filter(|n| on(f64::from(*n) / 1000.0, date, latitude).sun[1] > 0.0)
            .count()
    }

    #[test]
    fn at_the_equator_on_the_equinox_the_sun_path_is_todays() {
        // The equinox is the start of day 0 (and of day 8), where the declination is nought: the
        // sky of a place on the equator is today's there, to the last bit of an f32.
        for date in [0, 8] {
            let (old, new) = (DaySky::at(0.0), on(0.0, date, 0.0));
            assert!(near(old.sun, new.sun, 1e-5), "{:?} {:?}", old.sun, new.sun);
            assert!(near(old.moon, new.moon, 1e-5));
            assert!(near(old.axis, new.axis, 1e-5));
            // The declination tilts the path about the line from sunrise to sunset as the day
            // goes (9 degrees by its end), so the sun rises and sets where today's does, and is
            // within the declination of today's between.
            for n in 0..200 {
                let t = f64::from(n) / 200.0;
                let off = angle_between(DaySky::at(t).sun, on(t, date, 0.0).sun).to_degrees();
                assert!(off < 9.0, "date {date}, time {t}: {off} degrees");
            }
            for t in [0.25, 0.75] {
                let off = angle_between(DaySky::at(t).sun, on(t, date, 0.0).sun).to_degrees();
                assert!(off < 0.5, "date {date}, time {t}: {off}");
            }
        }
        // Away from the equinox it is not today's: the summer solstice's noon is 22 degrees higher.
        assert!((noon(4, 0.0) - 87.6).abs() < 0.5 && noon(4, 0.0) > noon(0, 0.0) + 15.0);
    }

    #[test]
    fn at_the_pinned_date_and_place_the_hero_sun_is_where_it_was_within_a_degree() {
        for t in [hero_time_of_day(), 1.0 - hero_time_of_day()] {
            let (old, new) = (DaySky::at(t), on(t, PINNED_DATE, HERO_LATITUDE_DEGREES));
            let off = angle_between(old.sun, new.sun).to_degrees();
            assert!(off < 0.2, "{t}: {off} degrees: {:?} {:?}", old.sun, new.sun);
            // The light that follows the sun's height is the same.
            assert_eq!((new.night, new.stars), (old.night, old.stars));
            assert!((new.moon_visible - old.moon_visible).abs() < 0.02);
        }
        // And all through the golden hour, a quarter of an hour of the day either side.
        for dt in [-0.01, -0.005, 0.005, 0.01] {
            let t = hero_time_of_day() + dt;
            let off = angle_between(
                DaySky::at(t).sun,
                on(t, PINNED_DATE, HERO_LATITUDE_DEGREES).sun,
            )
            .to_degrees();
            assert!(off < 0.5, "{dt}: {off}");
        }
        // The pinned date is day 3 after the spring equinox, as the clock's new Planet has it.
        assert_eq!(PINNED_DATE, 3);
    }

    #[test]
    fn the_winter_sun_is_lower_than_the_summer_one_at_45_degrees_and_the_hemispheres_are_opposite()
    {
        // The summer solstice starts day 4 and the winter's day 12 (spring is days 0 to 3).
        let (summer, winter) = (noon(4, 45.0), noon(12, 45.0));
        assert!((summer - 66.0).abs() < 0.5, "{summer}");
        assert!((winter - 20.9).abs() < 0.5, "{winter}");
        assert!(summer > winter + 40.0);
        // The same sun is the other way round in the south, to within the lean's few degrees.
        let (south_summer, south_winter) = (noon(12, -45.0), noon(4, -45.0));
        assert!(
            (south_summer - summer).abs() < 3.5,
            "{south_summer} {summer}"
        );
        assert!(
            (south_winter - winter).abs() < 3.5,
            "{south_winter} {winter}"
        );
        assert!(noon(4, 45.0) > noon(4, -45.0) && noon(12, 45.0) < noon(12, -45.0));
        // The equinoxes are in between, and the Seasons run in order.
        assert!(noon(8, 45.0) > winter && noon(8, 45.0) < summer);
        assert!(noon(0, 45.0) < noon(2, 45.0) && noon(2, 45.0) < noon(4, 45.0));
        assert!(noon(4, 45.0) > noon(6, 45.0) && noon(6, 45.0) > noon(8, 45.0));
        assert!(noon(8, 45.0) > noon(10, 45.0) && noon(10, 45.0) > noon(12, 45.0));
        assert!(noon(12, 45.0) < noon(14, 45.0) && noon(14, 45.0) < noon(16, 45.0));
    }

    #[test]
    fn the_noon_sun_is_on_the_equators_side_of_the_zenith_at_mid_latitudes() {
        // The noon sun leans towards `across`, the way of the equator: south in the north, and at
        // 45 degrees south the other way, at every date of the Year.
        let lean = |latitude: f64, date: u32| {
            let sky = on(0.5, date, latitude);
            let across = Orbit::new().across.map(|c| c as f32);
            (0..3).map(|a| sky.sun[a] * across[a]).sum::<f32>()
        };
        for date in 0..YEAR_DAYS {
            assert!(lean(45.0, date) > 0.3, "date {date}: {}", lean(45.0, date));
            assert!(
                lean(-45.0, date) < -0.3,
                "date {date}: {}",
                lean(-45.0, date)
            );
        }
    }

    #[test]
    fn the_days_are_longer_in_summer_and_shorter_in_winter_toward_the_poles() {
        // Between the equator and the hero latitude the season tilts the path and the day stays 12
        // hours; poleward it takes the declination into its shape.
        for latitude in [0.0, 30.0, 45.0] {
            assert!((499..=501).contains(&up(4, latitude)), "{latitude}");
            assert!((499..=501).contains(&up(12, latitude)), "{latitude}");
        }
        assert!(
            up(4, 60.0) > 600 && up(12, 60.0) < 300,
            "{} {}",
            up(4, 60.0),
            up(12, 60.0)
        );
        assert!(up(4, -60.0) < 300 && up(12, -60.0) > 600);
        assert!((up(0, 60.0) as i32 - 500).abs() < 60, "{}", up(0, 60.0));
        // The change is smooth in the latitude: no step of the day's length for a step of a degree.
        let mut last = up(4, 40.0);
        for degrees in 41..=90 {
            let now = up(4, f64::from(degrees));
            assert!(
                now + 1 >= last && now - last < 120,
                "{degrees}: {last} {now}"
            );
            last = now;
        }
    }

    #[test]
    fn at_the_poles_it_is_day_for_half_the_year_and_night_for_the_other_half() {
        let all = |date, latitude, test: &dyn Fn(f32) -> bool| {
            (0..100).all(|n| test(on(f64::from(n) / 100.0, date, latitude).sun_elevation_degrees()))
        };
        // The north pole: the summer solstice's sun circles at about 22 degrees (the declination
        // eases from 23 to 21 over the day), the winter's is as far under.
        assert!(all(4, 90.0, &|e| (e - 22.2).abs() < 1.2));
        assert!(all(12, 90.0, &|e| (e + 22.2).abs() < 1.2));
        // The south pole is the other way round.
        assert!(all(12, -90.0, &|e| (e - 22.2).abs() < 1.2));
        assert!(all(4, -90.0, &|e| (e + 22.2).abs() < 1.2));
        // Polar day is a sky with no night in it; polar night one with nothing but.
        assert!((0..100).all(|n| on(f64::from(n) / 100.0, 4, 90.0).night == 0.0));
        assert!((0..100).all(|n| on(f64::from(n) / 100.0, 12, 90.0).night > 0.9));
        assert!((0..100).all(|n| on(f64::from(n) / 100.0, 12, 90.0).stars > 0.9));
        // At the pole the sun goes round the horizon, level, whatever the hour.
        let azimuth = |t: f64| Sun::new(on(t, 4, 90.0).sun, 0.1).unwrap().angles().0;
        assert!(
            (azimuth(0.5) - azimuth(0.25)).abs() > 1.0,
            "the sun goes round"
        );
        // The sun crosses the horizon at the equinoxes: half day, half night.
        let low = |date| {
            (0..100)
                .map(|n| {
                    on(f64::from(n) / 100.0, date, 90.0)
                        .sun_elevation_degrees()
                        .abs()
                })
                .fold(f32::MAX, f32::min)
        };
        assert!(low(0) < 5.0 && low(8) < 5.0);
        // Latitudes past the poles are the poles; a latitude that is not a number is the equator.
        assert_eq!(on(0.3, 4, 123.0), on(0.3, 4, 90.0));
        assert_eq!(on(0.3, 4, f64::NAN), on(0.3, 4, 0.0));
    }

    #[test]
    fn the_polar_circle_is_where_the_sun_stops_setting_at_the_solstice() {
        let elevations = |date, latitude| {
            (0..400).map(move |n| on(f64::from(n) / 400.0, date, latitude).sun_elevation_degrees())
        };
        let lowest = |date, latitude| elevations(date, latitude).fold(f32::MAX, f32::min);
        let highest = |date, latitude| elevations(date, latitude).fold(f32::MIN, f32::max);
        assert!(lowest(4, 62.0) < -1.0, "{}", lowest(4, 62.0));
        assert!(lowest(4, 70.0) > 0.0, "{}", lowest(4, 70.0));
        assert!(lowest(4, 90.0) > 20.0);
        assert!(
            highest(12, 62.0) > 1.0 && highest(12, 70.0) < 0.0,
            "{}",
            highest(12, 70.0)
        );
    }

    #[test]
    fn the_tilt_follows_the_point_under_the_camera_at_every_height_with_no_blend() {
        // The latitude of a position is that of the point under it, whatever the height.
        let ground = [3.0e6, 3.0e6, 4.0e6];
        let latitude = latitude_degrees(ground);
        assert!((latitude - (3.0e6f64 / (34.0e12f64).sqrt()).asin().to_degrees()).abs() < 1e-9);
        for height in [0.5, 1.0, 1.001, 2.0, 10.0, 1000.0] {
            let at = ground.map(|c| c * height);
            assert!((latitude_degrees(at) - latitude).abs() < 1e-9, "{height}");
        }
        // The poles, the equator, the south, the centre (where no point is under the camera) and
        // positions that are not numbers.
        assert!((latitude_degrees([0.0, 5.0, 0.0]) - 90.0).abs() < 1e-9);
        assert!((latitude_degrees([0.0, -5.0, 1e-9]) + 90.0).abs() < 1e-3);
        assert_eq!(latitude_degrees([7.0, 0.0, -3.0]), 0.0);
        assert_eq!(latitude_degrees([0.0; 3]), 0.0);
        assert_eq!(latitude_degrees([f64::NAN, 0.0, 0.0]), 0.0);
        assert!((latitude_degrees([0.0, 1.0, 1.0]) - 45.0).abs() < 1e-9);
        // The sky is a function of that latitude alone, so there is no blend to be had: a descent
        // from orbit lands on the ground's own sky at every height.
        for k in 0..8 {
            let height = 1.0 + f64::from(k) * 5.0;
            let lat = latitude_degrees(ground.map(|c| c * height));
            assert_eq!(on(0.4, 6, lat), on(0.4, 6, latitude), "{height}");
        }
    }

    #[test]
    fn the_directions_are_unit_vectors_and_the_moon_is_on_the_suns_circle() {
        for latitude in [-90.0, -45.0, 0.0, 30.0, 70.0, 90.0] {
            for date in [0, 4, 9, 12] {
                for n in 0..50 {
                    let sky = on(f64::from(n) / 50.0, date, latitude);
                    for v in [sky.sun, sky.moon, sky.axis] {
                        let l: f32 = v.iter().map(|c| c * c).sum::<f32>().sqrt();
                        assert!((l - 1.0).abs() < 1e-5, "{l}");
                    }
                    // The sun and the moon are the same angle from the sky's pole: on one circle.
                    let from_pole = |v: [f32; 3]| (0..3).map(|a| v[a] * sky.axis[a]).sum::<f32>();
                    assert!(
                        (from_pole(sky.sun) - from_pole(sky.moon)).abs() < 1e-4,
                        "{latitude} {date} {n}"
                    );
                    // And never at each other's place.
                    assert!(
                        angle_between(sky.sun, sky.moon) > 0.04,
                        "{latitude} {date} {n}"
                    );
                }
            }
        }
        // At a mid-latitude the moon is opposite the sun to within the moon's lead.
        let sky = on(0.2, 6, 30.0);
        assert!(angle_between(sky.sun, sky.moon).to_degrees() > 150.0);
    }

    #[test]
    fn the_night_comes_on_with_the_sun_going_down_at_any_place() {
        for latitude in [-60.0, 0.0, 50.0, 80.0] {
            let mut last = on(0.0, 6, latitude);
            for n in 1..1000 {
                let sky = on(f64::from(n) / 1000.0, 6, latitude);
                for (a, b) in [
                    (last.night, sky.night),
                    (last.stars, sky.stars),
                    (last.moon_visible, sky.moon_visible),
                ] {
                    assert!((a - b).abs() < 0.06, "{latitude} {n}: {a} {b}");
                }
                last = sky;
            }
        }
    }

    #[test]
    fn the_sun_is_continuous_over_midnight_over_the_new_year_and_over_latitude() {
        // The date turns with the day: no step of the sun where one day ends and the next begins,
        // not even at the end of the Year (day 15 to day 0).
        for latitude in [-70.0, 40.0, 75.0] {
            for (date, next) in [(5, 6), (15, 0)] {
                let (before, after) = (on(0.999_999, date, latitude), on(0.0, next, latitude));
                assert!(angle_between(before.sun, after.sun) < 1e-4, "{date}");
                assert!(angle_between(before.moon, after.moon) < 1e-4, "{date}");
            }
        }
        // The date wraps at the Year's length.
        assert_eq!(on(0.3, 19, 20.0), on(0.3, 3, 20.0));
        // A step of a tenth of a degree of latitude moves the sun by less than six tenths, at
        // any date or hour: a camera flying over the Planet drifts the sun, and jumps it only if it
        // goes far in a frame.
        for date in [0, 3, 4, 12] {
            for n in 0..20 {
                let t = f64::from(n) / 20.0;
                let mut last = on(t, date, -90.0);
                let mut latitude = -90.0;
                while latitude < 90.0 {
                    latitude += 0.1;
                    let sky = on(t, date, latitude);
                    let step = angle_between(last.sun, sky.sun).to_degrees();
                    assert!(step < 0.6, "date {date} t {t} lat {latitude}: {step}");
                    last = sky;
                }
            }
        }
    }

    #[test]
    fn the_stars_turn_about_the_pole_with_the_sun() {
        // At the solstice the sun's declination hardly moves in a day: the star it stands on is the
        // same at any time of the day, at any latitude.
        for latitude in [-60.0, 0.0, 50.0, 85.0] {
            let star = |t: f64| {
                let sky = on(t, 4, latitude);
                let rows = sky.star_rows();
                let v = sky.sun;
                let out: [f32; 3] =
                    std::array::from_fn(|r| (0..3).map(|c| rows[r][c] * v[c]).sum());
                out
            };
            let base = star(0.5);
            for t in [0.1, 0.3, 0.7, 0.9] {
                let off = angle_between(base, star(t)).to_degrees();
                assert!(off < 2.0, "{latitude} {t}: {off}");
            }
        }
        // The axis the sky turns about is the pole: as high above the horizon as the effective
        // latitude less the declination says (at 33 degrees the declination is all in the tilt).
        let sky = on(0.5, 0, 33.0);
        let effective = 33.0 + LEAN_DEGREES * (33.0f64 * DEGREES).cos().powi(LEAN_FADE_POWER);
        let pole = effective - declination(0, 0.5).to_degrees();
        assert!((f64::from(sky.axis[1]).asin().to_degrees() - pole).abs() < 0.01);
        // At a pole it is the zenith (and the declination is all in the circle); at the equator at
        // the equinox it is today's.
        assert!((on(0.5, 0, 90.0).axis[1] - 1.0).abs() < 1e-3);
        assert!(near(on(0.0, 0, 0.0).axis, DaySky::at(0.0).axis, 1e-5));
    }

    #[test]
    fn a_camera_that_goes_over_the_planet_jumps_the_sun_only_when_it_goes_far() {
        let mut daylight = Daylight::new();
        assert!(daylight.step_on(0.4, 6, 40.0, 0).jumped);
        // A walk across a few degrees of latitude is a drift.
        let mut latitude = 40.0;
        for _ in 0..200 {
            latitude += 0.005;
            assert!(!daylight.step_on(0.4, 6, latitude, 0).jumped, "{latitude}");
        }
        // A Zoom or a flight that puts it 80 degrees away is a jump, and the next frame is not.
        assert!(daylight.step_on(0.4, 6, -40.0, 0).jumped);
        assert!(!daylight.step_on(0.4, 6, -40.0, 0).jumped);
        // So is a date set, whatever the date is set to.
        assert!(daylight.step_on(0.4, 6, -40.0, 1).jumped);
    }

    #[test]
    fn the_golden_hour_is_where_the_sun_is_8_degrees_up_on_its_way_down_or_up() {
        for (date, latitude) in [
            (3, 0.0),
            (3, 46.0),
            (12, 45.0),
            (4, -30.0),
            (8, 60.0),
            (3, 70.0),
        ] {
            for rising in [false, true] {
                let t = golden_hour(date, latitude, rising).expect("the sun crosses 8 degrees");
                let sky = on(t, date, latitude);
                assert!(
                    (sky.sun_elevation_degrees() - 8.0).abs() < 1e-3,
                    "{date} {latitude}: {}",
                    sky.sun_elevation_degrees()
                );
                // Evening is after noon and morning before it.
                assert_eq!(t > 0.5, !rising, "{date} {latitude} {t}");
            }
        }
        // At the pinned place it is the hero time, to within a minute of a half-hour day.
        let t = golden_hour(PINNED_DATE, HERO_LATITUDE_DEGREES, false).unwrap();
        assert!((t - hero_time_of_day()).abs() < 0.001, "{t}");
        let t = golden_hour(PINNED_DATE, HERO_LATITUDE_DEGREES, true).unwrap();
        assert!((t - (1.0 - hero_time_of_day())).abs() < 0.001, "{t}");
        // Where the sun does not cross 8 degrees there is no golden hour.
        assert_eq!(golden_hour(4, 90.0, false), None, "polar day at 23 degrees");
        assert_eq!(golden_hour(12, 90.0, true), None, "polar night");
        assert_eq!(
            golden_hour(12, 80.0, false),
            None,
            "a noon sun under 8 degrees"
        );
    }

    #[test]
    fn the_angle_between_is_right_for_small_and_large_angles() {
        let a = [0.0, 1.0, 0.0];
        assert!(angle_between(a, a).abs() < 1e-7);
        assert!((angle_between(a, [1.0, 0.0, 0.0]) - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert!((angle_between(a, [0.0, -1.0, 0.0]) - std::f32::consts::PI).abs() < 1e-6);
        let tiny = [1e-4f32.sin(), 1e-4f32.cos(), 0.0];
        assert!((angle_between(a, tiny) - 1e-4).abs() < 1e-8);
    }
}
