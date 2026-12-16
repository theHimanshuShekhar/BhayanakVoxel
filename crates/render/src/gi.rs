//! How far Primary's bounce rays look, by machine (#406; ADR 0005, "Bounce light").
//!
//! A fixed reach was a fixed budget, which `AGENTS.md` ("Use the whole machine") calls a defect.
//! The reach is the number of Voxels along a bounce ray from the shaded surface: what is further
//! is not found, and the bounce reads the sky. A machine's reach comes from its
//! [`crate::cloud_cache::MachineClass`], with a floor for the low end and a ceiling for the big
//! machines. Goldens and tests pin one ([`GiReach::FLOOR`]) so that they do not move with the
//! machine they run on.

use crate::cloud_cache::MachineClass;

/// How far Primary's bounce rays look, in Voxels (20 to a metre).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GiReach {
    /// The reach along a bounce ray, in Voxels.
    pub voxels: u32,
}

impl GiReach {
    /// The floor: 16 384 Voxels (820 m), what the low end's compute tracer and a machine without
    /// ray queries keep.
    pub const FLOOR: GiReach = GiReach { voxels: 16384 };

    /// The middle: 32 768 Voxels (1.6 km).
    pub const MID: GiReach = GiReach { voxels: 32768 };

    /// The ceiling: 65 536 Voxels (3.3 km), what a big machine with ray queries looks.
    pub const CEILING: GiReach = GiReach { voxels: 65536 };

    /// The reach for a machine: the floor on the low end (the low-end profile, a profile that
    /// holds ray queries off, or an adapter that has none), the middle on a machine that is not
    /// big, and the ceiling on a big one, as [`MachineClass`] says it.
    pub fn for_machine(profile: &machine::Profile, adapter_ray_queries: bool) -> GiReach {
        match MachineClass::of(profile, adapter_ray_queries) {
            MachineClass::Floor => Self::FLOOR,
            MachineClass::Mid => Self::MID,
            MachineClass::Big => Self::CEILING,
        }
    }

    /// The reach in Voxels as the shaders read it (`frame.gi_reach.x`).
    pub fn reach(self) -> f32 {
        self.voxels as f32
    }
}

impl Default for GiReach {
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
    fn the_floor_is_the_old_reach_and_the_ceiling_is_longer() {
        assert_eq!(GiReach::FLOOR.voxels, 16384);
        assert_eq!(GiReach::MID.voxels, 32768);
        assert_eq!(GiReach::CEILING.voxels, 65536);
        assert_eq!(GiReach::default(), GiReach::FLOOR);
        assert!(GiReach::FLOOR.reach() < GiReach::MID.reach());
        assert!(GiReach::MID.reach() < GiReach::CEILING.reach());
    }

    #[test]
    fn for_machine_gives_the_floor_the_middle_and_the_ceiling() {
        assert_eq!(
            GiReach::for_machine(&machine::Profile::LOW_END, true),
            GiReach::FLOOR
        );
        assert_eq!(GiReach::for_machine(&mid(), true), GiReach::MID);
        assert_eq!(GiReach::for_machine(&big(), true), GiReach::CEILING);
        // No ray queries on the adapter, or in the profile: the floor, whatever the threads.
        assert_eq!(GiReach::for_machine(&big(), false), GiReach::FLOOR);
        assert_eq!(
            GiReach::for_machine(
                &machine::Profile {
                    ray_queries: false,
                    ..big()
                },
                true
            ),
            GiReach::FLOOR
        );
        assert_eq!(
            GiReach::for_machine(&big().limited_to(machine::Profile::LOW_END), true),
            GiReach::FLOOR
        );
    }
}
