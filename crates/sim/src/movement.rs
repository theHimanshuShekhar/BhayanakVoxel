//! The tunable numbers of character movement, read from `movement.toml` (decision in #16).
//!
//! The file is in metres and seconds, as a designer thinks of them. [`Movement`] holds the same
//! numbers in Voxels, which the controller works in; converting is a multiplication by [`VOXELS_PER_METRE`], so
//! it is exact in the sense that matters: the client and the server get the same bits from the
//! same file.

use std::error::Error;
use std::fmt;
use std::sync::OnceLock;

use brick_store::VOXELS_PER_METRE;
use serde::Deserialize;

/// The data file the game ships with, compiled in so that every binary has it.
const BUILT_IN: &str = include_str!("../movement.toml");

/// The file as written, in metres and seconds.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovementConfig {
    /// m/s², towards the Planet's centre.
    pub gravity: f64,
    pub walk_speed: f64,
    pub run_speed: f64,
    pub crouch_speed: f64,
    /// How high a jump goes, in m.
    pub jump_height: f64,
    /// Highest step walked up without jumping, in m.
    pub step_height: f64,
    /// Capsule height standing, in m.
    pub height: f64,
    /// Capsule height crouching, in m.
    pub crouch_height: f64,
    /// Capsule radius, in m.
    pub radius: f64,
    pub eye_height: f64,
    pub crouch_eye_height: f64,
    /// m/s² towards the wanted horizontal velocity while in the air.
    pub air_acceleration: f64,
    /// Fastest fall, in m/s.
    pub terminal_speed: f64,
    /// How high above the feet water must reach for the character to swim, in m.
    pub swim_depth: f64,
    pub swim_speed: f64,
    /// m/s² towards the wanted velocity while swimming.
    pub swim_acceleration: f64,
    /// m/s² that slows a character who is in the water faster than it swims (one that fell in).
    pub swim_drag: f64,
    pub climb_speed: f64,
    /// Degrees from the Planet's radial up above which a surface is climbed, not walked.
    pub climb_angle: f64,
    /// Seconds that a full stamina bar lasts while climbing.
    pub stamina_seconds: f64,
    /// Seconds that an empty stamina bar takes to fill on the ground.
    pub stamina_regen_seconds: f64,
    /// Stamina needed to start clinging to a surface (0 to 1).
    pub climb_start_stamina: f64,
    pub fly_speed: f64,
    /// Flying speed with the run key held.
    pub fly_boost_speed: f64,
    /// m/s² towards the wanted velocity while flying.
    pub fly_acceleration: f64,
}

/// Why a data file could not be loaded.
#[derive(Debug)]
pub enum ConfigError {
    /// Not valid TOML, or a number is missing, unknown or of the wrong type.
    Malformed(toml::de::Error),
    /// A number is outside what it can be.
    OutOfRange {
        property: &'static str,
        allowed: &'static str,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(e) => write!(f, "malformed movement config: {e}"),
            Self::OutOfRange { property, allowed } => {
                write!(f, "movement config: {property} must be {allowed}")
            }
        }
    }
}

impl Error for ConfigError {}

impl MovementConfig {
    /// Reads a data file. Every number must be there and in range.
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(text).map_err(ConfigError::Malformed)?;
        config.check()?;
        Ok(config)
    }

    /// The config the game ships with.
    ///
    /// # Panics
    ///
    /// If `movement.toml` is invalid, which a test rules out.
    pub fn built_in() -> Self {
        static CONFIG: OnceLock<MovementConfig> = OnceLock::new();
        *CONFIG.get_or_init(|| Self::parse(BUILT_IN).expect("movement.toml is valid"))
    }

    fn check(&self) -> Result<(), ConfigError> {
        let positive = |v: f64| v.is_finite() && v > 0.0;
        let checks = [
            (positive(self.gravity), "gravity", "above 0"),
            (positive(self.walk_speed), "walk_speed", "above 0"),
            (positive(self.run_speed), "run_speed", "above 0"),
            (positive(self.crouch_speed), "crouch_speed", "above 0"),
            (positive(self.jump_height), "jump_height", "above 0"),
            (positive(self.step_height), "step_height", "above 0"),
            (positive(self.radius), "radius", "above 0"),
            (
                positive(self.crouch_height) && self.crouch_height >= 2.0 * self.radius,
                "crouch_height",
                "at least the capsule's diameter",
            ),
            (
                positive(self.height) && self.height >= self.crouch_height,
                "height",
                "at least crouch_height",
            ),
            (
                positive(self.eye_height) && self.eye_height <= self.height,
                "eye_height",
                "above 0 and within height",
            ),
            (
                positive(self.crouch_eye_height) && self.crouch_eye_height <= self.crouch_height,
                "crouch_eye_height",
                "above 0 and within crouch_height",
            ),
            (
                positive(self.air_acceleration),
                "air_acceleration",
                "above 0",
            ),
            (positive(self.terminal_speed), "terminal_speed", "above 0"),
            (
                positive(self.swim_depth) && (0.5..=self.height).contains(&self.swim_depth),
                "swim_depth",
                "from 0.5 to height",
            ),
            (positive(self.swim_speed), "swim_speed", "above 0"),
            (
                positive(self.swim_acceleration),
                "swim_acceleration",
                "above 0",
            ),
            (
                positive(self.swim_drag) && self.swim_drag >= self.swim_acceleration,
                "swim_drag",
                "at least swim_acceleration",
            ),
            (positive(self.climb_speed), "climb_speed", "above 0"),
            (
                positive(self.climb_angle) && self.climb_angle < 90.0,
                "climb_angle",
                "above 0 and below 90",
            ),
            (positive(self.stamina_seconds), "stamina_seconds", "above 0"),
            (
                positive(self.stamina_regen_seconds),
                "stamina_regen_seconds",
                "above 0",
            ),
            (
                self.climb_start_stamina.is_finite()
                    && (0.0..=1.0).contains(&self.climb_start_stamina),
                "climb_start_stamina",
                "from 0 to 1",
            ),
            (positive(self.fly_speed), "fly_speed", "above 0"),
            (
                positive(self.fly_boost_speed) && self.fly_boost_speed >= self.fly_speed,
                "fly_boost_speed",
                "at least fly_speed",
            ),
            (
                positive(self.fly_acceleration),
                "fly_acceleration",
                "above 0",
            ),
        ];
        match checks.into_iter().find(|(ok, ..)| !ok) {
            Some((_, property, allowed)) => Err(ConfigError::OutOfRange { property, allowed }),
            None => Ok(()),
        }
    }
}

/// The movement numbers in Voxels and seconds, with what follows from them worked out. Only
/// `+ - * /` and `sqrt` are used to make it, so every machine gets the same bits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Movement {
    /// Voxels/s².
    pub gravity: f64,
    pub walk_speed: f64,
    pub run_speed: f64,
    pub crouch_speed: f64,
    /// Upward speed at take-off for the wanted height: `sqrt(2 g h)`.
    pub jump_speed: f64,
    pub step_height: f64,
    pub height: f64,
    pub crouch_height: f64,
    pub radius: f64,
    pub eye_height: f64,
    pub crouch_eye_height: f64,
    pub air_acceleration: f64,
    pub terminal_speed: f64,
    /// Voxels above the feet that water must reach for the character to swim.
    pub swim_depth: f64,
    pub swim_speed: f64,
    pub swim_acceleration: f64,
    pub swim_drag: f64,
    pub climb_speed: f64,
    /// The cosine of the climb angle: a surface whose unit normal has less than this along the
    /// radial up is steeper than the angle. Worked out without a trigonometric function (see
    /// [`cos_degrees`]), so that every machine gets the same bits.
    pub climb_cos: f64,
    /// The cosine of the angle (three quarters of the climb angle) that a surface has to be
    /// steeper than for a climber to go on clinging to it. It does not decide where clinging
    /// starts, which is the slope rule's `climb_cos`: it is under it by a margin because the fit
    /// of a slope's angle from Voxels is good to a few degrees, so that a climber does not let go
    /// and grab again where the wall is a little less steep.
    pub climb_hold_cos: f64,
    /// Stamina (of 1) drained per second of climbing.
    pub stamina_drain: f64,
    /// Stamina gained per second on the ground.
    pub stamina_regen: f64,
    pub climb_start_stamina: f64,
    pub fly_speed: f64,
    pub fly_boost_speed: f64,
    pub fly_acceleration: f64,
}

/// The cosine of an angle in degrees, from its Taylor series with a fixed number of terms: only
/// `+ - * /`, which IEEE-754 pins to one result, where `f64::cos` is left to the platform. For
/// the angles of a slope (0 to 90) it is within 1e-15 of the true value.
fn cos_degrees(degrees: f64) -> f64 {
    const PI: f64 = std::f64::consts::PI;
    let x = degrees * PI / 180.0;
    let (mut term, mut sum) = (1.0, 1.0);
    for k in 1..=14 {
        let (a, b) = (f64::from(2 * k - 1), f64::from(2 * k));
        term = -term * x * x / (a * b);
        sum += term;
    }
    sum
}

impl Movement {
    pub fn new(config: &MovementConfig) -> Self {
        let v = |metres: f64| metres * VOXELS_PER_METRE;
        let gravity = v(config.gravity);
        Self {
            gravity,
            walk_speed: v(config.walk_speed),
            run_speed: v(config.run_speed),
            crouch_speed: v(config.crouch_speed),
            jump_speed: (2.0 * gravity * v(config.jump_height)).sqrt(),
            step_height: v(config.step_height),
            height: v(config.height),
            crouch_height: v(config.crouch_height),
            radius: v(config.radius),
            eye_height: v(config.eye_height),
            crouch_eye_height: v(config.crouch_eye_height),
            air_acceleration: v(config.air_acceleration),
            terminal_speed: v(config.terminal_speed),
            swim_depth: v(config.swim_depth),
            swim_speed: v(config.swim_speed),
            swim_acceleration: v(config.swim_acceleration),
            swim_drag: v(config.swim_drag),
            climb_speed: v(config.climb_speed),
            climb_cos: cos_degrees(config.climb_angle),
            climb_hold_cos: cos_degrees(config.climb_angle * 0.75),
            stamina_drain: 1.0 / config.stamina_seconds,
            stamina_regen: 1.0 / config.stamina_regen_seconds,
            climb_start_stamina: config.climb_start_stamina,
            fly_speed: v(config.fly_speed),
            fly_boost_speed: v(config.fly_boost_speed),
            fly_acceleration: v(config.fly_acceleration),
        }
    }
}

impl Default for Movement {
    /// The shipped numbers.
    fn default() -> Self {
        Self::new(&MovementConfig::built_in())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_config_has_the_defaults_of_decision_16() {
        let c = MovementConfig::built_in();
        assert_eq!(
            (c.gravity, c.walk_speed, c.run_speed, c.crouch_speed),
            (9.8, 4.5, 7.0, 2.0)
        );
        assert_eq!((c.jump_height, c.step_height), (1.2, 0.5));
        assert_eq!((c.height, c.radius), (1.8, 0.3));
    }

    #[test]
    fn movement_is_the_config_in_voxels() {
        let m = Movement::default();
        let v = |metres: f64| metres * VOXELS_PER_METRE;
        assert_eq!(
            (m.walk_speed, m.run_speed, m.crouch_speed),
            (v(4.5), v(7.0), v(2.0))
        );
        assert_eq!(
            (m.step_height, m.height, m.radius),
            (v(0.5), v(1.8), v(0.3))
        );
        // Leaves the ground at the speed that takes it 1.2 m up against 9.8 m/s^2.
        let wanted = (2.0 * 9.8 * 1.2f64).sqrt() * VOXELS_PER_METRE;
        assert!((m.jump_speed - wanted).abs() < 0.01, "{}", m.jump_speed);
    }

    fn with(line: &str) -> String {
        format!("{BUILT_IN}\n{line}\n")
    }

    #[test]
    fn a_duplicate_unknown_or_missing_number_is_rejected() {
        assert!(matches!(
            MovementConfig::parse(&with("walk_speed = 1.0")),
            Err(ConfigError::Malformed(_))
        ));
        assert!(matches!(
            MovementConfig::parse(&with("flying_speed = 1.0")),
            Err(ConfigError::Malformed(_))
        ));
        assert!(matches!(
            MovementConfig::parse("gravity = 9.8"),
            Err(ConfigError::Malformed(_))
        ));
    }

    #[test]
    fn numbers_out_of_range_are_named() {
        for (from, to, property) in [
            ("gravity = 9.8", "gravity = 0.0", "gravity"),
            ("walk_speed = 4.5", "walk_speed = -1.0", "walk_speed"),
            (
                "crouch_height = 1.2",
                "crouch_height = 0.5",
                "crouch_height",
            ),
            ("height = 1.8", "height = 1.0", "height"),
            ("eye_height = 1.6", "eye_height = 2.0", "eye_height"),
            (
                "terminal_speed = 50.0",
                "terminal_speed = nan",
                "terminal_speed",
            ),
            ("swim_depth = 1.4", "swim_depth = 2.5", "swim_depth"),
            ("swim_depth = 1.4", "swim_depth = 0.2", "swim_depth"),
            ("swim_speed = 3.0", "swim_speed = 0.0", "swim_speed"),
            (
                "swim_acceleration = 15.0",
                "swim_acceleration = 0.0",
                "swim_acceleration",
            ),
            ("swim_drag = 120.0", "swim_drag = 0.0", "swim_drag"),
            ("swim_drag = 120.0", "swim_drag = 10.0", "swim_drag"),
            (
                "fly_acceleration = 40.0",
                "fly_acceleration = -1.0",
                "fly_acceleration",
            ),
            ("climb_angle = 60.0", "climb_angle = 90.0", "climb_angle"),
            ("climb_angle = 60.0", "climb_angle = 0.0", "climb_angle"),
            (
                "stamina_seconds = 20.0",
                "stamina_seconds = 0.0",
                "stamina_seconds",
            ),
            (
                "climb_start_stamina = 0.1",
                "climb_start_stamina = 1.5",
                "climb_start_stamina",
            ),
            (
                "fly_boost_speed = 50.0",
                "fly_boost_speed = 5.0",
                "fly_boost_speed",
            ),
        ] {
            let text = BUILT_IN.replace(from, to);
            assert_ne!(text, BUILT_IN, "{from}");
            match MovementConfig::parse(&text) {
                Err(ConfigError::OutOfRange { property: p, .. }) => assert_eq!(p, property),
                other => panic!("{property}: {other:?}"),
            }
        }
    }

    #[test]
    fn swimming_climbing_and_flying_are_the_numbers_of_decision_57() {
        let m = Movement::default();
        let v = |metres: f64| metres * VOXELS_PER_METRE;
        assert_eq!(
            (m.swim_speed, m.climb_speed, m.fly_speed, m.fly_boost_speed),
            (v(3.0), v(1.5), v(10.0), v(50.0))
        );
        // 20 s of climbing empties the bar, and 5 s on the ground fills it.
        assert_eq!((m.stamina_drain, m.stamina_regen), (0.05, 0.2));
        // Slopes steeper than 60 degrees are climbed.
        assert!((m.climb_cos - 0.5).abs() < 1e-14, "{}", m.climb_cos);
    }

    #[test]
    fn the_cosine_of_an_angle_is_found_without_the_platforms_cosine() {
        // The standard angles, and the ends of the range of a slope's.
        for (degrees, cosine) in [
            (0.0, 1.0),
            (30.0, 3f64.sqrt() / 2.0),
            (45.0, 0.5f64.sqrt()),
            (60.0, 0.5),
            (90.0, 0.0),
        ] {
            assert!(
                (cos_degrees(degrees) - cosine).abs() < 1e-14,
                "{degrees}: {}",
                cos_degrees(degrees)
            );
        }
    }
}
