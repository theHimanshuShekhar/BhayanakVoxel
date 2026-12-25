//! **The night stopgap, which [The night look](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/490)
//! (#490) removes.** Under the new light (#486) a real Moon and real starlight would be black until
//! the night is built, so the night keeps the numbers it had before: the Moon's light, size and
//! disc, and the faint floor of the night sky. None of them is physical. Everything that is a
//! stopgap for the night is in this file.
//!
//! They are in U (1 U is about 7 200 cd/m²), the unit of the sun's 4.87.

use crate::atmosphere::NightFloor;

/// Half the Moon's angular size in radians: the radius of its disc in the sky and of the light it
/// casts. About 3.4 degrees, a big, soft Moon (twelve times the real one's).
pub const MOON_ANGULAR_RADIUS: f32 = 0.06;

/// The Moon's light on a surface that faces it above the air, as a multiple of the surface's
/// colour (the sun's `Atmosphere::sun_light` is the same kind of number): dim and cool, far
/// brighter than the real Moon's share of the sun's.
pub const MOON_LIGHT: [f32; 3] = [0.018, 0.020, 0.038];

/// The Moon's disc as the sky shows it: its radiance, pale and cool. The disc is added to the sky
/// and the light it stands for is the key light's, so nothing counts it twice (see
/// `tracer::KeyLight`).
pub const MOON_DISC: [f32; 3] = [0.30, 0.29, 0.38];

/// The floor of the night sky: a pastel lilac, brighter and mauve at the horizon and a deeper
/// violet overhead.
pub const NIGHT_FLOOR: NightFloor = NightFloor {
    horizon: [0.040, 0.026, 0.062],
    zenith: [0.012, 0.007, 0.030],
};

/// How many times over the camera counts the night's light (`camera_exposure.rs`): the values
/// above are far brighter for the sun's than a real night's, and the camera would open on them
/// until night looked like day.
pub const CAMERA_WEIGHT: f32 = 15.0;

/// What the grey of the auto-exposure is at full night, and where no sky reaches, as a share of
/// middle grey: a night's dim scene shown as bright as a day's would look like day (#203). Fitted so
/// that night views from the ground are as bright on screen as before the new light (mean of 8-bit
/// luminance within 5 levels).
pub const GREY_SHARE: f32 = 0.42;
