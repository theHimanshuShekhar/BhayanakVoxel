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
//! the time of day, the date in the Year and the latitude of the point under the camera. The time
//! of day is still one for the whole Planet; the sun's path is tilted by the latitude and by the
//! date, as the real sun's is (the declination follows [`AXIAL_TILT_DEGREES`] over the Year of
//! [`YEAR_DAYS`] days, counted from the spring equinox). That gives a lower winter sun, polar day and
//! night, and opposite seasons in the two hemispheres. The Planet's poles are on the world's `y`
//! axis, north up, so latitude is the angle of a position above the `xz` plane. [`DaySky::on`]
//! has no height in it: the tilt follows the point under the camera at every height, from the
//! ground to orbit and during Zoom, with no blend.
//!
//! [`DaySky::at`] is the sky with no place: the sun path of the hero fit above, the same for every
//! place and day, which the goldens that name a time of day alone hold. At [`PINNED_DATE`] and
//! [`REFERENCE_LATITUDE_DEGREES`] the new sky's sun at [`hero_time_of_day`] is within a degree of
//! the old one's, so what pins that place and date (look-dev, and a new Planet's start) keeps the
//! hero look. A place's own golden hour is [`golden_hour`].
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

/// The latitude that look-dev and the goldens pin, in degrees: the equator. There the day is 12
/// hours all year and the sun rises and sets at the clock's quarter and three quarters, as the
/// hero fit's does; at [`PINNED_DATE`] the new sun at [`hero_time_of_day`] is 0.1 degrees off the
/// old one's. A Planet's own Spawn is at its own latitude: see [`golden_hour`].
pub const REFERENCE_LATITUDE_DEGREES: f64 = 0.0;

const DEGREES: f64 = std::f64::consts::PI / 180.0;

/// The circle the sun and the moon go along, in the local frame.
struct Orbit {
    /// The point of the circle at angle 0 (sunrise), a unit vector on the horizon.
    rise: [f64; 3],
    /// The point at a quarter of the way round (noon).
    noon: [f64; 3],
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
        Self { rise, noon }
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
    /// Whether this is a place's sky ([`DaySky::on`]), whose local frame is the Planet's own, north
    /// aligned ([`LocalFrame::for_sky`]); [`DaySky::at`]'s is in the camera's own.
    pub on_planet: bool,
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
/// Year's phase, where the phase is 0 at the spring equinox and runs on through the day.
fn declination(date: u32, time_of_day: f64) -> f64 {
    let phase = (f64::from(date % YEAR_DAYS) + time_of_day) / f64::from(YEAR_DAYS);
    AXIAL_TILT_DEGREES * DEGREES * (std::f64::consts::TAU * phase).sin()
}

/// The sun's hour angle at a time of day, in radians: 0 at noon, growing to the west.
fn hour_angle(time_of_day: f64) -> f64 {
    (time_of_day - 0.5) * std::f64::consts::TAU
}

/// The direction of a point of the sky at `declination` and `hour` angle, seen from `latitude`, in
/// the horizon frame `[east, north, up]`.
fn sun_enu(latitude: f64, declination: f64, hour: f64) -> [f64; 3] {
    let (sin_lat, cos_lat) = latitude.sin_cos();
    let (sin_dec, cos_dec) = declination.sin_cos();
    let (sin_h, cos_h) = hour.sin_cos();
    [
        -cos_dec * sin_h,
        sin_dec * cos_lat - cos_dec * sin_lat * cos_h,
        sin_dec * sin_lat + cos_dec * cos_lat * cos_h,
    ]
}

/// The sun's elevation at a place, date and time, in radians.
fn elevation_at(latitude: f64, date: u32, time_of_day: f64) -> f64 {
    sun_enu(
        latitude,
        declination(date, time_of_day),
        hour_angle(time_of_day),
    )[2]
    .clamp(-1.0, 1.0)
    .asin()
}

/// How far the horizon frame `[east, north, up]` is turned about the up from the sky's local
/// frame (`x` to the side, `z` to the back), in radians: the bearing of north from the local `z`,
/// towards the local `x`. It is fixed by the hero fit: at the reference place, on [`PINNED_DATE`],
/// at [`hero_time_of_day`] the sun stands at hero light B's azimuth.
fn north_bearing() -> f64 {
    static BEARING: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *BEARING.get_or_init(|| {
        let t = hero_time_of_day();
        let [east, north, _] = sun_enu(
            REFERENCE_LATITUDE_DEGREES * DEGREES,
            declination(PINNED_DATE, t),
            hour_angle(t),
        );
        // The sun's bearing from north towards the west is atan2(-east, north), and the local
        // azimuth is that plus the north's bearing.
        f64::from(DEFAULT_AZIMUTH) - (-east).atan2(north)
    })
}

/// The horizon frame's vector `[east, north, up]` in the sky's local frame.
fn enu_to_local([east, north, up]: [f64; 3]) -> [f64; 3] {
    let (sin_a, cos_a) = north_bearing().sin_cos();
    [
        -east * cos_a + north * sin_a,
        up,
        east * sin_a + north * cos_a,
    ]
}

/// The time of day at which the sun, going up or down through [`DEFAULT_ELEVATION`] (hero light
/// B's 8 degrees) on `date` at `latitude_degrees`, is at golden hour: in the morning if `rising`,
/// else in the evening. `None` where the sun never crosses it (polar day, or polar night, or a
/// noon sun below it). At [`REFERENCE_LATITUDE_DEGREES`] on [`PINNED_DATE`] it is within a few
/// minutes of [`hero_time_of_day`] (or its mirror).
pub fn golden_hour(date: u32, latitude_degrees: f64, rising: bool) -> Option<f64> {
    let latitude = clamp_latitude(latitude_degrees) * DEGREES;
    let hero = f64::from(DEFAULT_ELEVATION);
    let above = |t: f64| elevation_at(latitude, date, t) > hero;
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
    for _ in 0..50 {
        let mid = 0.5 * (high + low);
        if above(mid) {
            high = mid;
        } else {
            low = mid;
        }
    }
    Some((0.5 * (high + low)).rem_euclid(1.0))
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
            on_planet: false,
        }
    }

    /// The sky of a place (#339): at `time_of_day` (wrapped into `[0, 1)`), on `date` (the day in
    /// the Year, wrapped at [`YEAR_DAYS`]), at `latitude_degrees` (north positive, clamped to the
    /// poles; not-finite is the equator). The directions are in the local frame that
    /// [`LocalFrame::for_sky`] gives, whose horizon has the Planet's north in it at a fixed
    /// bearing, so that a place's sun is where it is in the world whatever way the camera was
    /// carried.
    ///
    /// The sun is where the real one is: it goes round the celestial pole, which is `latitude`
    /// above the north horizon, along a circle `declination` from the celestial equator. The
    /// declination is [`AXIAL_TILT_DEGREES`] times the sine of the Year's phase, which runs on
    /// through the day so that the sun never jumps at midnight. The moon is full: opposite the sun
    /// in the sky, as far round the same turn as [`MOON_PHASE_OFFSET`] ahead of it. Day and night,
    /// the stars and the moon's disc follow the sun's elevation as they do for [`DaySky::at`].
    pub fn on(time_of_day: f64, date: u32, latitude_degrees: f64) -> DaySky {
        let t = if time_of_day.is_finite() {
            time_of_day.rem_euclid(1.0)
        } else {
            0.0
        };
        let latitude = clamp_latitude(latitude_degrees) * DEGREES;
        let declination = declination(date, t);
        let hour = hour_angle(t);
        let to_local = |v: [f64; 3]| enu_to_local(v).map(|c| c as f32);
        let sun = to_local(sun_enu(latitude, declination, hour));
        // The opposite point of the sun's sky, a little further along the turn.
        let moon = to_local(sun_enu(
            latitude,
            -declination,
            hour + std::f64::consts::PI + MOON_PHASE_OFFSET * DEGREES,
        ));
        // The sky turns about the pole as the sun does, the sun going the way of a negative turn
        // about it; the star matrix undoes `turn` about `axis`, so the axis is the pole reversed.
        let pole = [0.0, latitude.cos(), latitude.sin()];
        let axis = to_local(pole).map(|c| -c);
        let elevation = sun[1].clamp(-1.0, 1.0).asin().to_degrees();
        DaySky {
            time_of_day: t,
            sun,
            moon,
            night: 1.0 - smoothstep(-24.0, -4.0, elevation),
            stars: 1.0 - smoothstep(-18.0, -6.0, elevation),
            moon_visible: 1.0 - smoothstep(0.0, 30.0, elevation),
            turn: hour as f32,
            axis,
            on_planet: true,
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

    /// The frame that a place's sky ([`DaySky::on`]) is in: the Planet's north aligned. The local
    /// up is the camera's `horizon_up`, and the local frame is turned about it so that the north of
    /// the sky's horizon (see [`north_bearing`]) is towards the Planet's north pole (the world's
    /// `+y`) along the ground. At a pole, where no way is north, it is the way the zero-yaw camera
    /// looks away from.
    pub fn on_planet(camera: &Camera) -> Self {
        let up = camera.horizon_up;
        let along = up[1];
        let north = std::array::from_fn::<f64, 3, _>(|a| [0.0, 1.0, 0.0][a] - up[a] * along);
        let length = north.iter().map(|c| c * c).sum::<f64>().sqrt();
        let north = if length > 1e-6 {
            north.map(|c| c / length)
        } else {
            camera.back.map(|c| -c)
        };
        let east = cross(north, up);
        let (sin_a, cos_a) = north_bearing().sin_cos();
        // See `enu_to_local`: the local `back` is `cos a * north + sin a * east`, the `side` the up
        // crossed with it.
        let back = std::array::from_fn(|i| cos_a * north[i] + sin_a * east[i]);
        Self {
            side: cross(up, back),
            up,
            back,
        }
    }

    /// The frame that `sky` is in for a frame seen from `camera`: the Planet's for a place's sky,
    /// the camera's own for the sky of a time of day alone.
    pub fn for_sky(camera: &Camera, sky: &DaySky) -> Self {
        if sky.on_planet {
            Self::on_planet(camera)
        } else {
            Self::of(camera)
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

    #[test]
    fn at_the_pinned_date_and_place_the_hero_sun_is_where_it_was_within_a_degree() {
        let hero = hero_time_of_day();
        let old = DaySky::at(hero);
        let new = on(hero, PINNED_DATE, REFERENCE_LATITUDE_DEGREES);
        let off = angle_between(old.sun, new.sun).to_degrees();
        assert!(off < 1.0, "{off} degrees: {:?} {:?}", old.sun, new.sun);
        // The same all through the golden hour: a quarter of an hour of the day either side.
        for dt in [-0.01, 0.01] {
            let off = angle_between(
                DaySky::at(hero + dt).sun,
                on(hero + dt, PINNED_DATE, REFERENCE_LATITUDE_DEGREES).sun,
            )
            .to_degrees();
            assert!(off < 1.5, "{dt}: {off}");
        }
        // The light that follows the sun's height is the same: no night and no stars, and the moon's
        // disc as faint as it was.
        assert_eq!((new.night, new.stars), (old.night, old.stars));
        assert!((new.moon_visible - old.moon_visible).abs() < 0.02);
    }

    #[test]
    fn at_the_equator_the_day_is_twelve_hours_all_year_as_the_old_sky_has_it() {
        for date in [0, 4, 8, 12] {
            for (time, up) in [(0.26, true), (0.24, false), (0.74, true), (0.76, false)] {
                let sky = on(time, date, 0.0);
                assert_eq!(sky.sun[1] > 0.0, up, "date {date}, time {time}");
            }
            let count = (0..1000)
                .filter(|n| on(f64::from(*n) / 1000.0, date, 0.0).sun[1] > 0.0)
                .count();
            assert!((499..=501).contains(&count), "date {date}: {count}");
        }
        // Near the equinox the sun rises due east and goes through the zenith: its path is the old
        // sky's in timing and in shape, but runs straight up (the old sky leans it 25 degrees, to
        // reach hero light B). Noon is half a day after the equinox's midnight: a declination of
        // 4.5 degrees, so the sun is 4.5 degrees off the zenith.
        assert!((noon(0, 0.0) - 85.5).abs() < 0.5, "{}", noon(0, 0.0));
        assert!((noon(8, 0.0) - 85.5).abs() < 0.5);
        assert!((DaySky::at(0.5).sun_elevation_degrees() - 65.0).abs() < 1e-3);
    }

    #[test]
    fn the_winter_sun_is_lower_than_the_summer_one_at_45_degrees_and_the_hemispheres_are_opposite()
    {
        // The summer solstice is day 4 and the winter's day 12 (spring is days 0 to 3).
        let (summer, winter) = (noon(4, 45.0), noon(12, 45.0));
        assert!((summer - 68.0).abs() < 0.5, "{summer}");
        assert!((winter - 22.0).abs() < 0.5, "{winter}");
        assert!(summer > winter + 40.0);
        // The same sun is the other way round in the south.
        let (south_summer, south_winter) = (noon(12, -45.0), noon(4, -45.0));
        assert!((south_summer - summer).abs() < 0.5, "{south_summer}");
        assert!((south_winter - winter).abs() < 0.5, "{south_winter}");
        assert!(noon(4, 45.0) > noon(4, -45.0) && noon(12, 45.0) < noon(12, -45.0));
        // The equinoxes are in between: the sun is 4.5 degrees north of the equator at noon of
        // day 0 and as far south at noon of day 8.
        assert!((noon(0, 45.0) - 49.5).abs() < 0.5, "{}", noon(0, 45.0));
        assert!((noon(8, 45.0) - 40.5).abs() < 0.5, "{}", noon(8, 45.0));
        assert!((noon(0, -45.0) - 40.5).abs() < 0.5 && (noon(8, -45.0) - 49.5).abs() < 0.5);
        // Spring is the way to summer, autumn the way to winter.
        assert!(noon(0, 45.0) < noon(2, 45.0) && noon(2, 45.0) < noon(4, 45.0));
        assert!(noon(8, 45.0) > noon(10, 45.0) && noon(10, 45.0) > noon(12, 45.0));
    }

    #[test]
    fn the_days_are_longer_in_summer_and_shorter_in_winter() {
        let up = |date, latitude| {
            (0..1000)
                .filter(|n| on(f64::from(*n) / 1000.0, date, latitude).sun[1] > 0.0)
                .count()
        };
        assert!(
            up(4, 45.0) > 600 && up(12, 45.0) < 400,
            "{} {}",
            up(4, 45.0),
            up(12, 45.0)
        );
        assert!(up(4, -45.0) < 400 && up(12, -45.0) > 600);
        assert!((up(0, 45.0) as i32 - 500).abs() < 40, "{}", up(0, 45.0));
    }

    #[test]
    fn at_the_poles_it_is_day_for_half_the_year_and_night_for_the_other_half() {
        let all = |date, latitude, test: &dyn Fn(f32) -> bool| {
            (0..100).all(|n| test(on(f64::from(n) / 100.0, date, latitude).sun_elevation_degrees()))
        };
        // The north pole: the summer solstice's sun circles at about 23 degrees (it is the
        // declination, and eases from 23 to 21 over the day), the winter's is as far under.
        assert!(all(4, 90.0, &|e| (e - 22.0).abs() < 1.5));
        assert!(all(12, 90.0, &|e| (e + 22.0).abs() < 1.5));
        // The south pole is the other way round.
        assert!(all(12, -90.0, &|e| (e - 22.0).abs() < 1.5));
        assert!(all(4, -90.0, &|e| (e + 22.0).abs() < 1.5));
        // Polar day is a sky with no night in it and polar night one with nothing but.
        assert!((0..100).all(|n| on(f64::from(n) / 100.0, 4, 90.0).night == 0.0));
        assert!((0..100).all(|n| on(f64::from(n) / 100.0, 12, 90.0).night > 0.9));
        assert!((0..100).all(|n| on(f64::from(n) / 100.0, 12, 90.0).stars > 0.9));
        // The sun crosses the horizon at the equinoxes, the day the Year turns from half to half.
        assert!(on(0.5, 0, 90.0).sun_elevation_degrees().abs() < 5.0);
        assert!(on(0.5, 8, 90.0).sun_elevation_degrees().abs() < 5.0);
        // Latitudes past the poles are the poles; a latitude that is not a number is the equator.
        assert_eq!(on(0.3, 4, 123.0), on(0.3, 4, 90.0));
        assert_eq!(on(0.3, 4, f64::NAN), on(0.3, 4, 0.0));
    }

    #[test]
    fn the_tilt_follows_the_point_under_the_camera_at_every_height_with_no_blend() {
        // The latitude of a position is that of the point under it, whatever the height.
        let ground = [3.0e6, 3.0e6, 4.0e6];
        let latitude = latitude_degrees(ground);
        assert!((latitude - (3.0e6f64 / (34.0e12f64).sqrt()).asin().to_degrees()).abs() < 1e-9);
        for height in [1.0, 1.001, 2.0, 10.0, 1000.0] {
            let at = ground.map(|c| c * height);
            assert!((latitude_degrees(at) - latitude).abs() < 1e-9, "{height}");
        }
        // The poles, the equator, the south and the centre, where no point is under the camera.
        assert!((latitude_degrees([0.0, 5.0, 0.0]) - 90.0).abs() < 1e-9);
        assert!((latitude_degrees([0.0, -5.0, 1e-9]) + 90.0).abs() < 1e-3);
        assert_eq!(latitude_degrees([7.0, 0.0, -3.0]), 0.0);
        assert_eq!(latitude_degrees([0.0; 3]), 0.0);
        assert_eq!(latitude_degrees([f64::NAN, 0.0, 0.0]), 0.0);
        // And the sky is a function of that latitude alone, so there is no blend to be had: the
        // latitude steps of a descent from orbit land on the same skies as the ground's.
        let same = (0..8).all(|k| {
            let height = 1.0 + f64::from(k) * 5.0;
            let lat = latitude_degrees(ground.map(|c| c * height));
            on(0.4, 6, lat) == on(0.4, 6, latitude)
        });
        assert!(same);
    }

    #[test]
    fn the_directions_are_unit_vectors_and_the_moon_is_full_opposite_the_sun() {
        for latitude in [-90.0, -45.0, 0.0, 30.0, 90.0] {
            for date in [0, 4, 9, 12] {
                for n in 0..50 {
                    let sky = on(f64::from(n) / 50.0, date, latitude);
                    for v in [sky.sun, sky.moon, sky.axis] {
                        let l: f32 = v.iter().map(|c| c * c).sum::<f32>().sqrt();
                        assert!((l - 1.0).abs() < 1e-5, "{l}");
                    }
                    // Up to the 15 degrees of the moon's lead and the declination: opposite.
                    let apart = angle_between(sky.sun, sky.moon).to_degrees();
                    assert!(apart > 155.0 && apart <= 180.0 + 1e-3, "{apart}");
                }
            }
        }
        // The full moon is as high in winter as the sun is in summer.
        let moon_at_midnight = |date, latitude| on(0.0, date, latitude).moon_elevation_degrees();
        assert!(moon_at_midnight(12, 45.0) > moon_at_midnight(4, 45.0) + 25.0);
    }

    #[test]
    fn the_night_comes_on_with_the_sun_going_down_at_any_place() {
        let mut last = on(0.0, 6, 50.0);
        for n in 1..=1000 {
            let sky = on(f64::from(n) / 1000.0, 6, 50.0);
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
    fn the_sun_is_continuous_over_midnight_and_over_the_new_year() {
        // The date turns with the day: no step of the sun where one day ends and the next begins,
        // not even at the end of the Year (day 15 to day 0).
        for (date, next) in [(5, 6), (15, 0)] {
            let before = on(0.999_999, date, 40.0);
            let after = on(0.0, next, 40.0);
            assert!(angle_between(before.sun, after.sun) < 1e-4, "{date}");
            assert!(angle_between(before.moon, after.moon) < 1e-4, "{date}");
        }
        // The date wraps at the Year's length.
        assert_eq!(on(0.3, 19, 20.0), on(0.3, 3, 20.0));
    }

    #[test]
    fn the_golden_hour_is_where_the_sun_is_8_degrees_up_on_its_way_down_or_up() {
        for (date, latitude) in [(3, 0.0), (3, 45.0), (12, 45.0), (4, -30.0), (8, 60.0)] {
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
        // At the pinned place it is the hero time, within a few minutes of a half-hour day.
        let t = golden_hour(PINNED_DATE, REFERENCE_LATITUDE_DEGREES, false).unwrap();
        assert!((t - hero_time_of_day()).abs() < 0.002, "{t}");
        // Where the sun does not cross 8 degrees there is no golden hour.
        assert_eq!(golden_hour(4, 90.0, false), None, "polar day at 23 degrees");
        assert_eq!(golden_hour(12, 90.0, true), None, "polar night");
        assert_eq!(
            golden_hour(12, 80.0, false),
            None,
            "a noon sun under 8 degrees"
        );
    }

    /// A camera `height` Voxels above the point at `latitude` and `longitude` degrees, its frame
    /// carried from the `y` axis by way of `via`.
    fn planet_camera(latitude: f64, longitude: f64, height: f64, via: [f64; 3]) -> Camera {
        let (lat, lon) = (latitude.to_radians(), longitude.to_radians());
        let up = [lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos()];
        let mut camera = Camera::looking_at([0.0, 0.0, 0.0], [0.0, 0.0, -1.0]);
        camera.position = up.map(|c| c * height);
        camera.carry_up(via);
        camera.carry_up(camera.position);
        camera
    }

    #[test]
    fn a_places_sun_is_where_it_is_in_the_world_however_the_camera_was_carried() {
        let sky = on(0.55, 5, 38.0);
        let a = planet_camera(38.0, 70.0, 6.4e6, [1.0, 0.0, 0.0]);
        let b = planet_camera(38.0, 70.0, 6.4e6, [-0.3, -0.2, 1.0]);
        // The frames differ by a yaw, and the worlds' suns do not.
        assert!(angle_between(a.back.map(|c| c as f32), b.back.map(|c| c as f32)) > 0.1);
        let (fa, fb) = (LocalFrame::for_sky(&a, &sky), LocalFrame::for_sky(&b, &sky));
        let (wa, wb) = (fa.to_world(sky.sun), fb.to_world(sky.sun));
        assert!(near(wa, wb, 1e-4), "{wa:?} {wb:?}");
        // The sky with no place is in the camera's own frame, as it was.
        let old = DaySky::at(0.55);
        assert_eq!(LocalFrame::for_sky(&a, &old), LocalFrame::of(&a));
        assert!(!old.on_planet && sky.on_planet);
        // The sun is as high above this camera's horizon as the sky says.
        let up = a.horizon_up.map(|c| c as f32);
        let height: f32 = (0..3).map(|i| wa[i] * up[i]).sum();
        assert!((height - sky.sun[1]).abs() < 1e-4);
    }

    #[test]
    fn the_noon_sun_is_south_of_the_zenith_in_the_north_and_north_of_it_in_the_south() {
        let toward_north = |latitude: f64, date: u32| -> f32 {
            let camera = planet_camera(latitude, 20.0, 6.4e6, [0.0, 0.0, 1.0]);
            let sky = on(0.5, date, latitude);
            let world = LocalFrame::for_sky(&camera, &sky).to_world(sky.sun);
            // The world's north along this ground: the pole's way, less the up.
            let up = camera.horizon_up;
            let pole: [f64; 3] = std::array::from_fn(|a| [0.0, 1.0, 0.0][a] - up[a] * up[1]);
            let l = pole.iter().map(|c| c * c).sum::<f64>().sqrt();
            (0..3).map(|a| world[a] * (pole[a] / l) as f32).sum()
        };
        assert!(toward_north(45.0, 8) < -0.3, "{}", toward_north(45.0, 8));
        assert!(toward_north(-45.0, 8) > 0.3);
        // In the tropics in the summer it can be either: north of the zenith at 10 degrees in
        // the northern summer, south of it in the winter.
        assert!(toward_north(10.0, 4) > 0.0 && toward_north(10.0, 12) < 0.0);
        // The sun at a place's own noon is up in the world's `y` as well in the north's summer.
        assert!(toward_north(60.0, 4) < 0.0);
    }

    #[test]
    fn the_sun_goes_from_east_to_west_through_the_south_in_the_north() {
        let camera = planet_camera(40.0, -30.0, 6.4e6, [1.0, 0.0, 0.0]);
        let world = |t: f64| {
            let sky = on(t, 8, 40.0);
            LocalFrame::for_sky(&camera, &sky).to_world(sky.sun)
        };
        // East of the camera is the direction of the way of the sun's rise: west to east is the
        // way the longitude grows (the pole is +y, `x` to `z` is east), so east is
        // `up x north`... The sun is east of the meridian in the morning and west in the evening.
        let up = camera.horizon_up;
        let pole: [f64; 3] = std::array::from_fn(|a| [0.0, 1.0, 0.0][a] - up[a] * up[1]);
        let l = pole.iter().map(|c| c * c).sum::<f64>().sqrt();
        let north = pole.map(|c| c / l);
        let east = cross(north, up);
        let along = |v: [f32; 3]| (0..3).map(|a| f64::from(v[a]) * east[a]).sum::<f64>();
        assert!(along(world(0.3)) > 0.3 && along(world(0.7)) < -0.3);
        assert!(along(world(0.5)).abs() < 0.05);
    }

    #[test]
    fn at_a_pole_the_frame_still_has_a_horizon() {
        let mut camera = Camera::looking_at([0.0, 0.0, 0.0], [0.0, 0.0, -1.0]);
        camera.position = [0.0, 6.4e6, 0.0];
        camera.carry_up(camera.position);
        let frame = LocalFrame::on_planet(&camera);
        for axis in [frame.side, frame.up, frame.back] {
            let l: f64 = axis.iter().map(|c| c * c).sum::<f64>().sqrt();
            assert!((l - 1.0).abs() < 1e-9, "{l}");
        }
        let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f64>();
        assert!(dot(frame.side, frame.back).abs() < 1e-9 && dot(frame.up, frame.back).abs() < 1e-9);
    }

    #[test]
    fn the_stars_turn_about_the_pole_with_the_sun() {
        // At the solstice the sun's declination hardly moves in a day: the star it stands on is the
        // same at any time of the day, at any latitude.
        for latitude in [-60.0, 0.0, 50.0] {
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
                assert!(off < 1.5, "{latitude} {t}: {off}");
            }
        }
        // The axis the sky turns about is the pole: as high above the horizon as the latitude.
        let sky = on(0.3, 4, 33.0);
        assert!((sky.axis[1].abs().asin().to_degrees() - 33.0).abs() < 1e-3);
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
        // A Zoom or a flight that puts it 40 degrees away is a jump, and the next frame is not.
        assert!(daylight.step_on(0.4, 6, -10.0, 0).jumped);
        assert!(!daylight.step_on(0.4, 6, -10.0, 0).jumped);
        // So is a date set.
        assert!(daylight.step_on(0.4, 12, -10.0, 1).jumped);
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
