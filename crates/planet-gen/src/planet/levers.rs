//! What a weak machine gives up of its trees and a strong one gains (#534, `docs/plants.md` §9):
//! one function, [`Levers::for_profile`], from the machine to the value of every lever.
//!
//! **Every machine has the same trees**, in the same places: at level 0, which is what a character
//! walks into, climbs and stands on, the only things a lever takes away are the small Plants that
//! one walks through ([`brick_store::is_small_plant`]), and [`brick_store::Brick::fingerprint`]
//! leaves those out. Everything else here is how a brick of level 1 and up is drawn.
//!
//! **The order.** The machine's [`strength`] runs from 0 (the low-end reference) to 1. Each of the
//! five levers has its own fifth of it: the first is given up between 1.0 and 0.8, the second
//! between 0.8 and 0.6, and so on. So a later lever moves only when the ones before it are at
//! their floor.

use super::trees::CLUMP_UP_TO;
use super::{COVER_DENSITY, KELP_MEMORY, PLANT_LEVELS_FLOOR, PLANT_MAX_LEVEL, Planet};

/// The threads, the video memory and the free memory at which the levers are at their floors and
/// at their ceilings. The check at the showcase tunes these.
pub const THREADS: (usize, usize) = (4, 12);
pub const VIDEO_MEMORY: (u64, u64) = (4 * machine::GIB, 6 * machine::GIB);
pub const MEMORY: (u64, u64) = (5 * machine::GIB, 11 * machine::GIB);

/// Lever 1, simpler far trees: the first level at which a crown is drawn as one mass a limb, in
/// place of its clusters of leaves.
pub const MASS_FROM: (u8, u8) = (5, 6);
/// Lever 2, fine leaves only close: the widest Voxel, in Voxels, that shows the holes in a
/// crown's leaves (10 cm on the floor, 20 cm on the ceiling).
pub const CARVE_UP_TO: (f64, f64) = (2.0, CLUMP_UP_TO);
/// Lever 4, thinner far forests: the share of the trees drawn at level 4 and up (level 3 is half
/// way, levels 0 to 2 have them all). Giants are never thinned.
pub const FAR_FOREST: (f64, f64) = (0.7, 1.0);
/// The strong machine's gain: how many times farther its bands are than the strict rule's (the
/// client divides its LOD bias by this), from the threads and the video memory at which it
/// starts to those at which it is all there. More fine detail, and no more trees. Where the video
/// memory is not known there is none of it, so as not to run a small card out of memory: an
/// integrated or software GPU, unless `--video-memory-mib` says.
pub const DETAIL_REACH: f64 = 1.25;
pub const REACH_THREADS: (usize, usize) = (12, 16);
pub const REACH_VIDEO_MEMORY: (u64, u64) = (12 * machine::GIB, 16 * machine::GIB);

/// The value of every lever on one machine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levers {
    /// Lever 1 ([`MASS_FROM`]).
    pub mass_from: u8,
    /// Lever 2 ([`CARVE_UP_TO`]).
    pub carve_up_to: f64,
    /// Lever 3, fewer small walk-through Plants: the shares of the ground cover, grass and
    /// seagrass ([`COVER_DENSITY`]), of the curtains on trees, and of the far strands of kelp.
    pub cover_density: f64,
    pub curtain_density: f64,
    pub kelp_share: f64,
    /// Lever 4 ([`FAR_FOREST`]).
    pub far_forest: f64,
    /// Lever 5, single trees visible less far: the last level with Plant shapes
    /// ([`PLANT_LEVELS_FLOOR`] to [`PLANT_MAX_LEVEL`]); above it, the canopy's tint.
    pub plant_levels: usize,
    /// [`DETAIL_REACH`] on a strong machine, 1.0 on the others.
    pub detail_reach: f64,
}

/// Where `at` is from `from` (0) to `to` (1).
fn along(at: u64, (from, to): (u64, u64)) -> f64 {
    (at.saturating_sub(from) as f64 / (to - from) as f64).min(1.0)
}

/// How strong the machine of `profile` is for trees, from 0 to 1: the weakest of its threads, its
/// video memory and its free memory (a video memory that is unknown holds nothing back).
pub fn strength(profile: &machine::Profile) -> f64 {
    let threads = along(profile.threads as u64, (THREADS.0 as u64, THREADS.1 as u64));
    let memory = along(profile.memory, MEMORY);
    let video = profile
        .video_memory
        .map_or(1.0, |video| along(video, VIDEO_MEMORY));
    threads.min(memory).min(video)
}

impl Levers {
    /// Every Plant in full: what a Planet has until [`Planet::with_levers`] says otherwise.
    pub const FULL: Levers = Levers {
        mass_from: MASS_FROM.1,
        carve_up_to: CARVE_UP_TO.1,
        cover_density: COVER_DENSITY.1,
        curtain_density: COVER_DENSITY.1,
        kelp_share: 1.0,
        far_forest: FAR_FOREST.1,
        plant_levels: PLANT_MAX_LEVEL,
        detail_reach: 1.0,
    };

    /// The levers of the machine of `profile`.
    pub fn for_profile(profile: &machine::Profile) -> Levers {
        let strength = strength(profile);
        // How much of lever `n` (1 to 5) the machine keeps, from 0 (floor) to 1 (ceiling).
        let keeps = |n: u32| (strength * 5.0 - f64::from(5 - n)).clamp(0.0, 1.0);
        let between = |(floor, ceiling): (f64, f64), k: f64| floor + (ceiling - floor) * k;
        let small = keeps(3);
        let cover = between(COVER_DENSITY, small);
        let kelp = KELP_MEMORY.0 as f64 / KELP_MEMORY.1 as f64;
        let reach = along(
            profile.threads as u64,
            (REACH_THREADS.0 as u64, REACH_THREADS.1 as u64),
        )
        .min(
            profile
                .video_memory
                .map_or(0.0, |video| along(video, REACH_VIDEO_MEMORY)),
        );
        let levels = (PLANT_MAX_LEVEL - PLANT_LEVELS_FLOOR) as f64;
        Levers {
            mass_from: if keeps(1) >= 0.5 {
                MASS_FROM.1
            } else {
                MASS_FROM.0
            },
            carve_up_to: if keeps(2) >= 0.5 {
                CARVE_UP_TO.1
            } else {
                CARVE_UP_TO.0
            },
            cover_density: cover,
            curtain_density: cover,
            kelp_share: between((kelp, 1.0), small),
            far_forest: between(FAR_FOREST, keeps(4)),
            plant_levels: PLANT_LEVELS_FLOOR + (levels * keeps(5)).round() as usize,
            detail_reach: between((1.0, DETAIL_REACH), reach),
        }
    }
}

impl Planet {
    /// This Planet with the trees of a machine that has `levers`
    /// ([`Levers::for_profile`]).
    pub fn with_levers(mut self, levers: Levers) -> Planet {
        self.mass_from = levers.mass_from;
        self.carve_up_to = levers.carve_up_to;
        self.far_forest = levers.far_forest;
        self.with_plant_levels(levers.plant_levels)
            .with_cover_density(levers.cover_density)
            .with_curtain_density(levers.curtain_density)
            .with_kelp_share(levers.kelp_share)
    }

    /// Whether the tree with `seed` is drawn at `level` (lever 4): all of them up to level 2,
    /// a share above, the same ones on every machine with that share, and at a coarser level a
    /// subset of those at a finer one.
    pub(super) fn draws_far(&self, seed: u64, level: usize) -> bool {
        let share = match level {
            0..=2 => return true,
            3 => (1.0 + self.far_forest) / 2.0,
            _ => self.far_forest,
        };
        share >= 1.0
            || ((crate::hash(seed, [0x534, 0, 0]) >> 11) as f64) < share * (1u64 << 53) as f64
    }
}
