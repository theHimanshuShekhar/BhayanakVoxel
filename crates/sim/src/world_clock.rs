//! The world clock (#203): the time of day of the Planet, as a plain value.
//!
//! The clock is five numbers and nothing else, so that it can be copied into a message as it is:
//! in M1 the client holds it, and in M2 the server does and sends it (a client then only reads it,
//! and shows the time the server says). Nothing here knows the sun: the sky's model
//! (`render::daylight`) turns a time of day into where the sun and the moon are and how bright the
//! night is.
//!
//! **A day is a fraction.** [`WorldClock::time_of_day`] is in `[0, 1)`: 0 is midnight, 0.25 sunrise,
//! 0.5 noon, 0.75 sunset (the sky's model keeps to that). The day's length in seconds sets how fast
//! the fraction runs, so changing the length never moves the sun.
//!
//! **The day count is a whole number** (#339, #320): [`WorldClock::day`] counts the days since the
//! spring equinox, and the time of day is the fraction of the current one, so that the date never
//! rests on one float's precision. [`WorldClock::date`] is the day's place in the Year of
//! [`YEAR_DAYS`] days, counted from the spring equinox (spring is days 0 to 3, summer 4 to 7,
//! autumn 8 to 11, winter 12 to 15, the two hemispheres opposite), and wraps. A new Planet starts at
//! day [`NEW_PLANET_DAY`], late spring. Running past the end of a day moves the day on by one;
//! setting the time of day keeps the day; changing the day's length keeps both.
//!
//! **Setting is not running.** [`WorldClock::advance`] moves the time by the seconds that passed
//! and does nothing while the clock is paused. [`WorldClock::set_time_of_day`] puts the time
//! anywhere and counts the set in [`WorldClock::epoch`]: a reader that sees the epoch change knows
//! that the sun was *put* somewhere, not that it moved (the renderer's light caches forget at
//! once for the one and follow the other, `render::daylight::Daylight`). A step of `advance` is
//! never counted, however big: the reader tells a big one by how far the sun went.

/// The day's length in seconds when nothing says otherwise: half an hour (#138).
pub const DEFAULT_DAY_LENGTH_SECONDS: f64 = 1800.0;

/// Days in a Year of the World clock (#320): four Seasons of [`DAYS_PER_SEASON`], 8 real hours at the
/// default day length.
pub const YEAR_DAYS: u32 = 16;

/// Days in one Season of the Year.
pub const DAYS_PER_SEASON: u32 = 4;

/// The day a new Planet's clock starts at (#329): day 3 after the spring equinox, late spring. It is
/// also the date that look-dev and the goldens pin.
pub const NEW_PLANET_DAY: u64 = 3;

/// The time of day of the Planet, the day it is, its pace, whether it is stopped, and how many
/// times it has been set. A plain value: `Copy`, comparable, with no reference to the machine's
/// time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldClock {
    /// Whole days since the spring equinox, and `time_of_day` the fraction of this one.
    day: u64,
    time_of_day: f64,
    day_length_seconds: f64,
    paused: bool,
    epoch: u32,
}

impl WorldClock {
    /// A running clock of a new Planet, on day [`NEW_PLANET_DAY`], at `time_of_day` (wrapped into
    /// `[0, 1)`), with a day of `day_length_seconds` (at least a millisecond: a length that is not
    /// is the default).
    pub fn new(time_of_day: f64, day_length_seconds: f64) -> Self {
        Self {
            day: NEW_PLANET_DAY,
            time_of_day: wrap(time_of_day),
            day_length_seconds: valid_length(day_length_seconds),
            paused: false,
            epoch: 0,
        }
    }

    /// The same clock, stopped.
    pub fn paused(mut self) -> Self {
        self.paused = true;
        self
    }

    /// The same clock on `day` (whole days since the spring equinox).
    pub fn on_day(mut self, day: u64) -> Self {
        self.day = day;
        self
    }

    /// Whole days since the spring equinox: the day count, with the time of day its fraction.
    pub fn day(&self) -> u64 {
        self.day
    }

    /// The day's place in the Year, `0..`[`YEAR_DAYS`], counted from the spring equinox.
    pub fn date(&self) -> u32 {
        (self.day % u64::from(YEAR_DAYS)) as u32
    }

    /// The Seasons the Year has gone through: 0 spring to 3 winter (the Seasons of the northern
    /// hemisphere; the southern one's are the opposite).
    pub fn season(&self) -> u32 {
        self.date() / DAYS_PER_SEASON
    }

    /// The fraction of the day that has gone, in `[0, 1)`.
    pub fn time_of_day(&self) -> f64 {
        self.time_of_day
    }

    pub fn day_length_seconds(&self) -> f64 {
        self.day_length_seconds
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// How many times the time has been set. It wraps and nothing else moves it.
    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    /// How much of the day passes in a second of a running clock.
    pub fn rate_per_second(&self) -> f64 {
        1.0 / self.day_length_seconds
    }

    /// Moves the time on by `seconds` (a negative or not-finite span is none), wrapping at the end
    /// of the day. Does nothing while the clock is paused.
    pub fn advance(&mut self, seconds: f64) {
        if self.paused || !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        let total = self.time_of_day + seconds / self.day_length_seconds;
        let whole = total.floor();
        // Each day gone is a day on; the fraction left is the time of the day it is now.
        self.day = self.day.saturating_add(whole as u64);
        self.time_of_day = wrap(total - whole);
    }

    /// Puts the time at `time_of_day` (wrapped into `[0, 1)`; not-finite is midnight) and counts the
    /// set. The day stays as it is, whatever the time is set to. A paused clock stays paused.
    pub fn set_time_of_day(&mut self, time_of_day: f64) {
        self.time_of_day = wrap(time_of_day);
        self.epoch = self.epoch.wrapping_add(1);
    }

    /// Puts the clock on `day` (whole days since the spring equinox), keeping the time of day, and
    /// counts the set.
    pub fn set_day(&mut self, day: u64) {
        self.day = day;
        self.epoch = self.epoch.wrapping_add(1);
    }

    /// Puts the clock on `date` (wrapped into the Year) of the Year it is in, keeping the time of
    /// day, and counts the set. The debug panel's and look-dev's jump of the date.
    pub fn set_date(&mut self, date: u32) {
        let year = u64::from(YEAR_DAYS);
        self.set_day(self.day / year * year + u64::from(date % YEAR_DAYS));
    }

    /// Stops the clock, or runs it again from where it is.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Sets the day's length in seconds. The time stays where it is, so the sun does not move; only
    /// how fast it goes changes. A length that is not at least a millisecond is the default.
    pub fn set_day_length_seconds(&mut self, seconds: f64) {
        self.day_length_seconds = valid_length(seconds);
    }

    /// The clock's absolute time in seconds (#62): `(day + time_of_day) * day_length_seconds`.
    /// It is what a Save stores, so that opening a Save later reads the same time and the clock
    /// does not run while nobody plays.
    pub fn absolute_seconds(&self) -> f64 {
        (self.day as f64 + self.time_of_day) * self.day_length_seconds
    }

    /// The running clock at absolute `seconds`, with a day of `day_length_seconds`: the inverse
    /// of [`WorldClock::absolute_seconds`]. A day length that cannot be a day is the default; a
    /// negative or non-finite `seconds` is day 0, midnight.
    pub fn from_absolute_seconds(seconds: f64, day_length_seconds: f64) -> Self {
        let day_length = valid_length(day_length_seconds);
        if !seconds.is_finite() || seconds <= 0.0 {
            return Self {
                day: 0,
                time_of_day: 0.0,
                day_length_seconds: day_length,
                paused: false,
                epoch: 0,
            };
        }
        let total = seconds / day_length;
        let day = total.floor();
        let day = if day >= u64::MAX as f64 {
            u64::MAX
        } else {
            day as u64
        };
        Self {
            day,
            time_of_day: wrap(total - day as f64),
            day_length_seconds: day_length,
            paused: false,
            epoch: 0,
        }
    }
}

impl Default for WorldClock {
    /// A running clock at noon with the default day.
    fn default() -> Self {
        Self::new(0.5, DEFAULT_DAY_LENGTH_SECONDS)
    }
}

/// `time` wrapped into `[0, 1)`; not-finite is 0.
fn wrap(time: f64) -> f64 {
    if !time.is_finite() {
        return 0.0;
    }
    let wrapped = time.rem_euclid(1.0);
    // `rem_euclid` of a tiny negative number rounds to exactly 1.0.
    if wrapped >= 1.0 { 0.0 } else { wrapped }
}

fn valid_length(seconds: f64) -> f64 {
    if seconds.is_finite() && seconds >= 0.001 {
        seconds
    } else {
        DEFAULT_DAY_LENGTH_SECONDS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_a_running_noon_of_half_an_hour_on_a_new_planets_day() {
        let clock = WorldClock::default();
        assert_eq!(clock.time_of_day(), 0.5);
        assert_eq!((clock.day(), clock.date()), (3, 3));
        assert_eq!(clock.day_length_seconds(), 1800.0);
        assert!(!clock.is_paused());
        assert_eq!(clock.epoch(), 0);
    }

    #[test]
    fn a_running_clock_goes_a_day_in_a_day_length() {
        let mut clock = WorldClock::new(0.0, 600.0);
        clock.advance(150.0);
        assert!((clock.time_of_day() - 0.25).abs() < 1e-12);
        clock.advance(450.0);
        // A whole day later it is where it started, wrapped.
        assert!(clock.time_of_day().abs() < 1e-12, "{}", clock.time_of_day());
    }

    #[test]
    fn the_day_wraps_and_stays_in_zero_to_one() {
        let mut clock = WorldClock::new(0.9, 100.0);
        clock.advance(25.0);
        assert!((clock.time_of_day() - 0.15).abs() < 1e-12);
        // Many days in one step land on the same fraction.
        clock.advance(100.0 * 7.0);
        assert!((clock.time_of_day() - 0.15).abs() < 1e-9);
        for t in [1.0, 2.5, -0.25, -3.0, 1e-300, -1e-20] {
            let c = WorldClock::new(t, 100.0);
            assert!((0.0..1.0).contains(&c.time_of_day()), "{t}");
        }
        assert!((WorldClock::new(-0.25, 100.0).time_of_day() - 0.75).abs() < 1e-12);
    }

    #[test]
    fn a_paused_clock_does_not_advance_and_a_resumed_one_goes_on_from_where_it_was() {
        let mut clock = WorldClock::new(0.3, 60.0).paused();
        clock.advance(30.0);
        assert_eq!(clock.time_of_day(), 0.3);
        clock.set_paused(false);
        clock.advance(6.0);
        assert!((clock.time_of_day() - 0.4).abs() < 1e-12);
    }

    #[test]
    fn setting_puts_the_time_where_it_is_told_counts_the_set_and_keeps_the_pause() {
        let mut clock = WorldClock::new(0.1, 60.0).paused();
        clock.set_time_of_day(0.72);
        assert_eq!(clock.time_of_day(), 0.72);
        assert_eq!(clock.epoch(), 1);
        assert!(clock.is_paused());
        clock.set_time_of_day(1.25);
        assert_eq!(clock.time_of_day(), 0.25);
        assert_eq!(clock.epoch(), 2);
        // The same time set again is still a set: the reader decides what a set of it is.
        clock.set_time_of_day(0.25);
        assert_eq!(clock.epoch(), 3);
    }

    #[test]
    fn running_does_not_count_as_setting() {
        let mut clock = WorldClock::new(0.0, 10.0);
        for _ in 0..1000 {
            clock.advance(0.5);
        }
        assert_eq!(clock.epoch(), 0);
    }

    #[test]
    fn the_day_length_changes_the_pace_and_not_the_time() {
        let mut clock = WorldClock::new(0.4, 1800.0);
        clock.set_day_length_seconds(60.0);
        assert_eq!(clock.time_of_day(), 0.4);
        assert_eq!(clock.epoch(), 0);
        assert!((clock.rate_per_second() - 1.0 / 60.0).abs() < 1e-15);
        clock.advance(30.0);
        assert!((clock.time_of_day() - 0.9).abs() < 1e-12);
    }

    #[test]
    fn a_length_that_cannot_be_a_day_is_the_default() {
        for bad in [0.0, -5.0, f64::NAN, f64::INFINITY, 1e-9] {
            assert_eq!(
                WorldClock::new(0.0, bad).day_length_seconds(),
                DEFAULT_DAY_LENGTH_SECONDS,
                "{bad}"
            );
        }
    }

    #[test]
    fn a_span_that_is_negative_or_not_a_number_moves_nothing() {
        let mut clock = WorldClock::new(0.3, 60.0);
        for seconds in [-10.0, f64::NAN, f64::INFINITY, 0.0] {
            clock.advance(seconds);
            assert_eq!(clock.time_of_day(), 0.3, "{seconds}");
        }
        clock.set_time_of_day(f64::NAN);
        assert_eq!(clock.time_of_day(), 0.0);
    }

    #[test]
    fn absolute_seconds_round_trip_the_clock() {
        for (day, time, length) in [(3u64, 0.25, 1800.0), (17, 0.999, 60.0), (0, 0.0, 3600.0)] {
            let mut clock = WorldClock::new(time, length).on_day(day);
            let seconds = clock.absolute_seconds();
            let back = WorldClock::from_absolute_seconds(seconds, length);
            assert_eq!(back.day(), clock.day());
            assert!((back.time_of_day() - clock.time_of_day()).abs() < 1e-12);
            assert_eq!(back.day_length_seconds(), clock.day_length_seconds());
            clock.advance(10.0);
            let moved = WorldClock::from_absolute_seconds(clock.absolute_seconds(), length);
            assert!((moved.time_of_day() - clock.time_of_day()).abs() < 1e-12);
        }
    }

    #[test]
    fn a_copy_is_the_same_clock() {
        // What a message carries: the whole state is in the value.
        let mut a = WorldClock::new(0.6, 300.0);
        a.set_time_of_day(0.61);
        let mut b = a;
        a.advance(1.0);
        b.advance(1.0);
        assert_eq!(a, b);
    }

    #[test]
    fn a_new_planet_starts_on_day_three_after_the_spring_equinox() {
        assert_eq!(NEW_PLANET_DAY, 3);
        for clock in [WorldClock::new(0.2, 60.0), WorldClock::default()] {
            assert_eq!(clock.date(), 3);
            // Day 3 is the last day of spring (spring is days 0 to 3).
            assert_eq!(clock.season(), 0);
        }
    }

    #[test]
    fn running_past_the_end_of_a_day_is_a_day_on() {
        let mut clock = WorldClock::new(0.9, 100.0);
        clock.advance(25.0);
        assert_eq!(clock.day(), 4);
        assert!((clock.time_of_day() - 0.15).abs() < 1e-12);
        // Many days in one step.
        clock.advance(100.0 * 7.0);
        assert_eq!(clock.day(), 11);
        assert!((clock.time_of_day() - 0.15).abs() < 1e-9);
        // A step that does not reach midnight is not a day.
        clock.advance(10.0);
        assert_eq!(clock.day(), 11);
    }

    #[test]
    fn the_date_wraps_at_sixteen_and_the_seasons_are_four_days_each() {
        let mut clock = WorldClock::new(0.5, 10.0).on_day(14);
        assert_eq!((clock.date(), clock.season()), (14, 3));
        clock.advance(10.0);
        assert_eq!((clock.date(), clock.season()), (15, 3));
        clock.advance(10.0);
        // The Year turns over: day 16 is date 0 of the next one.
        assert_eq!((clock.day(), clock.date(), clock.season()), (16, 0, 0));
        for (day, season) in [
            (3, 0),
            (4, 1),
            (7, 1),
            (8, 2),
            (11, 2),
            (12, 3),
            (15, 3),
            (19, 0),
        ] {
            assert_eq!(WorldClock::default().on_day(day).season(), season, "{day}");
        }
    }

    #[test]
    fn setting_the_time_keeps_the_day_and_a_day_set_keeps_the_time() {
        let mut clock = WorldClock::new(0.3, 60.0).on_day(9);
        clock.set_time_of_day(0.8);
        clock.set_time_of_day(1.6);
        clock.set_time_of_day(-0.25);
        assert_eq!(clock.day(), 9);
        assert!((clock.time_of_day() - 0.75).abs() < 1e-12);
        clock.set_day(21);
        assert_eq!((clock.day(), clock.date()), (21, 5));
        assert!((clock.time_of_day() - 0.75).abs() < 1e-12);
        assert_eq!(clock.epoch(), 4);
    }

    #[test]
    fn setting_the_date_jumps_within_the_year_and_keeps_the_year() {
        let mut clock = WorldClock::new(0.4, 60.0).on_day(35);
        assert_eq!(clock.date(), 3);
        clock.set_date(12);
        assert_eq!(clock.day(), 44);
        assert_eq!(clock.date(), 12);
        clock.set_date(16 + 2);
        assert_eq!(clock.date(), 2);
        assert_eq!(clock.epoch(), 2);
        assert_eq!(clock.time_of_day(), 0.4);
    }

    #[test]
    fn the_day_length_changes_the_pace_and_neither_the_day_nor_the_time() {
        let mut clock = WorldClock::new(0.4, 1800.0).on_day(6);
        clock.set_day_length_seconds(30.0);
        assert_eq!((clock.day(), clock.time_of_day()), (6, 0.4));
        // The 12 seconds that were most of a day of 30 are most of one still.
        clock.advance(24.0);
        assert_eq!(clock.day(), 7);
        assert!((clock.time_of_day() - 0.2).abs() < 1e-12);
    }

    #[test]
    fn the_day_count_is_kept_whole_over_a_long_run() {
        // Ten years of 16 days in steps that a float holds exactly (a day of 16 s, steps of a
        // quarter second: 1/64 of a day): the count is exact, and the fraction is not carried into
        // the count as a rounding error.
        let mut clock = WorldClock::new(0.0, 16.0).on_day(0);
        for _ in 0..(10 * 16 * 64) {
            clock.advance(0.25);
        }
        assert_eq!((clock.day(), clock.time_of_day()), (160, 0.0));
        assert_eq!(clock.date(), 0);
    }
}
