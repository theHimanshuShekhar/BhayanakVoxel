//! A jump of the light (#509): the sun or the light of the open air moved further in one frame
//! than normal play moves them. What was gathered under the old light is then dropped, not followed:
//! see [`crate::Tracer::light_drops`].

use crate::daylight::{JUMP_ANGLE, angle_between};

/// The change of the light of the open air in one frame, in stops of the Camera exposure's EV100
/// (the light on level ground, the Moon and the night's floor in it), past which the old light is
/// dropped: the new one is more than 4 times it, or less than a quarter.
///
/// Under it the radiance cache's fast forgetting of a set sun (a weight of 4 for 30 frames) leaves
/// at most `3 * 0.8^30`, 0.4% of the new light, of the old. Over it what is left grows with the
/// ratio, and noon to midnight is a ratio of many thousands. The fastest day the clock has
/// (`daylight::SHORTEST_DAY_SECONDS` at 60 frames a second) stays under it in twilight, **with
/// the twilight's fade left out**: the fade alone (`night::twilight`, 16 stops over 12° of sun)
/// moves the light by up to 2.8 stops in one such frame. So a clock that runs is measured
/// without it, and a clock that was set is measured by the whole light.
pub const LIGHT_JUMP_STOPS: f32 = 2.0;

/// The light of the last frame of Primary.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LightWatch {
    last: Option<Light>,
}

/// The light of one frame, as the watch compares it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Light {
    /// The sun's direction.
    pub sun: [f32; 3],
    /// The EV100 of a look that has an atmosphere.
    pub ev100: Option<f32>,
    /// [`Light::ev100`] as it would be with no twilight fade: the same by day.
    pub unfaded_ev100: Option<f32>,
}

impl LightWatch {
    /// Takes the light of this frame, and says whether it jumped from the last one's: the sun went
    /// further than [`JUMP_ANGLE`], or the light changed by more than [`LIGHT_JUMP_STOPS`]. The
    /// change is that of the whole light where the clock was set (`clock_set`), and of the light
    /// without the twilight's fade where it was not: a fast clock's fade is no jump. The first
    /// frame has nothing to jump from.
    pub(crate) fn step(&mut self, light: Light, clock_set: bool) -> bool {
        let last = self.last.replace(light);
        let measured = |l: Light| if clock_set { l.ev100 } else { l.unfaded_ev100 };
        last.is_some_and(|last| {
            angle_between(last.sun, light.sun) > JUMP_ANGLE
                || measured(last)
                    .zip(measured(light))
                    .is_some_and(|(a, b)| (a - b).abs() > LIGHT_JUMP_STOPS)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sun(angle: f32) -> [f32; 3] {
        [angle.cos(), angle.sin(), 0.0]
    }

    /// A light outside the twilight's fade.
    fn light(sun: [f32; 3], ev100: Option<f32>) -> Light {
        Light {
            sun,
            ev100,
            unfaded_ev100: ev100,
        }
    }

    #[test]
    fn the_sun_jumps_just_past_the_angle_and_not_just_under_it() {
        for (angle, jumps) in [(JUMP_ANGLE * 0.99, false), (JUMP_ANGLE * 1.01, true)] {
            let mut watch = LightWatch::default();
            assert!(
                !watch.step(light(sun(0.3), Some(12.0)), false),
                "the first frame"
            );
            let next = light(sun(0.3 + angle), Some(12.0));
            assert_eq!(watch.step(next, false), jumps, "{angle}");
        }
    }

    #[test]
    fn the_light_jumps_just_past_the_stops_and_not_just_under_them() {
        for (change, jumps) in [
            (LIGHT_JUMP_STOPS - 0.01, false),
            (LIGHT_JUMP_STOPS + 0.01, true),
        ] {
            for sign in [-1.0, 1.0] {
                let mut watch = LightWatch::default();
                assert!(
                    !watch.step(light(sun(0.3), Some(8.0)), false),
                    "the first frame"
                );
                let next = light(sun(0.3), Some(8.0 + sign * change));
                assert_eq!(watch.step(next, false), jumps, "{change} {sign}");
            }
        }
    }

    #[test]
    fn a_jump_is_from_the_frame_before_and_a_look_with_no_light_has_the_sun_alone() {
        let mut watch = LightWatch::default();
        assert!(!watch.step(light(sun(0.0), None), false));
        // Many small steps that add up to more than a jump are a drift.
        for i in 1..10 {
            let next = light(sun(JUMP_ANGLE * 0.9 * i as f32), None);
            assert!(!watch.step(next, false), "{i}");
        }
        assert!(watch.step(light(sun(0.0), None), false));
        assert!(
            !watch.step(light(sun(0.0), Some(3.0)), false),
            "no light to compare with"
        );
    }

    #[test]
    fn the_twilights_fade_is_a_jump_only_where_the_clock_was_set() {
        let dusk = |ev100: f32, unfaded: f32| Light {
            sun: sun(0.3),
            ev100: Some(ev100),
            unfaded_ev100: Some(unfaded),
        };
        for (clock_set, jumps) in [(false, false), (true, true)] {
            let mut watch = LightWatch::default();
            assert!(!watch.step(dusk(9.0, 9.0), clock_set), "the first frame");
            // 3 stops of fade, and hardly any of the light under it.
            assert_eq!(watch.step(dusk(6.0, 8.9), clock_set), jumps);
        }
        // A change of the light under the fade is a jump of a running clock's too.
        let mut watch = LightWatch::default();
        assert!(!watch.step(dusk(6.0, 9.0), false));
        assert!(watch.step(dusk(6.0, 9.0 - 1.01 * LIGHT_JUMP_STOPS), false));
    }
}
