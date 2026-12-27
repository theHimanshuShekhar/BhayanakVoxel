//! How far Primary's bounce rays look, by machine (#406; ADR 0005, "Bounce light").
//!
//! A fixed reach was a fixed budget, which `AGENTS.md` ("Use the whole machine") calls a defect.
//! The reach is the number of Voxels along a bounce ray from the shaded surface: what is further
//! is not found, and the bounce reads the sky. A machine's reach comes from its
//! [`crate::cloud_cache::MachineClass`], with a floor for the low end and a ceiling for the big
//! machines. Goldens and tests pin one ([`GiReach::FLOOR`]) so that they do not move with the
//! machine they run on.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::cloud_cache::MachineClass;

/// A process-wide reach pinned before any renderer is made (the client's `--gi-reach`, #406):
/// 0 is none. A [`GiReach`] pin on a renderer or test still takes precedence over it.
static PROCESS_REACH: AtomicU32 = AtomicU32::new(0);

/// Pins the reach for the whole process, as the client's `--gi-reach` flag does, or clears it.
pub fn set_process_gi_reach(reach: Option<GiReach>) {
    PROCESS_REACH.store(reach.map_or(0, |r| r.voxels), Ordering::Relaxed);
}

/// The reach `--gi-reach` pinned for the process, if it did.
pub(crate) fn process_gi_reach() -> Option<GiReach> {
    let voxels = PROCESS_REACH.load(Ordering::Relaxed);
    (voxels != 0).then_some(GiReach { voxels })
}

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

    /// The reach for a machine and the backend that is active: the floor on the low end (the
    /// low-end profile, a profile that holds ray queries off, an adapter that has none, or the
    /// compute tracer), the middle on a machine with the hardware ray-query backend that is not
    /// big, and the ceiling on a big one with that backend, as [`MachineClass`] says it. A
    /// ray-query machine running the player's compute setting is at the floor.
    pub fn for_machine(profile: &machine::Profile, hardware_backend: bool) -> GiReach {
        match MachineClass::of(profile, hardware_backend) {
            MachineClass::Floor => Self::FLOOR,
            MachineClass::Mid => Self::MID,
            MachineClass::Big => Self::CEILING,
        }
    }

    /// The reach in Voxels as the shaders read it (`frame.gi_reach.x`).
    pub fn reach(self) -> f32 {
        self.voxels as f32
    }

    /// The reach in metres, for the report and the flag.
    pub fn metres(self) -> f64 {
        f64::from(self.voxels) / brick_store::VOXELS_PER_METRE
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
        assert!((GiReach::FLOOR.metres() - 819.2).abs() < 1e-9);
        assert!((GiReach::MID.metres() - 1638.4).abs() < 1e-9);
        assert!((GiReach::CEILING.metres() - 3276.8).abs() < 1e-9);
    }

    #[test]
    fn for_machine_gives_the_floor_the_middle_and_the_ceiling() {
        assert_eq!(
            GiReach::for_machine(&machine::Profile::LOW_END, true),
            GiReach::FLOOR
        );
        assert_eq!(GiReach::for_machine(&mid(), true), GiReach::MID);
        assert_eq!(GiReach::for_machine(&big(), true), GiReach::CEILING);
        // The compute tracer, no ray queries in the profile, or fewer resources: the floor,
        // whatever the threads and memory.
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
