//! The night look (#490, `docs/look.md` "Night"): the real Moon's light and size, the faint glow of
//! the night sky, and the night Grade's strength, which nothing but the camera's picture reads.
//!
//! The light values are in U (1 U is about 7 200 cd/m²), the unit of the sun's 4.87. All of it is
//! neutral: **no light is tinted**. The violet of the night is a grade of what the camera sees of
//! the sky, the far haze and the water's mirror (`sky.wgsl`, `water.wgsl`), and the silver-blue of
//! the ground a grade of dim pixels (`post.wgsl`).

use crate::atmosphere::NightFloor;

/// Half the Moon's angular size in radians, larger than life (the real one's is 0.0045) until its
/// orbit sets the size (#398).
pub const MOON_ANGULAR_RADIUS: f32 = 0.03;

/// The full Moon's light above the air on a surface that faces it, as a multiple of the surface's
/// colour (the sun's `Atmosphere::sun_light` is the same kind of number): about 0.65 lux. A real
/// full Moon gives 0.05 to 0.3; this one is brighter than life, so that a player can walk by it,
/// and about the most that leaves the camera at its night limit with the Moon overhead (#490).
pub const MOON_LIGHT: [f32; 3] = [2.8e-5; 3];

/// How much more muted ([`NightLook::mute`]) dim land is where all the night's light is the
/// Moon's. With `post::MOONLIT_COOL` it makes moonlit land read cool and blue, though the air
/// reddens the Moon's light.
pub const MOONLIT_MUTE: f32 = 0.27;

/// The night Grade's mute on land for a night whose light is `share` the Moon's
/// ([`crate::camera_exposure::moon_share`]): `mute` itself with no Moon, and none of a `mute` of 0.
pub fn moonlit_mute(mute: f32, share: f32) -> f32 {
    (mute * (1.0 + MOONLIT_MUTE * share.clamp(0.0, 1.0))).min(1.0)
}

/// The night sky's own glow, which the physical model leaves black: real starlight is nothing at
/// the night limit. Added to the sky and to the haze far ground fades into, and it lights the
/// ground as that sky. It is what a new Moon's skyline shows against.
pub const SKY_GLOW: NightFloor = NightFloor {
    horizon: [2.0e-6; 3],
    zenith: [1.2e-6; 3],
};

/// The sun's elevations, in degrees, over which the evening goes from day to night: the
/// twilight's end (the astronomical one) and sunset.
pub const DUSK_DEGREES: [f32; 2] = [-18.0, 0.0];

/// How far the evening is from day (0, the sun on the horizon or over it) to night (1, at the
/// twilight's end and under it) with the sun `elevation_degrees` over the horizon, evenly in the
/// sun's elevation. The camera spreads the fall in brightness over it (`post.wgsl`
/// `exposure_adapt`).
pub fn dusk(elevation_degrees: f32) -> f32 {
    let [night, day] = DUSK_DEGREES;
    ((day - elevation_degrees) / (day - night)).clamp(0.0, 1.0)
}

/// How much of the night Grade there is with the sun `elevation_degrees` over the horizon: none by
/// day, all of it at the twilight's end. It comes in behind the dark ([`dusk`] to the power of one
/// and a half), so that there is no violet sky over bright land.
pub fn grade_weight(elevation_degrees: f32) -> f32 {
    let x = dusk(elevation_degrees);
    x * x.sqrt()
}

/// The sun's elevations, in degrees, over which its light leaves the air: all of it at the second
/// and over it, none from the first down, as on Earth, where the last twilight ends at -18°. This
/// Planet has 31 km of air over a 100 km radius, so sunlight reaches far round it: without the
/// fade the midnight sky is as bright as Earth's dusk, thousands of times the Moon's light.
pub const TWILIGHT_FADE_DEGREES: [f32; 2] = [-18.0, -6.0];
/// The stops the fade has taken off at the first of [`TWILIGHT_FADE_DEGREES`].
pub const TWILIGHT_FADE_STOPS: f32 = 16.0;

/// What the sun's light on the air is multiplied by with the sun `elevation_degrees` over the
/// horizon, for a camera with `lift` of the air over it (1 on the ground, 0 from the top of the
/// air, whence the lit limb is as the air makes it: `post::lift_in_the_air`).
pub fn twilight(elevation_degrees: f32, lift: f32) -> f32 {
    let [gone, full] = TWILIGHT_FADE_DEGREES;
    let x = ((full - elevation_degrees) / (full - gone)).clamp(0.0, 1.0);
    (-TWILIGHT_FADE_STOPS * x * x * (3.0 - 2.0 * x) * lift.clamp(0.0, 1.0)).exp2()
}

/// The radiance of the Moon's disc for its light `light`: a disc of that angular radius that gives
/// a facing surface that light, so the disc goes dark with the new Moon's light.
pub fn disc_radiance(light: [f32; 3], angular_radius: f32) -> [f32; 3] {
    let spread = (2.0 * (1.0 - angular_radius.cos())).max(1.0e-6);
    light.map(|c| c / spread)
}

/// What of the night look a look-dev shot may turn (#490): the game draws the default.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NightLook {
    /// The night limit: the camera never opens past this EV100.
    pub limit_ev100: f32,
    /// How violet the night's sky, far haze and water mirror are: 0 is neutral.
    pub violet: f32,
    /// How silver-blue and muted dim things are: 0 is the light's own colour, 1 grey-blue.
    pub mute: f32,
    /// What the night sky's glow ([`SKY_GLOW`]) is multiplied by.
    pub glow: f32,
    /// How far moonlit land is tinted: 0 as with no Moon but for [`MOONLIT_MUTE`], 1 as the game
    /// draws it.
    pub moon_tint: f32,
}

impl Default for NightLook {
    fn default() -> Self {
        Self {
            limit_ev100: crate::camera_exposure::NIGHT_LIMIT_EV100,
            violet: 1.0,
            mute: 0.65,
            glow: 1.0,
            moon_tint: 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_moon_mutes_the_night_more_and_a_new_one_not_at_all() {
        let mute = NightLook::default().mute;
        assert_eq!(moonlit_mute(mute, 0.0).to_bits(), mute.to_bits());
        let half = moonlit_mute(mute, 0.5);
        let full = moonlit_mute(mute, 1.0);
        assert!(half > mute && full > half && full <= 1.0, "{half} {full}");
        // A look with no mute stays neutral.
        assert_eq!(moonlit_mute(0.0, 1.0), 0.0);
    }

    #[test]
    fn the_night_grade_is_nothing_by_day_and_full_in_the_dark() {
        for elevation in [0.0, 6.0, 30.0, 60.0, 90.0] {
            assert_eq!(grade_weight(elevation), 0.0, "{elevation}");
        }
        assert_eq!(grade_weight(DUSK_DEGREES[0]), 1.0);
        assert_eq!(grade_weight(-90.0), 1.0);
        let evening = grade_weight(-4.0);
        assert!(evening > 0.0 && evening < 1.0, "{evening}");
    }

    #[test]
    fn the_evening_goes_evenly_from_day_to_night_and_the_grade_comes_behind_it() {
        assert_eq!(dusk(0.0), 0.0);
        assert_eq!(dusk(30.0), 0.0);
        assert_eq!(dusk(-18.0), 1.0);
        assert_eq!(dusk(-90.0), 1.0);
        let mut before = 0.0;
        for k in 1..=6 {
            let elevation = -3.0 * k as f32;
            let here = dusk(elevation);
            assert!((here - before - 1.0 / 6.0).abs() < 1e-6, "{elevation}");
            assert!(grade_weight(elevation) <= here, "{elevation}");
            before = here;
        }
    }

    #[test]
    fn the_twilight_ends_at_night_and_leaves_day_and_dusk_alone() {
        let [gone, full] = TWILIGHT_FADE_DEGREES;
        for elevation in [full, 0.0, 30.0, 90.0] {
            assert_eq!(twilight(elevation, 1.0), 1.0, "{elevation}");
        }
        let night = (-TWILIGHT_FADE_STOPS).exp2();
        assert_eq!(twilight(gone, 1.0), night);
        assert_eq!(twilight(-90.0, 1.0), night);
        let mut before = 1.0;
        for k in 1..=24 {
            let here = twilight(full - 0.5 * k as f32, 1.0);
            assert!(here < before, "{k}: {here} {before}");
            before = here;
        }
        // From the top of the air the Planet's limb is lit as ever.
        assert_eq!(twilight(-90.0, 0.0), 1.0);
    }

    #[test]
    fn the_disc_gives_back_the_moons_light() {
        // The irradiance of a disc of radiance L over its solid angle, divided by π, is the light.
        let radiance = disc_radiance(MOON_LIGHT, MOON_ANGULAR_RADIUS)[0];
        let solid_angle = std::f32::consts::TAU * (1.0 - MOON_ANGULAR_RADIUS.cos());
        let light = radiance * solid_angle / std::f32::consts::PI;
        assert!((light / MOON_LIGHT[0] - 1.0).abs() < 1e-3, "{light}");
        assert_eq!(disc_radiance([0.0; 3], MOON_ANGULAR_RADIUS), [0.0; 3]);
    }

    #[test]
    fn the_nights_light_is_not_tinted() {
        for colour in [MOON_LIGHT, SKY_GLOW.horizon, SKY_GLOW.zenith] {
            assert!(
                colour[0] == colour[1] && colour[1] == colour[2],
                "{colour:?}"
            );
        }
    }
}
