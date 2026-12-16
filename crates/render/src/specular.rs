//! How much of the glossy reflection Primary traces, by machine (#404).
//!
//! A Material's GGX specular lobe is always shaded: its direct sun highlight is analytic from the
//! sun's visibility (`shadows`), and its rough reflection reads the sky table and the radiance
//! cache. What scales with the machine is the **traced reflection ray** for smooth Materials: at
//! the ceiling it is cast for roughness up to [`SpecularTier::CEILING`] at every pixel, on a mid
//! machine for a narrower range at a quarter of the pixels, and at the floor it is not cast at all
//! (the sky table and the cache stand in, as they do for water's mirror at its floor tier).
//!
//! The tier follows the clouds' [`crate::cloud_cache::MachineClass`]: the low-end profile, a
//! profile with ray queries held off, or an adapter without them is the floor; a bigger machine
//! with ray queries gets the ceiling.

/// What the specular lobe does on this machine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpecularTier {
    /// The greatest roughness (0 to 1) that gets a traced reflection ray; 0 casts none.
    pub traced_roughness: f32,
    /// The pixels between traced reflection rays along each axis: 1 traces every pixel, 2 one in
    /// four, and so on. The other pixels of a block reuse its traced result.
    pub ray_block: u32,
}

impl SpecularTier {
    /// The floor: no traced reflection rays, all glossy reflections read the sky table and the
    /// radiance cache. Goldens and tests pin it when they do not want rays.
    pub const FLOOR: SpecularTier = SpecularTier {
        traced_roughness: 0.0,
        ray_block: 2,
    };

    /// A middle machine with ray queries: only the smoother half of the range gets a traced ray,
    /// at one pixel of each 2 x 2 block.
    pub const MID: SpecularTier = SpecularTier {
        traced_roughness: 0.3,
        ray_block: 2,
    };

    /// The ceiling: roughness up to 0.5 traced at every pixel.
    pub const CEILING: SpecularTier = SpecularTier {
        traced_roughness: 0.5,
        ray_block: 1,
    };

    /// The tier for a machine, from [`crate::cloud_cache::MachineClass::of`] as the clouds' and
    /// water's tiers are. `adapter_ray_queries` is whether the **adapter** has ray queries; the
    /// profile's `ray_queries` only says whether they are allowed.
    pub fn for_machine(profile: &machine::Profile, adapter_ray_queries: bool) -> Self {
        match crate::cloud_cache::MachineClass::of(profile, adapter_ray_queries) {
            crate::cloud_cache::MachineClass::Floor => Self::FLOOR,
            crate::cloud_cache::MachineClass::Mid => Self::MID,
            crate::cloud_cache::MachineClass::Big => Self::CEILING,
        }
    }

    /// Whether this tier casts any reflection ray at all.
    pub fn traces(self) -> bool {
        self.traced_roughness > 0.0 && self.ray_block > 0
    }
}

impl Default for SpecularTier {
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

    fn mid() -> machine::Profile {
        machine::Profile {
            threads: 8,
            memory: 16 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        }
    }

    #[test]
    fn the_floor_traces_no_rays_and_the_ceiling_traces_the_smooth_half_at_every_pixel() {
        assert_eq!(SpecularTier::default(), SpecularTier::FLOOR);
        assert!(!SpecularTier::FLOOR.traces());
        const {
            assert!(SpecularTier::CEILING.traced_roughness > 0.0);
            assert!(SpecularTier::FLOOR.traced_roughness == 0.0);
            assert!(SpecularTier::CEILING.ray_block == 1);
        }
    }

    #[test]
    fn the_tier_follows_the_machine_class_like_the_clouds_and_water() {
        assert_eq!(
            SpecularTier::for_machine(&machine::Profile::LOW_END, true),
            SpecularTier::FLOOR
        );
        assert_eq!(
            SpecularTier::for_machine(&big().limited_to(machine::Profile::LOW_END), true),
            SpecularTier::FLOOR
        );
        assert_eq!(
            SpecularTier::for_machine(
                &machine::Profile {
                    ray_queries: false,
                    ..big()
                },
                true
            ),
            SpecularTier::FLOOR
        );
        assert_eq!(
            SpecularTier::for_machine(&big(), false),
            SpecularTier::FLOOR
        );
        assert_eq!(SpecularTier::for_machine(&mid(), true), SpecularTier::MID);
        assert_eq!(
            SpecularTier::for_machine(&big(), true),
            SpecularTier::CEILING
        );
        // The floor and ceiling follow the clouds' class at both ends.
        for (profile, rq) in [
            (&machine::Profile::LOW_END, true),
            (&big(), false),
            (&big(), true),
        ] {
            assert_eq!(
                SpecularTier::for_machine(profile, rq) == SpecularTier::CEILING,
                crate::CloudTier::for_machine(profile, rq) == crate::CloudTier::CEILING
            );
        }
    }
}
