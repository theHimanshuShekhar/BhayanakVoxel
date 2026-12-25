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
/// (`daylight::SHORTEST_DAY_SECONDS` at 60 frames a second) stays under it in twilight, where the
/// light changes fastest.
pub const LIGHT_JUMP_STOPS: f32 = 2.0;

/// The light of the last frame of Primary.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct LightWatch {
    /// The sun's direction, and the EV100 of a look that has an atmosphere.
    last: Option<([f32; 3], Option<f32>)>,
}

impl LightWatch {
    /// Takes the light of this frame, and says whether it jumped from the last one's: the sun went
    /// further than [`JUMP_ANGLE`], or the light changed by more than [`LIGHT_JUMP_STOPS`]. The
    /// first frame has nothing to jump from.
    pub(crate) fn step(&mut self, sun: [f32; 3], ev100: Option<f32>) -> bool {
        let last = self.last.replace((sun, ev100));
        last.is_some_and(|(last_sun, last_ev100)| {
            angle_between(last_sun, sun) > JUMP_ANGLE
                || last_ev100
                    .zip(ev100)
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

    #[test]
    fn the_sun_jumps_just_past_the_angle_and_not_just_under_it() {
        for (angle, jumps) in [(JUMP_ANGLE * 0.99, false), (JUMP_ANGLE * 1.01, true)] {
            let mut watch = LightWatch::default();
            assert!(!watch.step(sun(0.3), Some(12.0)), "the first frame");
            assert_eq!(watch.step(sun(0.3 + angle), Some(12.0)), jumps, "{angle}");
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
                assert!(!watch.step(sun(0.3), Some(8.0)), "the first frame");
                assert_eq!(
                    watch.step(sun(0.3), Some(8.0 + sign * change)),
                    jumps,
                    "{change} {sign}"
                );
            }
        }
    }

    #[test]
    fn a_jump_is_from_the_frame_before_and_a_look_with_no_light_has_the_sun_alone() {
        let mut watch = LightWatch::default();
        assert!(!watch.step(sun(0.0), None));
        // Many small steps that add up to more than a jump are a drift.
        for i in 1..10 {
            assert!(!watch.step(sun(JUMP_ANGLE * 0.9 * i as f32), None), "{i}");
        }
        assert!(watch.step(sun(0.0), None));
        assert!(!watch.step(sun(0.0), Some(3.0)), "no light to compare with");
    }
}
