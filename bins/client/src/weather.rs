//! The Weather the window draws clouds of, until the seeded Weather of slice 3a (`docs/clouds.md`)
//! comes in: a Weather override that the debug keys steer (#335). A regime, a cover, a wind and the
//! Weather's time, which runs with the frame (the clouds drift) unless it is paused and which the
//! keys scrub, and a switch to the clear sky.
//!
//! The keys are actions of the binding layer (`bindings.rs`); this holds what they change and
//! gives the renderer the [`Weather`] it draws. The seeded Weather will replace [`Controls::weather`]'s
//! default and leave the keys as the override's.

use render::{Regime, Weather, WeatherOverride};

/// Seconds one press of the scrub keys moves the Weather's time by.
pub const TIME_STEP_S: f64 = 60.0;
/// How much one press of the cover keys changes the cover by.
pub const COVER_STEP: f32 = 0.1;

/// The winds the cycle key steps through, in metres a second in the Planet's frame: none, the light
/// breeze, a gale, and the breeze the other way.
pub const WINDS: [[f32; 3]; 4] = [
    [0.0, 0.0, 0.0],
    WeatherOverride::BREEZE,
    [25.0, 0.0, 12.0],
    [-7.0, 0.0, -3.5],
];

/// What the debug keys have set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Controls {
    /// The clear-sky switch: no clouds, no pass.
    pub clear: bool,
    pub regime: Regime,
    pub cover: f32,
    /// The index into [`WINDS`].
    pub wind: usize,
    /// Seconds, an f64: stepped by a frame's time every frame, an f32 stops at about 73 hours.
    pub time_s: f64,
    pub paused: bool,
}

impl Default for Controls {
    /// A clear sky, so that the game window runs no cloud pass until it has been measured (the
    /// 4090's run of #335) and the look is tuned (slice 1d): `K` turns the clouds on, at a fair sky
    /// of broken cumulus in a breeze, the stand-in for the seeded Weather.
    fn default() -> Self {
        Self {
            clear: true,
            regime: Regime::Cumulus,
            cover: Regime::Cumulus.default_cover(),
            wind: 1,
            time_s: 0.0,
            paused: false,
        }
    }
}

impl Controls {
    /// The Weather to draw.
    pub fn weather(&self) -> Weather {
        if self.clear {
            return Weather::Clear;
        }
        Weather::Override(
            WeatherOverride::new(self.regime)
                .with_cover(self.cover)
                .with_wind(WINDS[self.wind])
                .at_time(self.time_s),
        )
    }

    /// A frame of `dt` seconds: the Weather's time runs, unless it is held.
    pub fn step(&mut self, dt: f64) {
        if !self.paused {
            self.time_s += dt;
        }
    }

    pub fn toggle_clear(&mut self) {
        self.clear = !self.clear;
    }

    /// The next regime, at its own cover.
    pub fn next_regime(&mut self) {
        self.regime = self.regime.next();
        self.cover = self.regime.default_cover();
    }

    /// Changes the cover by `steps` of [`COVER_STEP`], held between 0 and 1.
    pub fn nudge_cover(&mut self, steps: i32) {
        self.cover = (self.cover + steps as f32 * COVER_STEP).clamp(0.0, 1.0);
    }

    pub fn next_wind(&mut self) {
        self.wind = (self.wind + 1) % WINDS.len();
    }

    /// Moves the Weather's time by `steps` of [`TIME_STEP_S`] (negative goes back; never below 0).
    pub fn scrub(&mut self, steps: i32) {
        self.time_s = (self.time_s + f64::from(steps) * TIME_STEP_S).max(0.0);
    }

    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
    }

    /// One line for the log when a key changes something.
    pub fn describe(&self) -> String {
        if self.clear {
            return "weather: clear sky".into();
        }
        format!(
            "weather: {} cover {:.1} wind {:?} m/s time {:.0} s{}",
            self.regime.name(),
            self.cover,
            WINDS[self.wind],
            self.time_s,
            if self.paused { " (held)" } else { "" }
        )
    }
}

/// What the water's debug keys have set (#368): the wind its waves read and its tier. The renderer's
/// own are the Weather's wind (a breeze under a clear sky) and the machine's tier; these override
/// them for a look at the other winds and at the floor's and the ceiling's water on one machine.
/// `BHAYANAK_WATER_TIER` ([`crate::WaterPin`]) is where the tier starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaterControls {
    /// 0: the Weather's wind; `n` above 0: [`WINDS`]`[n - 1]`.
    pub wind: usize,
    pub tier: crate::WaterPin,
}

impl WaterControls {
    /// The controls of a run whose environment pins the tier as `pin`.
    pub fn starting_at(pin: crate::WaterPin) -> Self {
        Self {
            wind: 0,
            // `None` is the Planet's having no reach; the renderer keeps the machine's tier.
            tier: match pin {
                crate::WaterPin::None => crate::WaterPin::Machine,
                other => other,
            },
        }
    }

    pub fn next_wind(&mut self) {
        self.wind = (self.wind + 1) % (WINDS.len() + 1);
    }

    pub fn next_tier(&mut self) {
        self.tier = match self.tier {
            crate::WaterPin::Machine | crate::WaterPin::None => crate::WaterPin::Floor,
            crate::WaterPin::Floor => crate::WaterPin::Ceiling,
            crate::WaterPin::Ceiling => crate::WaterPin::Machine,
        };
    }

    /// The wind to give the renderer: `None` leaves it the Weather's.
    pub fn wind(&self) -> Option<[f32; 3]> {
        self.wind.checked_sub(1).map(|i| WINDS[i])
    }

    /// The tier to pin the renderer to: `None` leaves it the machine's.
    pub fn tier(&self) -> Option<render::WaterTier> {
        self.tier.pinned()
    }

    /// One line for the log when a key changes something.
    pub fn describe(&self) -> String {
        let wind = self
            .wind()
            .map_or("the Weather's".to_string(), |w| format!("{w:?} m/s"));
        format!("water: wind {wind}, tier {:?}", self.tier)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_a_clear_sky_and_the_switch_turns_on_a_fair_sky_of_cumulus() {
        let mut c = Controls::default();
        assert_eq!(
            c.weather(),
            Weather::Clear,
            "no cloud pass until it is measured"
        );
        c.toggle_clear();
        match c.weather() {
            Weather::Override(w) => {
                assert_eq!(w.regime, Regime::Cumulus);
                assert_eq!(w.cover, Regime::Cumulus.default_cover());
                assert_eq!(w.wind, WeatherOverride::BREEZE);
            }
            Weather::Clear => panic!("the default has clouds"),
        }
        c.toggle_clear();
        assert_eq!(c.weather(), Weather::Clear);
        c.toggle_clear();
        assert!(!c.weather().is_clear());
    }

    #[test]
    fn the_time_keeps_a_frames_steps_after_days() {
        // 80 hours in: an f32 would add nothing of a 8 ms frame (its spacing there is 0.03 s).
        let mut c = Controls {
            time_s: 80.0 * 3600.0,
            ..Controls::default()
        };
        let start = c.time_s;
        for _ in 0..1000 {
            c.step(1.0 / 120.0);
        }
        assert!((c.time_s - start - 1000.0 / 120.0).abs() < 1e-6);
    }

    #[test]
    fn the_regime_steps_through_all_four_at_their_own_cover_and_comes_round() {
        let mut c = Controls::default();
        let mut seen = vec![c.regime];
        for _ in 0..3 {
            c.next_regime();
            assert_eq!(c.cover, c.regime.default_cover());
            seen.push(c.regime);
        }
        assert_eq!(seen, Regime::ALL);
        c.next_regime();
        assert_eq!(c.regime, Regime::Cumulus);
    }

    #[test]
    fn the_cover_is_held_between_none_and_all() {
        let mut c = Controls::default();
        c.nudge_cover(100);
        assert_eq!(c.cover, 1.0);
        c.nudge_cover(-100);
        assert_eq!(c.cover, 0.0);
    }

    #[test]
    fn the_time_runs_unless_held_and_the_keys_scrub_it_but_not_below_nothing() {
        let mut c = Controls::default();
        c.step(0.5);
        assert_eq!(c.time_s, 0.5);
        c.toggle_pause();
        c.step(10.0);
        assert_eq!(c.time_s, 0.5, "held");
        c.scrub(2);
        assert_eq!(c.time_s, 0.5 + 2.0 * TIME_STEP_S);
        c.scrub(-1000);
        assert_eq!(c.time_s, 0.0);
    }

    #[test]
    fn the_waters_keys_step_the_wind_and_the_tier_and_come_round() {
        let mut w = WaterControls::starting_at(crate::WaterPin::Machine);
        assert_eq!((w.wind(), w.tier()), (None, None), "the renderer's own");
        let mut winds = vec![];
        for _ in 0..WINDS.len() {
            w.next_wind();
            winds.push(w.wind().unwrap());
        }
        assert_eq!(winds, WINDS);
        w.next_wind();
        assert_eq!(w.wind(), None, "round again");
        w.next_tier();
        assert_eq!(w.tier(), Some(render::WaterTier::FLOOR));
        w.next_tier();
        assert_eq!(w.tier(), Some(render::WaterTier::CEILING));
        w.next_tier();
        assert_eq!(w.tier(), None);
    }

    #[test]
    fn the_environments_pin_is_where_the_waters_tier_starts() {
        use crate::WaterPin;
        let at = |pin| WaterControls::starting_at(pin).tier();
        assert_eq!(at(WaterPin::Floor), Some(render::WaterTier::FLOOR));
        assert_eq!(at(WaterPin::Ceiling), Some(render::WaterTier::CEILING));
        assert_eq!(at(WaterPin::Machine), None);
        assert_eq!(at(WaterPin::None), None);
    }

    #[test]
    fn the_wind_cycles_through_the_presets() {
        let mut c = Controls::default();
        for _ in 0..WINDS.len() {
            c.next_wind();
        }
        assert_eq!(c.wind, 1);
        assert_eq!(WINDS[0], [0.0; 3]);
    }
}
