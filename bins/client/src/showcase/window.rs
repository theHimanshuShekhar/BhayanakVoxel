//! The flythrough in the window (`client flythrough PATH.toml`, no `--offline`): real time, for a
//! screen recording. The clock of the flight is the window's frame time, so a hitch of the
//! machine slows the video and does not skip it, and the streaming runs as it does in the game
//! (the loader looks ahead along the camera's velocity).
//!
//! The phases:
//! 1. **Waiting**: the camera is at the first key and the flight has not begun, until the streaming
//!    has caught up to it (the Guard, the level 0 ring under it), up to [`WAIT_CAP_S`].
//! 2. **Warming** (`--warm`): the camera moves along the path at a point every [`WARM_STEP_S`]
//!    seconds of the flight, a point as soon as the streaming has caught up to it or after
//!    [`WARM_POINT_CAP_S`]; each slow point is logged. Then waiting again at the start.
//! 3. **Playing**: the flight, at the window's frame time, and a line in the log for every second in
//!    which the streaming was behind the camera ([`BEHIND_METRES`]): it says so, and does not hide it.
//! 4. **Holding** the last frame for [`HOLD_S`], then the window closes.
//!
//! This is a state machine and nothing else, so the order of the phases is tested without a window.

use std::path::Path;
use std::sync::Arc;

use planet_gen::planet::Planet;
use planet_gen::world_map::WorldMap;
use render::daylight::{PINNED_DATE, SkyFit};
use render::{Daylight, Drive};

use super::flight::{Flight, Pose, V3};
use super::places::PlanetPlaces;
use super::script::{Render, Script};
use crate::bench::lookdev::tour::World as TourWorld;

/// The longest the flight waits at its start, in seconds.
pub const WAIT_CAP_S: f64 = 1_800.0;
/// The seconds of the flight between the points of the warm pass, and the most a point waits.
pub const WARM_STEP_S: f64 = 0.5;
pub const WARM_POINT_CAP_S: f64 = 30.0;
/// A point that took longer than this to stream is said to be slow.
const SLOW_POINT_S: f64 = 2.0;
/// How far, in metres, the scene may be behind the camera before the second is reported as behind.
pub const BEHIND_METRES: f64 = 25.0;
/// Seconds the last frame is held.
pub const HOLD_S: f64 = 2.0;
/// The longest frame time the flight's clock takes (a stall does not skip the video).
pub const MAX_STEP_S: f64 = 0.1;

/// What the streaming looked like at the camera this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Streaming {
    /// The scene has reached the camera and nothing waits on bricks or the loader.
    pub caught_up: bool,
    /// How far the scene is behind the camera, in metres.
    pub lag_metres: f64,
    pub queued: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Waiting { waited: f64, after_warm: bool },
    Warming { t: f64, waited: f64 },
    Playing { t: f64 },
    Holding { left: f64 },
}

/// The flight of a script, with its places found on the Planet of `map`: for the loading thread.
pub fn flight_of(path: &Path, map: Arc<WorldMap>) -> Result<(Flight, Render), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let script = Script::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let render = script.render()?;
    let planet = Planet::from_shared_map(map);
    let world = TourWorld::new(&planet, machine::bulk_threads());
    let places = PlanetPlaces::new(&world, !script.tour_names().is_empty());
    let keys = script
        .resolve(&places)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let flight = Flight::new(&keys, script.settings(&places))?;
    Ok((flight, render))
}

/// A flight being played.
pub struct Playback {
    flight: Flight,
    render: Render,
    fit: SkyFit,
    daylight: Daylight,
    phase: Phase,
    warm: bool,
    /// Whether the UI is hidden (the window toggles it).
    pub hide_ui: bool,
    ground: Box<dyn Fn(V3) -> f64>,
    /// The seconds of the playing in which the streaming was behind, and the worst lag seen in the
    /// second that is running.
    behind_seconds: u32,
    second: u32,
    worst: Streaming,
    slow_points: u32,
}

impl Playback {
    pub fn new(
        flight: Flight,
        render: Render,
        fit: SkyFit,
        warm: bool,
        hide_ui: bool,
        ground: Box<dyn Fn(V3) -> f64>,
    ) -> Self {
        Self {
            flight,
            render,
            fit,
            daylight: Daylight::new(),
            phase: Phase::Waiting {
                waited: 0.0,
                after_warm: false,
            },
            warm,
            hide_ui,
            ground,
            behind_seconds: 0,
            second: 0,
            worst: Streaming::default(),
            slow_points: 0,
        }
    }

    /// The seconds into the flight the camera is at.
    pub fn time(&self) -> f64 {
        match self.phase {
            Phase::Waiting { .. } => 0.0,
            Phase::Warming { t, .. } | Phase::Playing { t } => t,
            Phase::Holding { .. } => self.flight.duration(),
        }
    }

    /// The script's render settings (its Weather's regime).
    pub fn render(&self) -> &Render {
        &self.render
    }

    /// The sky of `pose` over the point at `latitude` (degrees): a drift from the frame before, or a
    /// jump where the script jumps it (the first frame, the end of the warm pass).
    pub fn sky(&mut self, pose: &Pose, latitude: f64) -> Drive {
        let date = self.render.date.unwrap_or(PINNED_DATE);
        self.daylight
            .step_on(&self.fit, pose.time_of_day, date, latitude, 0)
    }

    #[cfg(test)]
    /// Whether the clock of the flight is running: the video is being made.
    pub fn is_playing(&self) -> bool {
        matches!(self.phase, Phase::Playing { .. })
    }

    #[cfg(test)]
    /// Whether the warm pass is running.
    pub fn is_warming(&self) -> bool {
        matches!(self.phase, Phase::Warming { .. })
    }

    /// The pose of the camera now.
    pub fn pose(&self) -> Pose {
        self.flight.pose_at(self.time(), Some(&*self.ground))
    }

    /// The camera's velocity, in Voxels a second, which the loader looks ahead along: none while it
    /// waits or holds.
    pub fn velocity(&self) -> V3 {
        if !matches!(self.phase, Phase::Playing { .. } | Phase::Warming { .. }) {
            return [0.0; 3];
        }
        let t = self.time();
        let step = 1.0 / 30.0;
        let (a, b) = (
            self.flight.pose_at(t, Some(&*self.ground)).position,
            self.flight.pose_at(t + step, Some(&*self.ground)).position,
        );
        std::array::from_fn(|i| (b[i] - a[i]) / step)
    }

    /// Takes in a frame of `dt` seconds, with what the streaming was at the camera of [`Playback::pose`].
    /// Returns true when the flight is over and the window is to close.
    pub fn advance(&mut self, dt: f64, streaming: Streaming) -> bool {
        let dt = dt.clamp(0.0, MAX_STEP_S);
        let duration = self.flight.duration();
        self.phase = match self.phase {
            Phase::Waiting { waited, after_warm } => {
                let waited = waited + dt;
                if streaming.caught_up || waited >= WAIT_CAP_S {
                    if !streaming.caught_up {
                        eprintln!(
                            "flythrough: the streaming did not catch up to the start in {waited:.0} s; flying anyway"
                        );
                    }
                    if self.warm && !after_warm {
                        eprintln!("flythrough: warming the path ({:.0} s of flight)", duration);
                        Phase::Warming {
                            t: 0.0,
                            waited: 0.0,
                        }
                    } else {
                        eprintln!("flythrough: playing {duration:.1} s");
                        Phase::Playing { t: 0.0 }
                    }
                } else {
                    Phase::Waiting { waited, after_warm }
                }
            }
            Phase::Warming { t, waited } => {
                let waited = waited + dt;
                if streaming.caught_up || waited >= WARM_POINT_CAP_S {
                    if waited > SLOW_POINT_S {
                        self.slow_points += 1;
                        eprintln!(
                            "flythrough: warm: t {t:.1} s took {waited:.1} s to stream{}",
                            if streaming.caught_up {
                                ""
                            } else {
                                " and did not catch up"
                            }
                        );
                    }
                    // The last point is the end of the flight itself, not the last half second before it.
                    let next = (t + WARM_STEP_S).min(duration);
                    if t >= duration {
                        eprintln!(
                            "flythrough: the warm pass is done, {} slow points",
                            self.slow_points
                        );
                        Phase::Waiting {
                            waited: 0.0,
                            after_warm: true,
                        }
                    } else {
                        Phase::Warming {
                            t: next,
                            waited: 0.0,
                        }
                    }
                } else {
                    Phase::Warming { t, waited }
                }
            }
            Phase::Playing { t } => {
                let next = t + dt;
                self.note_streaming(next, streaming);
                if next >= duration {
                    // The last second of the flight is not whole: its lag is said all the same.
                    self.say_second();
                    eprintln!(
                        "flythrough: done; the streaming was behind the camera in {} of {:.0} s",
                        self.behind_seconds, duration
                    );
                    Phase::Holding { left: HOLD_S }
                } else {
                    Phase::Playing { t: next }
                }
            }
            Phase::Holding { left } => Phase::Holding { left: left - dt },
        };
        matches!(self.phase, Phase::Holding { left } if left <= 0.0)
    }

    /// Counts a frame of the playing: once a second, says if the streaming was behind in it.
    fn note_streaming(&mut self, t: f64, streaming: Streaming) {
        if streaming.lag_metres > self.worst.lag_metres {
            self.worst = streaming;
        }
        let second = t.floor() as u32;
        if second != self.second {
            self.say_second();
            self.second = second;
        }
    }

    /// Says, if the streaming was behind the camera in the second that is running (or ran to the end
    /// of the flight), where; and starts the next second's worst afresh.
    fn say_second(&mut self) {
        if self.worst.lag_metres > BEHIND_METRES {
            self.behind_seconds += 1;
            eprintln!(
                "flythrough: t {:.0} s: the streaming was behind the camera by up to {:.0} m, {} bricks queued (the video may show holes here)",
                self.second, self.worst.lag_metres, self.worst.queued
            );
        }
        self.worst = Streaming::default();
    }

    #[cfg(test)]
    /// Seconds of the playing in which the streaming was behind.
    pub fn behind_seconds(&self) -> u32 {
        self.behind_seconds
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::showcase::flight::{ResolvedKey, Settings};

    fn playback(warm: bool) -> Playback {
        playback_of(warm, 3.0)
    }

    fn playback_of(warm: bool, seconds: f64) -> Playback {
        let key = |at: f64, lon: f64| {
            let (s, c) = f64::to_radians(lon).sin_cos();
            ResolvedKey {
                at,
                position: [c * 6_400_100.0, 0.0, s * 6_400_100.0],
                forward: [0.0, 0.0, 1.0],
                time_of_day: 0.5,
                cover: None,
            }
        };
        let flight = Flight::new(
            &[key(0.0, 0.0), key(seconds, 0.1)],
            Settings {
                sea_voxels: 6_400_000.0,
                voxels_per_metre: 20.0,
                ease: true,
                clearance_m: 0.0,
            },
        )
        .unwrap();
        let render = crate::showcase::script::Script::parse(
            "[[key]]\nat = { lat = 0, lon = 0 }\nlook = { bearing = 0 }\n",
        )
        .unwrap()
        .render()
        .unwrap();
        Playback::new(
            flight,
            render,
            SkyFit::at_spawn(0.0),
            warm,
            false,
            Box::new(|_| 0.0),
        )
    }

    const CAUGHT: Streaming = Streaming {
        caught_up: true,
        lag_metres: 0.0,
        queued: 0,
    };
    const BEHIND: Streaming = Streaming {
        caught_up: false,
        lag_metres: 90.0,
        queued: 400,
    };

    #[test]
    fn the_flight_does_not_begin_until_the_streaming_has_caught_up_to_its_start() {
        let mut p = playback(false);
        for _ in 0..50 {
            assert!(!p.advance(0.016, BEHIND));
            assert!(!p.is_playing());
            assert_eq!(p.time(), 0.0);
        }
        p.advance(0.016, CAUGHT);
        assert!(p.is_playing());
    }

    #[test]
    fn it_plays_at_the_window_clock_and_a_stall_does_not_skip_the_video() {
        let mut p = playback(false);
        p.advance(0.016, CAUGHT);
        p.advance(0.016, CAUGHT);
        assert!((p.time() - 0.016).abs() < 1e-12);
        // A frame of two seconds moves the flight by the cap, not by two seconds.
        p.advance(2.0, CAUGHT);
        assert!((p.time() - (0.016 + MAX_STEP_S)).abs() < 1e-12);
    }

    #[test]
    fn it_plays_the_whole_flight_then_holds_and_asks_to_close() {
        let mut p = playback(false);
        p.advance(0.0, CAUGHT);
        let mut frames = 0;
        while !p.advance(0.05, CAUGHT) {
            frames += 1;
            assert!(frames < 10_000);
        }
        // 3 s of flight and 2 s held, at 50 ms.
        assert!((frames as f64 * 0.05 - 5.0).abs() < 0.2, "{frames}");
        assert!((p.time() - 3.0).abs() < 1e-12);
    }

    #[test]
    fn a_pre_pass_walks_the_path_waits_at_slow_points_and_goes_back_to_the_start() {
        let mut p = playback(true);
        p.advance(0.016, CAUGHT);
        assert!(!p.is_playing());
        let mut points = 0;
        let mut last = -1.0;
        // Each point is left when the streaming has caught up.
        while !p.is_playing() {
            if p.is_warming() && p.time() != last {
                last = p.time();
                points += 1;
                // A slow one: the camera waits at it.
                for _ in 0..25 {
                    p.advance(0.1, BEHIND);
                    assert_eq!(p.time(), last);
                }
            }
            p.advance(0.1, CAUGHT);
            assert!(points < 100);
        }
        // 3 s at 0.5 s: seven points, then the camera is back at the start and plays from 0.
        assert_eq!(points, 7);
        assert_eq!(p.time(), 0.0);
        assert_eq!(p.slow_points, 7);
    }

    #[test]
    fn the_streaming_behind_the_camera_is_counted_by_the_second_not_hidden() {
        let mut p = playback(false);
        p.advance(0.0, CAUGHT);
        // A second and a half behind, then caught up.
        for _ in 0..15 {
            p.advance(0.1, BEHIND);
        }
        for _ in 0..15 {
            p.advance(0.1, CAUGHT);
        }
        assert_eq!(
            p.behind_seconds(),
            2,
            "the seconds 0 and 1 had a frame behind"
        );
    }

    #[test]
    fn the_warm_pass_visits_the_end_of_the_flight_and_the_last_part_second_is_said() {
        // 3.2 s: the points are at 0, 0.5, ... 3.0 and then at 3.2, where the flight ends.
        let mut p = playback_of(true, 3.2);
        p.advance(0.016, CAUGHT);
        let mut times = Vec::new();
        while !p.is_playing() {
            if p.is_warming() && times.last() != Some(&p.time()) {
                times.push(p.time());
            }
            p.advance(0.1, CAUGHT);
            assert!(times.len() < 100);
        }
        assert_eq!(times.len(), 8, "{times:?}");
        assert_eq!(times.last(), Some(&3.2));
        // Behind only in the last 0.4 s of a flight of 3.5 s: the second that is not whole counts.
        let mut p = playback_of(false, 3.5);
        p.advance(0.0, CAUGHT);
        for n in 0..36 {
            p.advance(0.1, if n >= 31 { BEHIND } else { CAUGHT });
        }
        assert_eq!(p.behind_seconds(), 1);
    }

    #[test]
    fn the_camera_does_not_move_while_waiting_and_has_no_velocity_to_look_ahead_along() {
        let p = playback(false);
        assert_eq!(p.velocity(), [0.0; 3]);
        assert_eq!(p.pose(), p.pose());
    }
}
