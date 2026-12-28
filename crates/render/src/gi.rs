//! How far Primary's bounce rays look (#406) and how many of them there are near the camera (#489),
//! by machine (ADR 0005, "Bounce light").
//!
//! A fixed reach was a fixed budget, which `AGENTS.md` ("Use the whole machine") calls a defect.
//! The reach is the number of Voxels along a bounce ray from the shaded surface: what is further
//! is not found, and the bounce reads the sky. A machine's reach comes from its
//! [`crate::cloud_cache::MachineClass`], with a floor for the low end and a ceiling for the big
//! machines. Goldens and tests pin one ([`GiReach::FLOOR`]) so that they do not move with the
//! machine they run on.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::cloud_cache::MachineClass;
use crate::cloud_control::{Controller, Rung};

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

/// How many pixels of each 2 x 2 block of traced pixels trace a bounce ray a frame where the camera
/// is near (a Voxel is two pixels or more): 1 is one for the block, 4 one for each pixel (#489). Far
/// surfaces keep the one. A machine's ceiling comes from its class; how far up it goes is what the
/// measured time of the `gi` pass leaves room for (`rays_controller`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GiRays {
    /// Pixels of a 2 x 2 block that trace, 1 to 4.
    pub per_block: u32,
}

impl GiRays {
    /// One ray a block, everywhere: the low end, goldens and tests.
    pub const FLOOR: GiRays = GiRays { per_block: 1 };

    /// One ray a pixel near the camera.
    pub const CEILING: GiRays = GiRays { per_block: 4 };

    /// `per_block` held between the floor and the ceiling.
    pub fn new(per_block: u32) -> GiRays {
        GiRays {
            per_block: per_block.clamp(Self::FLOOR.per_block, Self::CEILING.per_block),
        }
    }

    /// The most a machine and the active backend may take: [`GiRays::FLOOR`] where [`MachineClass`]
    /// says floor, else [`GiRays::CEILING`].
    pub fn for_machine(profile: &machine::Profile, hardware_backend: bool) -> GiRays {
        match MachineClass::of(profile, hardware_backend) {
            MachineClass::Floor => Self::FLOOR,
            MachineClass::Mid | MachineClass::Big => Self::CEILING,
        }
    }
}

impl Default for GiRays {
    fn default() -> Self {
        Self::FLOOR
    }
}

impl Rung for GiRays {
    // Every ray costs the same and the far pixels take none: at most the ratio of the counts.
    fn growth(&self, next: &Self) -> f64 {
        f64::from(next.per_block) / f64::from(self.per_block)
    }

    fn kind(&self) -> u32 {
        0
    }
}

/// The share of a frame at the target rate that the whole `gi` pass may take while it climbs: 4 ms at
/// 60 frames a second, so the extra rays add less than that.
pub const RAYS_SHARE: f64 = 0.24;

/// The controller of the bounce's rays up to `ceiling`: it starts at the floor and climbs while the
/// `gi` pass has room in its share of a frame, with the clouds' hysteresis
/// ([`crate::cloud_control`]).
pub(crate) fn rays_controller(ceiling: GiRays, hz: f64) -> Controller<GiRays> {
    let ladder: Vec<GiRays> = (1..=ceiling.per_block).map(GiRays::new).collect();
    let top = ladder.len() - 1;
    Controller::from_rung(ladder, top, 0, RAYS_SHARE, hz)
}

/// Rays pinned for the whole process (look-dev's `--gi-rays`): 0 is none.
static PROCESS_RAYS: AtomicU32 = AtomicU32::new(0);

/// Pins the rays for the whole process, or clears it.
pub fn set_process_gi_rays(rays: Option<GiRays>) {
    PROCESS_RAYS.store(rays.map_or(0, |r| r.per_block), Ordering::Relaxed);
}

/// The rays pinned for the process, if any.
pub(crate) fn process_gi_rays() -> Option<GiRays> {
    let per_block = PROCESS_RAYS.load(Ordering::Relaxed);
    (per_block != 0).then(|| GiRays::new(per_block))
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
    fn the_rays_are_one_on_the_low_end_and_up_to_four_above_it() {
        let low = machine::Profile::LOW_END;
        assert_eq!(GiRays::for_machine(&low, true), GiRays::FLOOR);
        assert_eq!(GiRays::for_machine(&big(), false), GiRays::FLOOR);
        assert_eq!(GiRays::for_machine(&mid(), true), GiRays::CEILING);
        assert_eq!(GiRays::for_machine(&big(), true), GiRays::CEILING);
        assert_eq!(GiRays::new(0), GiRays::FLOOR);
        assert_eq!(GiRays::new(9), GiRays::CEILING);
    }

    /// Ten seconds of 60 frames of a `gi` pass that costs `ms_a_ray` for each ray a block.
    fn run(control: &mut Controller<GiRays>, ms_a_ray: f64) -> GiRays {
        for _ in 0..600 {
            let ms = ms_a_ray * f64::from(control.tier().per_block);
            control.observe(ms, 1.0 / 60.0);
        }
        control.tier()
    }

    #[test]
    fn the_rays_climb_while_there_is_room_and_come_down_when_there_is_not() {
        let mut control = rays_controller(GiRays::CEILING, 60.0);
        assert_eq!(control.tier(), GiRays::FLOOR);
        assert_eq!(run(&mut control, 0.5), GiRays::CEILING);
        // 4 ms at 60 Hz: 3 ms a ray leaves room for one.
        assert_eq!(run(&mut control, 3.0), GiRays::FLOOR);
        // And for two, not three, of 1.4 ms.
        let mut control = rays_controller(GiRays::CEILING, 60.0);
        assert_eq!(run(&mut control, 1.4).per_block, 2);
        // The floor's ladder is the floor alone, however much room there is.
        let mut control = rays_controller(GiRays::FLOOR, 60.0);
        assert_eq!(run(&mut control, 0.01), GiRays::FLOOR);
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
