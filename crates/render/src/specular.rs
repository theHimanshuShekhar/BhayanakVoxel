//! What the glossy reflection costs Primary, by machine (#404).
//!
//! A shining Material's GGX lobe is always shaded: the sun's highlight from the sun's visibility
//! (`shadows`), and a soft reflection from the sky table and the radiance cache. What scales with
//! the machine is the **mirror ray** of very smooth surfaces (the `specular` pass, shade.wgsl):
//! one fixed ray a pixel on the ceiling tier, none on the floor.
//!
//! The tier follows the tracing backend and the video memory, not the processor: the mirror ray is
//! GPU work alone.

/// The least video memory, in bytes, that gets the mirror ray, where the figure is known. The
/// low-end reference's 4 GiB is under it.
const MIRROR_VIDEO_MEMORY: u64 = 6 * machine::GIB;

/// What the specular lobe does on this machine.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpecularTier {
    /// Whether Primary traces the mirror ray of very smooth surfaces.
    pub mirror_rays: bool,
}

impl SpecularTier {
    /// The floor: no traced ray, every reflection reads the sky table and the radiance cache.
    /// Goldens and tests pin it when they do not want rays.
    pub const FLOOR: SpecularTier = SpecularTier { mirror_rays: false };

    /// The ceiling: a mirror ray for every very smooth pixel.
    pub const CEILING: SpecularTier = SpecularTier { mirror_rays: true };

    /// The tier for a machine. `hardware` is whether the **active backend** traces with ray
    /// queries. A video memory that is not known does not lower the tier.
    pub fn for_machine(profile: &machine::Profile, hardware: bool) -> Self {
        let small = profile
            .video_memory
            .is_some_and(|memory| memory < MIRROR_VIDEO_MEMORY);
        if hardware && profile.ray_queries && !small {
            Self::CEILING
        } else {
            Self::FLOOR
        }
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
    fn the_low_end_and_the_compute_tracer_get_the_floor() {
        assert_eq!(SpecularTier::default(), SpecularTier::FLOOR);
        for (profile, hardware) in [
            (machine::Profile::LOW_END, true),
            (big().limited_to(machine::Profile::LOW_END), true),
            (big(), false),
            (
                machine::Profile {
                    ray_queries: false,
                    ..big()
                },
                true,
            ),
            (
                machine::Profile {
                    video_memory: Some(MIRROR_VIDEO_MEMORY - 1),
                    ..big()
                },
                true,
            ),
        ] {
            assert_eq!(
                SpecularTier::for_machine(&profile, hardware),
                SpecularTier::FLOOR,
                "{profile:?}, hardware {hardware}"
            );
        }
    }

    #[test]
    fn a_hardware_backend_with_the_video_memory_gets_the_ceiling_whatever_the_processor() {
        for video_memory in [None, Some(MIRROR_VIDEO_MEMORY), Some(24 * machine::GIB)] {
            for threads in [4, 64] {
                let profile = machine::Profile {
                    video_memory,
                    threads,
                    ..big()
                };
                assert_eq!(
                    SpecularTier::for_machine(&profile, true),
                    SpecularTier::CEILING,
                    "{profile:?}"
                );
            }
        }
    }
}
