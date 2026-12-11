//! How much the water does, by machine (`docs/water.md`, "Scaling"; ADR 0014).
//!
//! A [`WaterTier`] holds the choices that scale with the machine, as [`crate::CloudTier`] does,
//! with a floor and a ceiling and none between them. Ticket 3a has one knob: the see-through
//! depth D, which is also how far under the surface of the water the bed is made and drawn.
//! Ticket 2 extends it with the wave layers and the reflection mode, and ticket 3b reads the
//! reflection mode for its traced ray.
//!
//! What is drawn depends on the tier (the bed to D is made and drawn, the rest of the deep sea is
//! not), so every run that is hashed pins one: the stepped streaming run, its hash, the selection
//! tests and the goldens.

/// What the water does on this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaterTier {
    /// The see-through depth D, in metres: the bed within this far under the surface of the sea, a
    /// lake or a river is made and drawn, and the straight-on ray of the water reads no deeper.
    pub depth_m: u32,
}

impl WaterTier {
    /// The floor (`docs/water.md`, "Scaling"): 2 m. Goldens and tests pin it unless they are about
    /// the ceiling.
    pub const FLOOR: WaterTier = WaterTier { depth_m: 2 };

    /// The most: 8 m, on the 4090.
    pub const CEILING: WaterTier = WaterTier { depth_m: 8 };

    /// The tier for a machine: the floor on the low end, and the ceiling elsewhere, as
    /// [`crate::CloudTier::for_machine`] says it (the low-end profile, a profile that holds ray
    /// queries off, or an adapter that has none are the floor).
    pub fn for_machine(profile: &machine::Profile, adapter_ray_queries: bool) -> WaterTier {
        if profile.is_low_end() || !profile.ray_queries || !adapter_ray_queries {
            Self::FLOOR
        } else {
            Self::CEILING
        }
    }

    /// D in metres, as a number for the generator (`Planet::with_water_reach`).
    pub fn depth(&self) -> f64 {
        f64::from(self.depth_m)
    }
}

impl Default for WaterTier {
    fn default() -> Self {
        Self::FLOOR
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn big() -> machine::Profile {
        machine::Profile {
            threads: 16,
            memory: 32 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        }
    }

    #[test]
    fn the_floor_is_2_m_and_the_ceiling_8_m() {
        assert_eq!(WaterTier::FLOOR.depth_m, 2);
        assert_eq!(WaterTier::CEILING.depth_m, 8);
        assert_eq!(WaterTier::default(), WaterTier::FLOOR);
        assert_eq!(WaterTier::FLOOR.depth(), 2.0);
        assert_eq!(WaterTier::CEILING.depth(), 8.0);
    }

    #[test]
    fn the_low_end_and_a_machine_without_ray_queries_are_at_the_floor() {
        assert_eq!(
            WaterTier::for_machine(&machine::Profile::LOW_END, true),
            WaterTier::FLOOR
        );
        assert_eq!(
            WaterTier::for_machine(&big().limited_to(machine::Profile::LOW_END), true),
            WaterTier::FLOOR
        );
        assert_eq!(
            WaterTier::for_machine(
                &machine::Profile {
                    ray_queries: false,
                    ..big()
                },
                true
            ),
            WaterTier::FLOOR
        );
        assert_eq!(WaterTier::for_machine(&big(), false), WaterTier::FLOOR);
    }

    #[test]
    fn a_big_machine_with_ray_queries_is_at_the_ceiling() {
        assert_eq!(WaterTier::for_machine(&big(), true), WaterTier::CEILING);
    }

    #[test]
    fn the_tier_follows_the_clouds_tier_at_both_ends() {
        use crate::CloudTier;
        for (profile, rq) in [
            (machine::Profile::LOW_END, true),
            (big(), false),
            (big(), true),
        ] {
            assert_eq!(
                WaterTier::for_machine(&profile, rq) == WaterTier::CEILING,
                CloudTier::for_machine(&profile, rq) == CloudTier::CEILING
            );
        }
    }
}
