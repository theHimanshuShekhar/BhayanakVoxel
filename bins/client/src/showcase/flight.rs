//! The flight of the showcase: the camera's path through the keyframes of a script, as a pure
//! function of the time in seconds (`Flight::pose_at`), with no clock, no random numbers and no
//! state, so that every machine draws the same frames from the same script (ADR 0003).
//!
//! **What is a spline of what.** A camera at the Planet's scale cannot be a spline of its x, y, z:
//! a hop from orbit to the ground would cut through the Planet. So the position is a direction and a
//! height, each a spline of its own:
//! - the direction (a unit vector, a spline of its three numbers and put back on the sphere), and
//! - the height above sea level, as `asinh(metres / HEIGHT_SCALE)`, which is roughly the logarithm of
//!   the height: a descent from orbit is a steady fall in scale, not a long drift and a plunge at the
//!   end, and it is smooth through the sea level and below it.
//!
//! The orientation is the direction the camera looks along, a spline of the three numbers of a unit
//! vector (put back on the sphere), with the horizon level to the Planet's up where the camera is. The
//! time of day and the cloud cover are splines of numbers. Each keyframe has a time, and the speed is
//! continuous through it ([`super::spline::Track`]).
//!
//! **Ground clearance.** A smooth curve through keys 40 km apart would go through a range between them.
//! With a `ground` (the map's height at a direction, in metres), the height is held a `clearance` over
//! it by a smooth maximum, so the camera rides over the relief and no key has to say so. Within a
//! second of a key the clearance fades to the key's own (a key 2 m over the ground keeps the camera
//! 2 m over it, and no more, as it comes to the key), so that a key is where the script put it. The
//! height is a monotone cubic ([`Track::monotone`]): it never swings under a low key on the way from
//! a high one to the next, which a Catmull-Rom curve does and which was a camera under the ground.

use render::Camera;

use super::spline::Track;
use crate::bench::path::level_camera;

pub type V3 = [f64; 3];

/// Metres at which the height's scale turns from linear to logarithmic.
const HEIGHT_SCALE: f64 = 10.0;

/// Seconds either side of a keyframe over which the ground clearance fades to the key's own: a key is
/// where the author put the camera (2 m over the ground, say), and it is drawn exactly there.
const CLEARANCE_FADE_S: f64 = 1.0;

/// The widest turn of the look between two keys, in degrees. A look is a spline of unit vectors: two
/// that are nearly opposite pass through nothing (the curve goes through the Planet's other side, or
/// snaps), so a script says the turn in two keys.
const MOST_TURN_DEGREES: f64 = 150.0;

/// How far from a vertical look (radians) the camera keeps its forward, so that the heading of a
/// camera that looks straight down is not the arbitrary one of nothing: 2 degrees.
const MIN_TILT: f64 = 0.035;

/// A keyframe, with its place resolved to Voxels from the Planet's centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedKey {
    /// Seconds from the start of the flight.
    pub at: f64,
    pub position: V3,
    /// The direction the camera looks along (need not be a unit vector).
    pub forward: V3,
    /// The time of day, in days: 0.5 is noon. Not wrapped: 0.9 then 1.1 goes through midnight.
    pub time_of_day: f64,
    /// The cloud cover, 0 to 1, if this key says one.
    pub cover: Option<f64>,
}

/// What a flight is built with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Sea level's distance from the Planet's centre, in Voxels.
    pub sea_voxels: f64,
    /// Voxels in a metre.
    pub voxels_per_metre: f64,
    /// Start and end at rest.
    pub ease: bool,
    /// Metres the camera keeps over the ground (`pose_at`'s `ground`), 0 for none.
    pub clearance_m: f64,
}

/// Where the camera is and what the sky is, at an instant of the flight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: V3,
    /// A unit vector.
    pub forward: V3,
    /// In `[0, 1)`.
    pub time_of_day: f64,
    /// `None`: the script gives no clouds.
    pub cover: Option<f32>,
}

impl Pose {
    /// The camera: the horizon level to the Planet's up where it is.
    pub fn camera(&self) -> Camera {
        let target: V3 = std::array::from_fn(|a| self.position[a] + self.forward[a] * 1_000.0);
        level_camera(self.position, target)
    }
}

/// The camera's path.
#[derive(Clone, Debug)]
pub struct Flight {
    settings: Settings,
    key_times: Vec<f64>,
    /// Each key's direction from the centre and its height over sea level in metres, for the
    /// height it keeps over the ground at the key.
    key_places: Vec<(V3, f64)>,
    duration: f64,
    direction: Track<3>,
    height: Track<1>,
    forward: Track<3>,
    time_of_day: Track<1>,
    cover: Option<Track<1>>,
}

fn norm(v: V3) -> f64 {
    v.iter().map(|c| c * c).sum::<f64>().sqrt()
}

fn unit(v: V3) -> V3 {
    let n = norm(v);
    if n == 0.0 {
        [0.0, 1.0, 0.0]
    } else {
        v.map(|c| c / n)
    }
}

/// `max(a, b)`, rounded over a width of `k`.
fn smooth_max(a: f64, b: f64, k: f64) -> f64 {
    0.5 * (a + b + ((a - b).powi(2) + k * k).sqrt())
}

impl Flight {
    /// The flight through `keys`, whose times increase.
    pub fn new(keys: &[ResolvedKey], settings: Settings) -> Result<Flight, String> {
        if keys.is_empty() {
            return Err("a flight needs a keyframe".into());
        }
        for pair in keys.windows(2) {
            if pair[1].at <= pair[0].at {
                return Err(format!(
                    "keyframe times must increase: {} s then {} s",
                    pair[0].at, pair[1].at
                ));
            }
        }
        for (n, pair) in keys.windows(2).enumerate() {
            let cos: f64 = (0..3)
                .map(|a| unit(pair[0].forward)[a] * unit(pair[1].forward)[a])
                .sum();
            let turn = cos.clamp(-1.0, 1.0).acos().to_degrees();
            if turn > MOST_TURN_DEGREES {
                return Err(format!(
                    "keys {} and {} look {turn:.0} degrees apart (the most is {MOST_TURN_DEGREES:.0}): \
                     the look cannot turn that far between two keys without snapping; add a key between them",
                    n + 1,
                    n + 2
                ));
            }
        }
        let times: Vec<f64> = keys.iter().map(|k| k.at).collect();
        let heights = keys.iter().map(|k| {
            let metres = (norm(k.position) - settings.sea_voxels) / settings.voxels_per_metre;
            [(metres / HEIGHT_SCALE).asinh()]
        });
        fn track<const N: usize>(times: &[f64], values: Vec<[f64; N]>, ease: bool) -> Track<N> {
            Track::new(times.to_vec(), values, ease)
        }
        let key_places = keys
            .iter()
            .map(|k| {
                let metres = (norm(k.position) - settings.sea_voxels) / settings.voxels_per_metre;
                (unit(k.position), metres)
            })
            .collect();
        let ease = settings.ease;
        // Covers that a key does not give are the last that one did (none before the first).
        let cover = keys.iter().any(|k| k.cover.is_some()).then(|| {
            let mut last = keys.iter().find_map(|k| k.cover).unwrap_or(0.0);
            let values = keys
                .iter()
                .map(|k| {
                    last = k.cover.unwrap_or(last);
                    [last]
                })
                .collect();
            track(&times, values, ease)
        });
        Ok(Flight {
            settings,
            key_times: times.clone(),
            key_places,
            duration: keys[keys.len() - 1].at - keys[0].at,
            direction: track(
                &times,
                keys.iter().map(|k| unit(k.position)).collect(),
                ease,
            ),
            height: Track::monotone(times.clone(), heights.collect(), ease),
            forward: track(&times, keys.iter().map(|k| unit(k.forward)).collect(), ease),
            time_of_day: track(&times, keys.iter().map(|k| [k.time_of_day]).collect(), ease),
            cover,
        })
    }

    /// Seconds from the first keyframe to the last.
    pub fn duration(&self) -> f64 {
        self.duration
    }

    /// The frames of a render at `fps` a second: one at every 1/fps from 0, the last at or before
    /// the end.
    pub fn frames(&self, fps: u32) -> u32 {
        (self.duration * f64::from(fps) + 1e-9).floor() as u32 + 1
    }

    /// The time of frame `n` at `fps` a second (an integer ratio, so no drift builds up).
    pub fn frame_time(&self, n: u32, fps: u32) -> f64 {
        f64::from(n) / f64::from(fps)
    }

    /// The pose at `t` seconds (before the start and after the end, the first and the last). `ground`
    /// is the height of the ground above sea level, in metres, at a unit direction: with it the
    /// camera keeps [`Settings::clearance_m`] over the relief.
    pub fn pose_at(&self, t: f64, ground: Option<&dyn Fn(V3) -> f64>) -> Pose {
        let t = t.clamp(0.0, self.duration);
        let direction = unit(self.direction.at(t));
        let mut metres = HEIGHT_SCALE * self.height.at(t)[0].sinh();
        if let (Some(ground), true) = (ground, self.settings.clearance_m > 0.0) {
            metres = self.held_over(ground, direction, metres, t);
        }
        let radius = self.settings.sea_voxels + metres * self.settings.voxels_per_metre;
        let position = direction.map(|c| c * radius);
        Pose {
            position,
            forward: keep_off_vertical(unit(self.forward.at(t)), unit(position)),
            time_of_day: self.time_of_day.at(t)[0].rem_euclid(1.0),
            cover: self
                .cover
                .as_ref()
                .map(|c| c.at(t)[0].clamp(0.0, 1.0) as f32),
        }
    }
}

impl Flight {
    /// `metres` (over sea level, at `t`, in `direction`) held over the ground. In the hop between two
    /// keys the clearance is [`Settings::clearance_m`], and it fades, over [`CLEARANCE_FADE_S`] of each
    /// key, to the key's own height over the ground there (at most the clearance): the camera comes to
    /// a key 2 m over the ground by the ground's own height and not through it, and a key is exactly
    /// where the script put it.
    fn held_over(&self, ground: &dyn Fn(V3) -> f64, direction: V3, metres: f64, t: f64) -> f64 {
        let clearance = self.settings.clearance_m;
        let hops = self.key_times.len();
        let next = self.key_times.partition_point(|&k| k <= t).min(hops - 1);
        let from = next.saturating_sub(1);
        let fade = |near: f64| {
            let w = (near / CLEARANCE_FADE_S).clamp(0.0, 1.0);
            w * w * (3.0 - 2.0 * w)
        };
        // How far each key of the hop has let the clearance go back to the full one, and what the
        // clearance is as that key leaves it.
        let of_key = |i: usize| {
            let near = (self.key_times[i] - t).abs();
            let (d, height) = self.key_places[i];
            let own = (height - ground(d)).min(clearance);
            let w = fade(near);
            (w, own + (clearance - own) * w)
        };
        let ((wa, ca), (wb, cb)) = (of_key(from), of_key(next));
        // Between the two, by how far each has let go: all the key's own at the key, the full
        // clearance where both have.
        let clear = if wa + wb > 0.0 {
            (ca * wb + cb * wa) / (wa + wb)
        } else {
            ca
        };
        let floor = ground(direction) + clear;
        smooth_max(metres, floor, clearance * 0.5 * wa.min(wb))
    }
}

/// `forward`, tilted off the vertical `up` if it is within [`MIN_TILT`] of it, towards the way the
/// Planet's own tangent frame heads (`planet::tangents`): a function of the place, so the camera
/// that looks straight down from orbit has one heading and the same on every run.
fn keep_off_vertical(forward: V3, up: V3) -> V3 {
    let along: f64 = (0..3).map(|a| forward[a] * up[a]).sum();
    let flat: V3 = std::array::from_fn(|a| forward[a] - up[a] * along);
    if norm(flat) > MIN_TILT.sin() {
        return forward;
    }
    let (ahead, _) = planet_gen::planet::tangents(up);
    let heading = if norm(flat) > 1e-9 { unit(flat) } else { ahead };
    let sign = along.signum();
    unit(std::array::from_fn(|a| {
        up[a] * sign * MIN_TILT.cos() + heading[a] * MIN_TILT.sin()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEA: f64 = 6_400_000.0;
    const VPM: f64 = 20.0;

    fn settings(ease: bool, clearance_m: f64) -> Settings {
        Settings {
            sea_voxels: SEA,
            voxels_per_metre: VPM,
            ease,
            clearance_m,
        }
    }

    /// A key `metres` over sea level at `lon` degrees along the equator (the +x axis towards +z),
    /// looking `forward`.
    fn key(at: f64, lon: f64, metres: f64, forward: V3) -> ResolvedKey {
        let (s, c) = lon.to_radians().sin_cos();
        let radius = SEA + metres * VPM;
        ResolvedKey {
            at,
            position: [c * radius, 0.0, s * radius],
            forward,
            time_of_day: 0.5,
            cover: None,
        }
    }

    fn flight(ease: bool) -> Flight {
        Flight::new(
            &[
                key(0.0, 0.0, 15_000_000.0, [-1.0, 0.0, 0.0]),
                key(4.0, 20.0, 30_000.0, [0.0, 0.0, 1.0]),
                key(10.0, 20.5, 400.0, [0.0, 0.2, 1.0]),
            ],
            settings(ease, 0.0),
        )
        .unwrap()
    }

    fn height_m(p: &Pose) -> f64 {
        (norm(p.position) - SEA) / VPM
    }

    #[test]
    fn the_same_flight_gives_the_same_poses_every_time() {
        let (a, b) = (flight(true), flight(true));
        for n in 0..=600 {
            let t = a.frame_time(n, 60);
            assert_eq!(a.pose_at(t, None), b.pose_at(t, None), "frame {n}");
        }
    }

    #[test]
    fn the_flight_is_exactly_its_keys_at_their_times() {
        let f = flight(true);
        for (t, metres) in [(0.0, 15_000_000.0), (4.0, 30_000.0), (10.0, 400.0)] {
            let h = height_m(&f.pose_at(t, None));
            assert!((h - metres).abs() / metres < 1e-9, "{t}: {h}");
        }
        assert_eq!(f.duration(), 10.0);
    }

    #[test]
    fn frames_are_at_a_fixed_rate_with_the_last_at_or_before_the_end() {
        let f = flight(true);
        assert_eq!(f.frames(60), 601);
        assert_eq!(f.frames(30), 301);
        assert_eq!(f.frame_time(600, 60), 10.0);
        // A length that is not a whole number of frames ends on the last whole one.
        let g = Flight::new(
            &[
                key(0.0, 0.0, 10.0, [0.0, 0.0, 1.0]),
                key(1.01, 1.0, 10.0, [0.0, 0.0, 1.0]),
            ],
            settings(true, 0.0),
        )
        .unwrap();
        assert_eq!(g.frames(60), 61);
    }

    #[test]
    fn a_descent_from_orbit_never_goes_under_the_ground_it_started_over() {
        // Camera positions stay on or above the sea: the curve is in direction and height, so a
        // hop of 20 degrees of arc does not cut a chord through the Planet.
        let f = flight(true);
        for n in 0..=600 {
            let p = f.pose_at(f.frame_time(n, 60), None);
            assert!(height_m(&p) > 300.0, "frame {n}: {}", height_m(&p));
        }
    }

    #[test]
    fn the_height_falls_in_steady_steps_of_scale_not_all_at_the_end() {
        let f = flight(true);
        // Halfway in time between the orbit key and the 30 km key, the height is near the geometric
        // mean of the two (a log scale), not near the arithmetic one.
        let mid = height_m(&f.pose_at(2.0, None));
        let geometric = (15_000_000.0f64 * 30_000.0).sqrt();
        assert!(mid > geometric / 4.0 && mid < geometric * 4.0, "{mid}");
        assert!(mid < 15_000_000.0 / 4.0);
    }

    #[test]
    fn easing_starts_and_ends_at_rest() {
        let step = |f: &Flight, t: f64| {
            let (a, b) = (
                f.pose_at(t, None).position,
                f.pose_at(t + 1e-4, None).position,
            );
            norm(std::array::from_fn(|i| b[i] - a[i])) / 1e-4
        };
        // At rest at the ends: the speed one frame in is a thousandth of the speed in the middle,
        // where an unconstrained start is at speed at once.
        let eased = flight(true);
        let cruise = step(&eased, 2.0);
        assert!(
            step(&eased, 0.0) < cruise / 1_000.0,
            "{}",
            step(&eased, 0.0)
        );
        assert!(step(&eased, 10.0 - 1e-4) < cruise / 1_000.0);
        assert!(step(&flight(false), 0.0) > 100.0 * step(&eased, 0.0));
    }

    #[test]
    fn the_camera_is_continuous_across_every_frame() {
        let f = flight(true);
        let mut last = f.pose_at(0.0, None);
        for n in 1..=600 {
            let p = f.pose_at(f.frame_time(n, 60), None);
            let turn: f64 = (0..3).map(|a| p.forward[a] * last.forward[a]).sum();
            assert!(
                turn > 0.99,
                "frame {n}: a turn of {} degrees",
                turn.acos().to_degrees()
            );
            last = p;
        }
    }

    #[test]
    fn the_forward_is_a_unit_vector_and_never_straight_down() {
        let f = Flight::new(
            &[
                key(0.0, 0.0, 15_000_000.0, [-1.0, 0.0, 0.0]),
                key(5.0, 0.0, 15_000_000.0, [-1.0, 0.0, 0.0]),
            ],
            settings(true, 0.0),
        )
        .unwrap();
        let p = f.pose_at(1.0, None);
        assert!((norm(p.forward) - 1.0).abs() < 1e-12);
        let up = unit(p.position);
        let tilt: f64 = (0..3).map(|a| p.forward[a] * up[a]).sum::<f64>().abs();
        assert!(tilt < MIN_TILT.cos() + 1e-9, "{tilt}");
        // The camera made of it has a heading that is the same every time.
        assert_eq!(p.camera(), f.pose_at(1.0, None).camera());
        assert!(p.camera().yaw.is_finite());
    }

    #[test]
    fn the_time_of_day_goes_through_midnight_when_the_keys_do_and_stays_in_a_day() {
        let mut a = key(0.0, 0.0, 100.0, [0.0, 0.0, 1.0]);
        let mut b = key(10.0, 1.0, 100.0, [0.0, 0.0, 1.0]);
        (a.time_of_day, b.time_of_day) = (0.9, 1.1);
        let f = Flight::new(&[a, b], settings(false, 0.0)).unwrap();
        assert!((f.pose_at(0.0, None).time_of_day - 0.9).abs() < 1e-12);
        assert!(
            f.pose_at(5.0, None).time_of_day.abs() < 1e-9
                || (f.pose_at(5.0, None).time_of_day - 1.0).abs() < 1e-9
        );
        assert!((f.pose_at(10.0, None).time_of_day - 0.1).abs() < 1e-12);
        for n in 0..=100 {
            let t = f.pose_at(f64::from(n) / 10.0, None).time_of_day;
            assert!((0.0..1.0).contains(&t), "{t}");
        }
    }

    #[test]
    fn cloud_cover_is_none_without_keys_and_inherits_the_last_key_that_gave_one() {
        assert_eq!(flight(true).pose_at(3.0, None).cover, None);
        let mut keys = [
            key(0.0, 0.0, 100.0, [0.0, 0.0, 1.0]),
            key(4.0, 1.0, 100.0, [0.0, 0.0, 1.0]),
            key(8.0, 2.0, 100.0, [0.0, 0.0, 1.0]),
        ];
        keys[0].cover = Some(0.2);
        keys[2].cover = Some(1.5);
        let f = Flight::new(&keys, settings(false, 0.0)).unwrap();
        // The middle key keeps 0.2; the last, past 1, is held to 1 when it is drawn.
        assert!((f64::from(f.pose_at(4.0, None).cover.unwrap()) - 0.2).abs() < 1e-6);
        assert_eq!(f.pose_at(8.0, None).cover, Some(1.0));
        assert!((f64::from(f.pose_at(0.0, None).cover.unwrap()) - 0.2).abs() < 1e-6);
    }

    #[test]
    fn a_ridge_between_two_low_keys_is_flown_over() {
        // Two keys 30 m up and a mountain of 3 km between them.
        let keys = [
            key(0.0, 0.0, 30.0, [0.0, 0.0, 1.0]),
            key(10.0, 0.4, 30.0, [0.0, 0.0, 1.0]),
        ];
        let ridge = |d: V3| {
            let lon = d[2].atan2(d[0]).to_degrees();
            3_000.0 * (-((lon - 0.2) / 0.05).powi(2)).exp()
        };
        let free = Flight::new(&keys, settings(false, 0.0)).unwrap();
        let held = Flight::new(&keys, settings(false, 40.0)).unwrap();
        let ground: &dyn Fn(V3) -> f64 = &ridge;
        let (mut worst_free, mut worst_held) = (f64::MAX, f64::MAX);
        for n in 0..=600 {
            let t = f64::from(n) / 60.0;
            let (a, b) = (free.pose_at(t, Some(ground)), held.pose_at(t, Some(ground)));
            let g = ridge(unit(a.position));
            worst_free = worst_free.min(height_m(&a) - g);
            worst_held = worst_held.min(height_m(&b) - ridge(unit(b.position)));
        }
        assert!(worst_free < -2_000.0, "{worst_free}");
        assert!(
            worst_held > 0.0,
            "the camera went into the ridge: {worst_held}"
        );
    }

    #[test]
    fn a_key_is_where_the_script_put_it_even_under_the_clearance() {
        // A key 2 m up on ground at 0 with 30 m of clearance is drawn at 2 m, and 3 s later is held up.
        let keys = [
            key(0.0, 0.0, 2.0, [0.0, 0.0, 1.0]),
            key(10.0, 0.4, 2.0, [0.0, 0.0, 1.0]),
        ];
        let f = Flight::new(&keys, settings(false, 30.0)).unwrap();
        let flat: &dyn Fn(V3) -> f64 = &|_| 0.0;
        for t in [0.0, 10.0] {
            let h = height_m(&f.pose_at(t, Some(flat)));
            assert!((h - 2.0).abs() < 1e-6, "{t}: {h}");
        }
        assert!(height_m(&f.pose_at(5.0, Some(flat))) > 25.0);
    }

    #[test]
    fn a_low_key_between_a_high_key_and_a_lower_hop_is_flown_to_over_the_ground_and_never_under_it()
    {
        // The valley floor of the starter path: from the range (3 km up) down to a key 2 m over the
        // ground, then on to 120 m over the ground at the river's mouth. The ground is hills.
        let ground = |d: V3| 300.0 + 250.0 * (d[2].atan2(d[0]).to_degrees() * 40.0).sin();
        let over = |lon: f64, metres: f64| {
            let d = [lon.to_radians().cos(), 0.0, lon.to_radians().sin()];
            key(0.0, lon, ground(d) + metres, [0.0, 0.0, 1.0])
        };
        let (mut a, mut b, mut c) = (over(0.0, 2_700.0), over(0.3, 2.0), over(0.6, 120.0));
        (a.at, b.at, c.at) = (0.0, 6.0, 12.0);
        let ground: &dyn Fn(V3) -> f64 = &ground;
        for ease in [true, false] {
            let f = Flight::new(&[a, b, c], settings(ease, 30.0)).unwrap();
            for n in 0..=720 {
                let t = f.frame_time(n, 60);
                let p = f.pose_at(t, Some(ground));
                let over = height_m(&p) - ground(unit(p.position));
                assert!(over > 0.0, "ease {ease}, t {t}: {over} m over the ground");
            }
            // The key is where the script put it: 2 m over the ground, and 120 m at the end.
            for (t, want) in [(6.0, 2.0), (12.0, 120.0)] {
                let p = f.pose_at(t, Some(ground));
                let over = height_m(&p) - ground(unit(p.position));
                assert!((over - want).abs() < 1e-6, "{t}: {over}");
            }
        }
    }

    #[test]
    fn two_keys_that_look_nearly_opposite_ways_are_refused_naming_them() {
        let mut a = key(0.0, 0.0, 100.0, [1.0, 0.0, 0.0]);
        let mut b = key(5.0, 0.1, 100.0, [-1.0, 0.1, 0.0]);
        let e = Flight::new(&[a, b], settings(true, 0.0)).unwrap_err();
        assert!(e.contains("keys 1 and 2") && e.contains("apart"), "{e}");
        // A turn of 120 degrees is allowed.
        b.forward = [-0.5, 0.0, 0.866];
        a.forward = [1.0, 0.0, 0.0];
        assert!(Flight::new(&[a, b], settings(true, 0.0)).is_ok());
    }

    #[test]
    fn the_times_of_the_keys_must_increase() {
        let k = key(1.0, 0.0, 10.0, [0.0, 0.0, 1.0]);
        assert!(Flight::new(&[k, k], settings(true, 0.0)).is_err());
        assert!(Flight::new(&[], settings(true, 0.0)).is_err());
    }
}
