//! The day (#203): the world clock, the sky it says, and the one rule that keeps a running clock
//! from stopping the Reference view from ever starting.
//!
//! **The clock always runs; the sky that is shown may be held.** `WorldClock` is the sim's, and
//! advances every frame whatever the camera and the mode do (a player standing still does not stop
//! the time of day; in M2 the server runs it). What is *shown* is another matter: a view is Still
//! when the camera, the sun and the window have not changed for 2 frames (ADR 0005), and the
//! Reference view accumulates while it is, which a sun that moves every frame would stop. So the
//! shown sky is **held while the Reference view is accumulating a Still view**: the same gate as
//! the scene's hold ([`loading_paused_for`]: the mode is Reference and the camera, the bias, the
//! Edits and the reference image's size have not changed for [`STILL_FRAMES`] frames; the key is
//! the scene's without the sun). In Primary, and in Reference while the camera moves, the shown
//! sky is the clock's, frame by frame.
//!
//! **The sky is the date's, the camera's place's and the Spawn's** (#339, #329): `DaySky::on` of the
//! clock's time of day and date (counted from the Spawn hemisphere's spring equinox), the latitude of
//! the point under the camera ([`render::daylight::latitude_degrees`]), at every height, and the
//! Planet's [`SkyFit`] to its Spawn. The latitude is part of the camera's own view, so a still camera
//! holds it too.
//!
//! **The water time** (#366, `docs/water.md`) is the clock's, in seconds, `(day + time of day) × the
//! day's length`, and it is held and caught up exactly as the sky is: it is the *shown* clock's, so
//! the Reference view accumulates samples of water at one time while the view is Still, and the water
//! is at the clock's time again, in one step, the frame the view moves. A paused clock holds it by
//! being a function of the clock. It is kept in f64 and the renderer wraps it
//! ([`render::WATER_PERIOD`]).
//!
//! When the view stops being Still the shown sky catches up with the clock in one step. It is a
//! jump of the sun if it is more than [`render::daylight::JUMP_ANGLE`] away (the usual
//! [`Daylight::step`] rule, applied to the sky last shown), a drift if it is less. A clock that is
//! *set* (the overlay's slider, the keys, the bench's flag) is shown at once, held or not, as a
//! jump, and restarts the Reference view as any change of the sun does.

use render::daylight::SkyFit;
use render::{DaySky, Daylight, Drive, Mode};
use sim::WorldClock;

use crate::world::{Stillness, loading_paused_for};

/// The world clock of the client, and what it takes to turn a frame of it into a sky.
///
/// `K` is the key of the *camera's* view: everything that makes a frame's view differ from the last
/// one's except the sun (the camera, the LOD bias, the count of Edits). It is not the renderer's
/// own view, which has the sun in it.
pub struct DayClock<K> {
    clock: WorldClock,
    /// The Planet's sky as fitted to its Spawn.
    fit: SkyFit,
    daylight: Daylight,
    still: Stillness<K>,
    /// The sky last shown, and the epoch of the clock it was shown for.
    shown: Option<(DaySky, u32)>,
    /// The water time shown, in seconds: the clock's at the frame the sky was last stepped, so it
    /// is held while the sky is.
    water: f64,
}

impl<K: PartialEq> DayClock<K> {
    pub fn new(clock: WorldClock, fit: SkyFit) -> Self {
        Self {
            clock,
            fit,
            daylight: Daylight::new(),
            still: Stillness::default(),
            shown: None,
            water: 0.0,
        }
    }

    /// The water time to show, in seconds: the clock's, held while the shown sky is held. Of the
    /// last [`DayClock::frame`].
    pub fn water_time(&self) -> f64 {
        self.water
    }

    pub fn clock(&self) -> &WorldClock {
        &self.clock
    }

    /// Fits the sky to a Spawn (the Planet arrived): what is shown is forgotten, and the next
    /// frame is the new sky as a jump.
    pub fn set_fit(&mut self, fit: SkyFit) {
        self.fit = fit;
        self.shown = None;
        self.daylight = Daylight::new();
    }

    /// The clock, to set, pause or give another length. A set is a jump of the sun; a pause or a
    /// length is not one.
    pub fn clock_mut(&mut self) -> &mut WorldClock {
        &mut self.clock
    }

    /// Takes in a frame of `seconds` drawn in `mode` whose camera's view has the key `key` and is
    /// over the point at `latitude_degrees`: runs the clock, and says what sky to show, and whether it was put there or drifted
    /// ([`Daylight::step`]). The sky is the one last shown while the Reference view is
    /// accumulating a Still view (the rule of this module), unless the clock was set.
    pub fn frame(&mut self, seconds: f64, key: K, mode: Mode, latitude_degrees: f64) -> Drive {
        let still_frames = self.still.observe(key);
        self.clock.advance(seconds);
        if let Some((sky, epoch)) = self.shown
            && epoch == self.clock.epoch()
            && loading_paused_for(mode, still_frames)
        {
            return Drive { sky, jumped: false };
        }
        let drive = self.daylight.step_on(
            &self.fit,
            self.clock.time_of_day(),
            self.clock.date(),
            latitude_degrees,
            self.clock.epoch(),
        );
        self.shown = Some((drive.sky, self.clock.epoch()));
        self.water = water_time_of(&self.clock);
        drive
    }
}

/// The clock's water time, in seconds: the days it has run and the part of this one, times the length
/// of a day.
fn water_time_of(clock: &WorldClock) -> f64 {
    (clock.day() as f64 + clock.time_of_day()) * clock.day_length_seconds()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::STILL_FRAMES;

    /// A day of the default half hour and frames of a sixtieth of a second: a step of the sun far
    /// under a jump's 2 degrees.
    fn clock() -> DayClock<u32> {
        DayClock::new(WorldClock::new(0.5, 1800.0), SkyFit::at_spawn(0.0))
    }

    /// Over the Planet's equator: the place does not matter to these.
    const LAT: f64 = 0.0;
    const FRAME: f64 = 1.0 / 60.0;
    const STEP: f64 = FRAME / 1800.0;

    /// Stands the camera at `key` in `mode` until the sky is held (the frames that gate it, and
    /// one more), and gives the sky held.
    fn hold(day: &mut DayClock<u32>, key: u32) -> DaySky {
        for _ in 0..=STILL_FRAMES {
            day.frame(FRAME, key, Mode::Reference, LAT);
        }
        let held = day.frame(FRAME, key, Mode::Reference, LAT);
        assert!(!held.jumped);
        held.sky
    }

    #[test]
    fn a_moving_camera_runs_the_clock_and_shows_it_a_frame_at_a_time() {
        for mode in [Mode::Primary, Mode::Reference] {
            let mut day = clock();
            day.frame(FRAME, 0, mode, LAT);
            let mut last = day.frame(FRAME, 1, mode, LAT).sky;
            for camera in 2..=30 {
                let sky = day.frame(FRAME, camera, mode, LAT).sky;
                assert!((sky.time_of_day - last.time_of_day - STEP).abs() < 1e-9);
                last = sky;
            }
            assert!((day.clock().time_of_day() - (0.5 + 31.0 * STEP)).abs() < 1e-9);
        }
    }

    #[test]
    fn in_primary_a_player_standing_still_does_not_stop_the_day() {
        let mut day = clock();
        day.frame(FRAME, 7, Mode::Primary, LAT);
        let mut last = day.frame(FRAME, 7, Mode::Primary, LAT).sky;
        for _ in 0..600 {
            let drive = day.frame(FRAME, 7, Mode::Primary, LAT);
            assert!(!drive.jumped);
            assert!((drive.sky.time_of_day - last.time_of_day - STEP).abs() < 1e-9);
            last = drive.sky;
        }
        assert!((day.clock().time_of_day() - (0.5 + 602.0 * STEP)).abs() < 1e-9);
    }

    #[test]
    fn a_still_reference_view_holds_the_sky_it_shows_and_the_clock_runs_on() {
        let mut day = clock();
        day.frame(FRAME, 0, Mode::Reference, LAT);
        let held = hold(&mut day, 1);
        let before = day.clock().time_of_day();
        for _ in 0..600 {
            let drive = day.frame(FRAME, 1, Mode::Reference, LAT);
            assert_eq!(drive.sky, held);
            assert!(!drive.jumped);
        }
        let ran = day.clock().time_of_day() - before;
        assert!((ran - 600.0 * STEP).abs() < 1e-9, "{ran}");
    }

    #[test]
    fn the_sky_is_held_from_the_frame_the_scene_gate_closes_and_not_before() {
        let mut day = clock();
        // Frame n of a camera that stays has been unchanged for n frames; the scene's hold (and so
        // the sky's) begins at STILL_FRAMES.
        let shown: Vec<f64> = (0..STILL_FRAMES + 3)
            .map(|_| day.frame(FRAME, 5, Mode::Reference, LAT).sky.time_of_day)
            .collect();
        for n in 1..STILL_FRAMES as usize {
            assert!(shown[n] > shown[n - 1], "frame {n} still runs: {shown:?}");
        }
        for n in STILL_FRAMES as usize..shown.len() {
            assert_eq!(shown[n], shown[n - 1], "frame {n} is held: {shown:?}");
        }
    }

    #[test]
    fn the_water_time_is_the_clocks_in_seconds_held_while_the_sky_is_and_caught_up_in_one_step() {
        let mut day = clock();
        day.frame(FRAME, 0, Mode::Reference, LAT);
        let in_seconds = |day: &DayClock<u32>| {
            (day.clock().day() as f64 + day.clock().time_of_day())
                * day.clock().day_length_seconds()
        };
        assert_eq!(day.water_time(), in_seconds(&day));
        hold(&mut day, 1);
        let held = day.water_time();
        // Held for as long as the view is Still, and the clock goes on.
        for _ in 0..600 {
            day.frame(FRAME, 1, Mode::Reference, LAT);
            assert_eq!(day.water_time(), held);
        }
        // The clock ran the 600 frames, and the frames of the hold's own before the first held one.
        let ran = in_seconds(&day) - held;
        assert!((10.0..10.2).contains(&ran), "{ran}");
        // The view moves: it catches up in the one step, to the clock's own time.
        day.frame(FRAME, 2, Mode::Reference, LAT);
        assert_eq!(day.water_time(), in_seconds(&day));
        assert!(day.water_time() - held > 10.0);
    }

    #[test]
    fn the_water_time_runs_in_primary_whatever_the_camera_and_a_paused_clock_holds_it() {
        let mut day = clock();
        let mut last = {
            day.frame(FRAME, 7, Mode::Primary, LAT);
            day.water_time()
        };
        for _ in 0..120 {
            day.frame(FRAME, 7, Mode::Primary, LAT);
            assert!((day.water_time() - last - FRAME).abs() < 1e-6);
            last = day.water_time();
        }
        day.clock_mut().set_paused(true);
        for camera in 0..30 {
            day.frame(FRAME, camera, Mode::Primary, LAT);
            assert_eq!(day.water_time(), last);
        }
    }

    #[test]
    fn setting_the_clock_shows_the_water_at_its_new_time_at_once_even_while_held() {
        let mut day = clock();
        day.frame(FRAME, 0, Mode::Reference, LAT);
        hold(&mut day, 7);
        let held = day.water_time();
        day.clock_mut().set_time_of_day(0.8);
        day.frame(FRAME, 7, Mode::Reference, LAT);
        let want = (day.clock().day() as f64 + 0.8 + STEP) * 1800.0;
        assert!(
            (day.water_time() - want).abs() < 1e-6,
            "{} for {want}",
            day.water_time()
        );
        assert_ne!(day.water_time(), held);
        // And it holds again.
        let shown = day.water_time();
        for _ in 0..10 {
            day.frame(FRAME, 7, Mode::Reference, LAT);
            assert_eq!(day.water_time(), shown);
        }
    }

    #[test]
    fn a_view_that_moves_again_catches_the_shown_sky_up_with_the_clock() {
        let mut day = clock();
        day.frame(FRAME, 0, Mode::Reference, LAT);
        let held = hold(&mut day, 1);
        // A short stand (4 s of a half hour's day, under a degree): the catch-up is a drift.
        for _ in 0..240 {
            day.frame(FRAME, 1, Mode::Reference, LAT);
        }
        let moved = day.frame(FRAME, 2, Mode::Reference, LAT);
        assert!(!moved.jumped);
        assert_eq!(moved.sky.time_of_day, day.clock().time_of_day());
        assert!(moved.sky.time_of_day - held.time_of_day > 200.0 * STEP);
    }

    #[test]
    fn a_catch_up_beyond_the_jump_threshold_is_a_jump() {
        let mut day = clock();
        day.frame(FRAME, 0, Mode::Reference, LAT);
        hold(&mut day, 1);
        // Two minutes of a half hour's day: 24 degrees of the sun's turn at the time of noon and
        // more, well over the 2 a jump is.
        for _ in 0..(120 * 60) {
            day.frame(FRAME, 1, Mode::Reference, LAT);
        }
        let moved = day.frame(FRAME, 2, Mode::Reference, LAT);
        assert!(moved.jumped);
        assert_eq!(moved.sky.time_of_day, day.clock().time_of_day());
        // And it is one jump: the frame after is a drift again.
        assert!(!day.frame(FRAME, 3, Mode::Reference, LAT).jumped);
    }

    #[test]
    fn leaving_reference_for_primary_releases_the_hold_too() {
        let mut day = clock();
        day.frame(FRAME, 0, Mode::Reference, LAT);
        let held = hold(&mut day, 1);
        for _ in 0..30 {
            day.frame(FRAME, 1, Mode::Reference, LAT);
        }
        let primary = day.frame(FRAME, 1, Mode::Primary, LAT);
        assert_eq!(primary.sky.time_of_day, day.clock().time_of_day());
        assert!(primary.sky.time_of_day > held.time_of_day);
    }

    #[test]
    fn setting_the_clock_while_the_sky_is_held_shows_it_at_once_as_one_jump_and_then_holds_again() {
        let mut day = clock();
        day.frame(FRAME, 0, Mode::Reference, LAT);
        hold(&mut day, 7);
        day.clock_mut().set_time_of_day(0.8);
        let set = day.frame(FRAME, 7, Mode::Reference, LAT);
        assert!(set.jumped);
        assert!((set.sky.time_of_day - 0.8 - STEP).abs() < 1e-9);
        for _ in 0..10 {
            let drive = day.frame(FRAME, 7, Mode::Reference, LAT);
            assert!(!drive.jumped);
            assert_eq!(drive.sky, set.sky);
        }
    }

    #[test]
    fn a_paused_clock_does_not_run_under_a_moving_camera() {
        let mut day = clock();
        let first = day.frame(FRAME, 0, Mode::Primary, LAT);
        day.clock_mut().set_paused(true);
        for camera in 1..30 {
            assert_eq!(day.frame(FRAME, camera, Mode::Primary, LAT).sky, first.sky);
        }
    }

    #[test]
    fn a_running_clock_under_a_moving_camera_drifts_and_does_not_jump() {
        let mut day = clock();
        assert!(
            day.frame(FRAME, 0, Mode::Primary, LAT).jumped,
            "the first sky is a jump"
        );
        for camera in 1..600 {
            assert!(
                !day.frame(FRAME, camera, Mode::Primary, LAT).jumped,
                "frame {camera}"
            );
        }
    }

    #[test]
    fn the_renderers_year_is_the_clocks_and_a_new_planets_date_is_the_pinned_one() {
        assert_eq!(render::daylight::YEAR_DAYS, sim::YEAR_DAYS);
        assert_eq!(
            u64::from(render::daylight::PINNED_DATE),
            sim::NEW_PLANET_DAY
        );
        assert_eq!(u64::from(clock().clock().date()), sim::NEW_PLANET_DAY);
    }

    #[test]
    fn the_sky_is_the_dates_and_the_latitudes_and_a_date_jump_is_one_jump_of_the_sun() {
        let mut day = clock();
        let summer = day.frame(FRAME, 0, Mode::Primary, 45.0).sky;
        day.clock_mut().set_date(12);
        let winter = day.frame(FRAME, 0, Mode::Primary, 45.0);
        assert!(winter.jumped);
        // The same time of day and place, the other solstice: the sun is lower at noon's hour.
        assert!(
            winter.sky.sun[1] < summer.sun[1] - 0.3,
            "{:?} {:?}",
            winter.sky,
            summer
        );
        assert!(!day.frame(FRAME, 0, Mode::Primary, 45.0).jumped);
        // The latitude is the camera's: a step of it is a different sky at the same clock.
        let south = day.frame(FRAME, 0, Mode::Primary, -45.0);
        assert!(south.sky.sun[1] > winter.sky.sun[1] + 0.3);
        // Setting the time of day keeps the date.
        day.clock_mut().set_time_of_day(0.9);
        assert_eq!(day.clock().date(), 12);
    }

    #[test]
    fn a_new_planet_starts_at_the_spawns_morning_golden_hour_of_the_pinned_date() {
        for latitude in [0.0, 30.0, 46.0, -36.33, -40.0, 75.0] {
            let fit = SkyFit::at_spawn(latitude);
            let sky = DaySky::on(
                &fit,
                fit.start_time(),
                render::daylight::PINNED_DATE,
                latitude,
            );
            assert!(
                (sky.sun_elevation_degrees() - 8.0).abs() < 0.05,
                "{latitude}"
            );
            assert!(fit.start_time() < 0.5, "a morning: {latitude}");
            // And the evening's is the hero look: the sun where hero light B has it.
            let hero = DaySky::on(
                &fit,
                fit.hero_time(),
                render::daylight::PINNED_DATE,
                latitude,
            );
            let off = render::daylight::angle_between(hero.sun, render::Sun::default().direction());
            assert!(off.to_degrees() < 1.0, "{latitude}: {}", off.to_degrees());
        }
    }

    /// The hero look and the start at the Spawn of `planet`, as the client finds it.
    fn check_the_spawn_of(planet: &planet_gen::planet::Planet) -> (f64, f64, f64) {
        let latitude = crate::spawn_latitude(planet);
        let fit = SkyFit::at_spawn(latitude);
        let hero = render::Sun::default().direction();
        let at = |t| DaySky::on(&fit, t, render::daylight::PINNED_DATE, latitude);
        let off = |sky: &DaySky| render::daylight::angle_between(sky.sun, hero).to_degrees();
        let hero_off = off(&at(fit.hero_time()));
        assert!(hero_off < 1.0, "{latitude}: {hero_off}");
        // The start is 8 degrees up on the way up, at the azimuth that real geometry gives it: the
        // morning mirror of the hero direction is az -62.5, and the sun's golden hours on day 3 are
        // more than 200 degrees of the compass apart, not 172.5.
        let start = at(fit.start_time());
        assert!((start.sun_elevation_degrees() - 8.0).abs() < 0.01);
        let mirror = render::DaySky::at(1.0 - render::daylight::hero_time_of_day()).sun;
        let miss = render::daylight::angle_between(start.sun, mirror).to_degrees();
        (latitude, f64::from(hero_off), f64::from(miss))
    }

    #[test]
    fn at_the_spawn_of_the_test_planet_the_hero_sun_is_hero_light_b() {
        // The same function that fits the game's sky (and look-dev's), on the map that is small
        // enough for a test.
        let planet = planet_gen::planet::Planet::new(planet_gen::world_map::WorldMap::for_tests(
            crate::SEED,
        ));
        let (latitude, _, miss) = check_the_spawn_of(&planet);
        assert!(
            latitude.abs() <= 90.0 && miss > 10.0 && miss < 120.0,
            "{latitude} {miss}"
        );
    }

    /// The real Planet's Spawn, which takes the full-size world map (read from the cache folder, or
    /// built in minutes): `cargo test --release -p client -- --ignored --nocapture
    /// the_real_spawn`. The one number the PR #356 and the docs quote is this one's.
    #[test]
    #[ignore = "needs the full-size world map"]
    fn the_real_spawn_has_the_hero_sun_and_a_morning_start() {
        let planet = planet_gen::planet::Planet::new(crate::world_map().0);
        let (latitude, hero_off, miss) = check_the_spawn_of(&planet);
        let fit = SkyFit::at_spawn(latitude);
        eprintln!(
            "real Spawn latitude {latitude:.3}, hero time {:.4}, start {:.4}, hero {hero_off:.3} deg off, start {miss:.1} deg from the morning mirror, offset {} days",
            fit.hero_time(),
            fit.start_time(),
            fit.offset_days()
        );
    }

    #[test]
    fn fitting_the_sky_to_the_spawn_forgets_the_shown_sky_and_jumps_the_sun() {
        let mut day = clock();
        day.frame(FRAME, 0, Mode::Primary, -36.33);
        for _ in 0..=STILL_FRAMES {
            day.frame(FRAME, 0, Mode::Reference, -36.33);
        }
        let before = day.frame(FRAME, 0, Mode::Reference, -36.33);
        assert!(!before.jumped);
        day.set_fit(SkyFit::at_spawn(-36.33));
        assert_eq!(day.fit, SkyFit::at_spawn(-36.33));
        // Held or not, the next frame is the new sky, and a jump.
        assert!(day.frame(FRAME, 0, Mode::Reference, -36.33).jumped);
        assert!(!day.frame(FRAME, 0, Mode::Reference, -36.33).jumped);
    }
}
