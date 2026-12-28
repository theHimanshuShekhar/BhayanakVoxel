//! The water side table's entry (`docs/water.md` "The water data", ADR 0014): what the generator
//! knows about the water of one brick that no Voxel says: which way it flows, how rough it is,
//! whether it falls. A look only: nothing here changes a Voxel, and nothing is saved.
//!
//! An entry is 4 bytes, and is one word of the brick's record in the scene (see
//! `render::scene`), which [`WaterEntry::pack`] and [`WaterEntry::unpack`] make and read. The
//! WGSL accessor (`water_entry` in `trace.wgsl`) reads the same word.
//!
//! **The flow's frame** is the brick's own, and is in the entry, so that a hit needs nothing but
//! the entry to turn it into a vector. The flow is a velocity on the plane that is tangent to the
//! Planet where the brick is. Its up is the vector from the Planet's centre to the brick's middle,
//! and `a`, the axis along which that vector is longest, is kept in the flags with its sign
//! ([`WaterEntry::frame`]). The two bytes are the velocity's components along the other two axes
//! `b = (a + 1) % 3` and `c = (a + 2) % 3`, in steps of [`FLOW_STEP`] metres a second; the
//! component along `a` follows from the velocity being tangent (`v · up = 0`), and `up[a]` is the
//! largest of up's, so dividing by it is safe ([`WaterEntry::velocity`]). There is no pole to
//! trip on: every direction has a longest axis.

use crate::brick::Material;
use crate::coord::{BRICK_SIZE, BrickCoord, VOXELS_PER_METRE};

/// The Material of water (`materials.toml`, 27): a brick of it alone is clear water to the
/// store's readers (ADR 0014, ticket 3a).
pub const WATER_MATERIAL: Material = Material(27);

/// The Material of seagrass (`materials.toml`, 83), a sea Plant (#531).
pub const SEAGRASS_MATERIAL: Material = Material(83);

/// The Materials of kelp (`materials.toml`, 210 and 211), a sea Plant (#532): its stipe and its
/// blades.
pub const KELP_MATERIAL: Material = Material(210);
pub const KELP_BLADE_MATERIAL: Material = Material(211);
/// The Material of the sea's surface over a kelp bed too far to have its strands (212): water
/// with the bed's colour.
pub const KELP_WATER_MATERIAL: Material = Material(212);

/// The Material of a mangrove's roots and trunk where they stand in water (#533): above it they
/// are wood.
pub const MANGROVE_ROOT_MATERIAL: Material = Material(241);

/// Whether a Voxel of `material` is a sea Plant's shape: what a coarse level of the pyramid folds
/// into water (`lod::fold_sea_plants`), which the far kelp's water is not.
pub const fn is_sea_plant_shape(material: Material) -> bool {
    matches!(material.0, 83 | 210 | 211 | 241)
}

/// Whether a Voxel of `material` stands in water (#531): a sea Plant, which is its own Material
/// and is also water. The Materials `materials.toml` marks `waterlogged`, named here because the
/// store is below the table of Materials (a test there keeps the two in step).
pub const fn is_waterlogged(material: Material) -> bool {
    is_sea_plant_shape(material) || material.0 == KELP_WATER_MATERIAL.0
}

/// Whether a Voxel of `material` is water, or stands in water: what can be seen through, swum
/// through and looks like the sea from above.
pub const fn is_wet(material: Material) -> bool {
    material.0 == WATER_MATERIAL.0 || is_waterlogged(material)
}

/// Metres a second that one step of a flow byte is: a byte goes to 7.9 m/s either way.
pub const FLOW_STEP: f32 = 1.0 / 16.0;

/// How far from sea level, in metres, a water face with no entry is still the sea (`docs/water.md`,
/// "Which bricks have an entry": about a metre).
pub const SEA_BAND_M: f64 = 1.0;

/// The fastest a flow goes, in metres a second (the generator clamps to it): a flood is not the
/// look.
pub const FLOW_MAX: f64 = 6.0;

/// One brick's water entry. Four bytes in the scene.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct WaterEntry {
    /// The velocity's components along axes `b` and `c` of the brick's frame, in [`FLOW_STEP`]s
    /// of a metre a second. 0 on a lake.
    pub flow: [i8; 2],
    /// How much of the open sea's waves the water has, from 0 (a pond) to 255 (the open sea).
    pub calm: u8,
    /// [`WaterEntry::FALL`], [`WaterEntry::RIVER`] and the frame, in bits 2 to 4.
    pub flags: u8,
}

impl WaterEntry {
    /// The brick holds a drop's face or a curtain.
    pub const FALL: u8 = 1;
    /// The water is a river's (else a lake's).
    pub const RIVER: u8 = 2;
    /// Where the frame's axis is in the flags (two bits), and its sign (one bit, set when the
    /// brick's up has a negative component along it).
    const AXIS_SHIFT: u32 = 2;
    const NEGATIVE: u8 = 1 << 4;
    /// The flags the entry may have: the rest are reserved, and 0.
    const KNOWN: u8 = 0x1f;

    /// An entry for the brick whose middle is at `up` (any vector away from the centre: only its
    /// largest axis and sign matter) with `flags` (of [`Self::FALL`] and [`Self::RIVER`]).
    pub fn new(up: [f64; 3], flow: [i8; 2], calm: u8, flags: u8) -> WaterEntry {
        let a = Self::axis_of(up);
        let frame = (a as u8) << Self::AXIS_SHIFT | if up[a] < 0.0 { Self::NEGATIVE } else { 0 };
        WaterEntry {
            flow,
            calm,
            flags: flags & (Self::FALL | Self::RIVER) | frame,
        }
    }

    /// The axis along which `up` is longest: the first of equals.
    pub fn axis_of(up: [f64; 3]) -> usize {
        let m = up.map(f64::abs);
        if m[0] >= m[1] && m[0] >= m[2] {
            0
        } else if m[1] >= m[2] {
            1
        } else {
            2
        }
    }

    /// What the sea reads as: no flow, as rough as the open sea (calm 255). The sea has no entries.
    pub const SEA: WaterEntry = WaterEntry {
        flow: [0, 0],
        calm: 255,
        flags: 0,
    };
    /// What water with no entry that is not the sea reads as: no flow, no waves. An Edit's water.
    pub const STILL: WaterEntry = WaterEntry {
        flow: [0, 0],
        calm: 0,
        flags: 0,
    };

    /// The entry that a water face reads, given what the brick has (`entry`) and how high the
    /// face is over sea level (`metres_over_sea`): the brick's own if it has one; else the sea's
    /// ([`Self::SEA`]) within [`SEA_BAND_M`] of sea level either way, and still water
    /// ([`Self::STILL`]) elsewhere. The WGSL `water_read` in `trace.wgsl` does the same on words.
    /// Nothing reads it until ticket 2: it changes no pixel.
    pub fn read(entry: Option<WaterEntry>, metres_over_sea: f64) -> WaterEntry {
        entry.unwrap_or(if metres_over_sea.abs() <= SEA_BAND_M {
            Self::SEA
        } else {
            Self::STILL
        })
    }

    pub fn is_fall(&self) -> bool {
        self.flags & Self::FALL != 0
    }

    pub fn is_river(&self) -> bool {
        self.flags & Self::RIVER != 0
    }

    /// The frame: the axis `a` that `up` is longest along, and whether `up[a]` is negative.
    pub fn frame(&self) -> (usize, bool) {
        (
            usize::from(self.flags >> Self::AXIS_SHIFT & 3).min(2),
            self.flags & Self::NEGATIVE != 0,
        )
    }

    /// The flow as a velocity in the Planet's frame, in metres a second, at the brick whose up is
    /// `up` (which must be the vector the entry was made for, or one with the same longest axis
    /// and sign).
    pub fn velocity(&self, up: [f64; 3]) -> [f64; 3] {
        let (a, _) = self.frame();
        let (b, c) = ((a + 1) % 3, (a + 2) % 3);
        let step = f64::from(FLOW_STEP);
        let (vb, vc) = (
            f64::from(self.flow[0]) * step,
            f64::from(self.flow[1]) * step,
        );
        let mut v = [0.0; 3];
        v[b] = vb;
        v[c] = vc;
        v[a] = -(vb * up[b] + vc * up[c]) / up[a];
        v
    }

    /// The four bytes as the word the scene keeps: flow x, flow y, calm and flags, from the
    /// lowest byte.
    pub fn pack(&self) -> u32 {
        u32::from(self.flow[0] as u8)
            | u32::from(self.flow[1] as u8) << 8
            | u32::from(self.calm) << 16
            | u32::from(self.flags) << 24
    }

    /// The entry that [`Self::pack`] made `word` from. The reserved flags read as 0.
    pub fn unpack(word: u32) -> WaterEntry {
        WaterEntry {
            flow: [word as u8 as i8, (word >> 8) as u8 as i8],
            calm: (word >> 16) as u8,
            flags: (word >> 24) as u8 & Self::KNOWN,
        }
    }
}

/// The most falls' feet the client hands the cloud pass on the low end (`docs/water.md`,
/// "Falls"): a few, nearest first.
pub const FALLS_FLOOR: usize = 8;

/// The most falls' feet the client hands the cloud pass on a bigger machine: the ceiling of the
/// falls' list.
pub const FALLS_CEILING: usize = 24;

/// The most feet the cloud pass's uniform holds: the ceiling of the falls' list (`MAX_FALLS` in
/// `clouds.wgsl`).
pub const MAX_FALLS: usize = FALLS_CEILING;

/// One foot, and so one puff of mist, to this many metres of a fall's width or of a cascade's run:
/// a curtain is many bricks, and only its lowest ones are feet.
pub const FALL_FOOT_SPACING_M: f64 = 10.0;

/// How far above a foot, in metres, a fall brick within [`FALL_FOOT_SPACING_M`] of it is still the
/// same fall's.
pub const FALL_FOOT_RISE_M: f64 = 48.0;

/// How near the camera, in metres, a fall brick's foot is for the client to gather it: a fall
/// further off is not in the list, so the cloud pass does not run under a clear sky for it.
pub const FALLS_NEAR_M: f64 = 256.0;

/// The mist at the foot of a resident fall brick: how far it spreads across (the standard
/// deviation) and how high it stands (the scale of its fall-off), in metres.
pub const MIST_SIZE: [f32; 2] = [2.8, 2.5];

/// The least a fall drops, in metres, for the generator to list it as a great one, whose spray is
/// seen from far off.
pub const GREAT_FALL_DROP_M: f64 = 12.0;

/// How near the camera, in metres, a great fall's foot is for the client to gather it: further on a
/// bigger machine than on the low end.
pub fn great_falls_near_m(profile: &machine::Profile) -> f64 {
    if profile.is_low_end() { 512.0 } else { 1536.0 }
}

/// The foot of a great fall at `at` (in Voxels, the Planet's frame) that drops `drop_m` metres
/// from a river `width_m` metres wide: its mist is as wide and as high as those make it.
pub fn great_fall_foot(at: [f64; 3], drop_m: f64, width_m: f64) -> FallFoot {
    let size = [
        (0.7 * width_m).clamp(f64::from(MIST_SIZE[0]), 14.0) as f32,
        (0.12 * drop_m).clamp(f64::from(MIST_SIZE[1]), 16.0) as f32,
    ];
    let coord = BrickCoord(at.map(|v| (v / f64::from(BRICK_SIZE)).floor() as i32));
    FallFoot { at, coord, size }
}

/// How many feet the falls' list holds on `profile`: the floor on the low-end profile, the ceiling
/// on a bigger machine.
pub fn falls_limit(profile: &machine::Profile) -> usize {
    if profile.is_low_end() {
        FALLS_FLOOR
    } else {
        FALLS_CEILING
    }
}

/// The foot of one resident fall brick: the bottom centre of the brick (its middle, moved down
/// the Planet's radial direction to the lowest point of the brick's box), in Voxels in the
/// Planet's frame, and the brick's coordinate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FallFoot {
    /// The foot in the Planet's frame, in Voxels.
    pub at: [f64; 3],
    /// The fall brick's coordinate (for a great fall, the brick that holds its foot).
    pub coord: BrickCoord,
    /// The mist's spread across and height, in metres ([`MIST_SIZE`], or a great fall's).
    pub size: [f32; 2],
}

/// The foot of a brick at `coord` of `level` (the bricks the client gathers are level 0's).
fn foot_of(coord: BrickCoord, level: usize) -> [f64; 3] {
    let size = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    let centre: [f64; 3] = std::array::from_fn(|a| (f64::from(coord.0[a]) + 0.5) * size);
    let r = (centre[0] * centre[0] + centre[1] * centre[1] + centre[2] * centre[2]).sqrt();
    if r <= 0.0 {
        return centre;
    }
    let up: [f64; 3] = centre.map(|c| c / r);
    // The box's lowest point along the radial up is half a side's L1 norm below the middle.
    let l1 = up.iter().map(|u| u.abs()).sum::<f64>();
    let low = (r - 0.5 * size * l1).max(0.0);
    up.map(|u| u * low)
}

/// The feet of the falls that the fall bricks `coords` (level 0) are: taken from the lowest up,
/// a brick is a foot unless one already taken is within [`FALL_FOOT_SPACING_M`] of it across and
/// no more than [`FALL_FOOT_RISE_M`] below it. Any order of `coords` gives the same feet.
pub fn fall_clusters(coords: impl IntoIterator<Item = BrickCoord>) -> Vec<FallFoot> {
    let across = FALL_FOOT_SPACING_M * VOXELS_PER_METRE;
    let rise = FALL_FOOT_RISE_M * VOXELS_PER_METRE;
    let radius = |p: [f64; 3]| (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
    let mut bricks: Vec<(f64, FallFoot)> = coords
        .into_iter()
        .map(|coord| {
            let at = foot_of(coord, 0);
            (
                radius(at),
                FallFoot {
                    at,
                    coord,
                    size: MIST_SIZE,
                },
            )
        })
        .collect();
    bricks.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| a.1.coord.0.cmp(&b.1.coord.0))
    });
    // A grid of cells as wide as the longest reach, so only the neighbouring cells can hold a foot
    // that takes a brick in.
    let reach = (across * across + rise * rise).sqrt();
    let cell = |p: [f64; 3]| p.map(|v| (v / reach).floor() as i64);
    let mut cells: std::collections::HashMap<[i64; 3], Vec<usize>> = Default::default();
    let mut feet: Vec<FallFoot> = Vec::new();
    for (r, brick) in bricks {
        let here = cell(brick.at);
        let taken = (0..27).any(|k| {
            let beside = [
                here[0] + k % 3 - 1,
                here[1] + (k / 3) % 3 - 1,
                here[2] + k / 9 - 1,
            ];
            cells.get(&beside).is_some_and(|held| {
                held.iter().any(|&i| {
                    let foot = feet[i].at;
                    let under = radius(foot);
                    if under <= 0.0 {
                        return false;
                    }
                    let d: [f64; 3] = std::array::from_fn(|a| brick.at[a] - foot[a]);
                    let up = foot.map(|v| v / under);
                    let along = d[0] * up[0] + d[1] * up[1] + d[2] * up[2];
                    let aside = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2] - along * along).max(0.0);
                    aside < across * across && r - under <= rise
                })
            })
        });
        if !taken {
            cells.entry(here).or_default().push(feet.len());
            feet.push(brick);
        }
    }
    feet
}

/// The feet of the falls near `camera` (in Voxels, the Planet's frame), nearest first with ties
/// broken by the brick's coordinate, held to the profile's limit: the list the client hands the
/// cloud pass. `feet` are [`fall_clusters`]', within [`FALLS_NEAR_M`]; `great` are the
/// generator's great falls ([`great_fall_foot`]), within [`great_falls_near_m`]. A resident
/// brick's foot inside a listed great fall's mist is left to it.
pub fn nearest_fall_feet(
    camera: [f64; 3],
    feet: &[FallFoot],
    great: &[FallFoot],
    profile: &machine::Profile,
) -> Vec<FallFoot> {
    let dist2 =
        |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum::<f64>();
    let within = |foot: &FallFoot, m: f64| {
        dist2(foot.at, camera) <= (m * VOXELS_PER_METRE) * (m * VOXELS_PER_METRE)
    };
    let far = great_falls_near_m(profile);
    let great: Vec<FallFoot> = great.iter().copied().filter(|g| within(g, far)).collect();
    let covered = |foot: &FallFoot| {
        great.iter().any(|g| {
            let r = 2.0 * f64::from(g.size[0]) * VOXELS_PER_METRE;
            dist2(foot.at, g.at) <= r * r
        })
    };
    let mut near: Vec<FallFoot> = feet
        .iter()
        .copied()
        .filter(|foot| within(foot, FALLS_NEAR_M) && !covered(foot))
        .chain(great.iter().copied())
        .collect();
    near.sort_by(|a, b| {
        dist2(a.at, camera)
            .total_cmp(&dist2(b.at, camera))
            .then_with(|| a.coord.0.cmp(&b.coord.0))
    });
    near.truncate(falls_limit(profile));
    near
}

/// [`nearest_fall_feet`] of the fall entries among `entries`, the level 0 water entries; any
/// order gives the same list.
pub fn gather_fall_feet(
    camera: [f64; 3],
    entries: impl IntoIterator<Item = (BrickCoord, WaterEntry)>,
    profile: &machine::Profile,
) -> Vec<FallFoot> {
    let falls = entries
        .into_iter()
        .filter(|(_, entry)| entry.is_fall())
        .map(|(coord, _)| coord);
    nearest_fall_feet(camera, &fall_clusters(falls), &[], profile)
}

/// The water entries of a set of bricks, in coordinate order: for a hash that pins the generator's
/// side table, and for tests.
pub fn water_hash(entries: impl IntoIterator<Item = (usize, BrickCoord, WaterEntry)>) -> u64 {
    let mut entries: Vec<_> = entries.into_iter().collect();
    entries.sort_by_key(|&(level, coord, _)| (level, coord.0));
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for (level, coord, entry) in entries {
        let bytes = (level as u32)
            .to_le_bytes()
            .into_iter()
            .chain(coord.0.into_iter().flat_map(i32::to_le_bytes))
            .chain(entry.pack().to_le_bytes());
        for byte in bytes {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_water_face_with_no_entry_is_the_sea_within_a_metre_of_sea_level_and_still_water_elsewhere()
    {
        let own = WaterEntry::new([0.0, 1.0, 0.0], [3, -4], 90, WaterEntry::RIVER);
        // An entry is read as its own, wherever it is.
        for over in [-50.0, 0.0, 0.5, 30.0] {
            assert_eq!(WaterEntry::read(Some(own), over), own);
        }
        for over in [-1.0, -0.2, 0.0, 0.99, 1.0] {
            assert_eq!(WaterEntry::read(None, over), WaterEntry::SEA, "{over} m");
        }
        for over in [-1.01, -40.0, 1.01, 2.0, 600.0] {
            assert_eq!(WaterEntry::read(None, over), WaterEntry::STILL, "{over} m");
        }
        // The sea is as rough as the open sea and still water has no waves; neither flows or falls.
        assert_eq!((WaterEntry::SEA.calm, WaterEntry::STILL.calm), (255, 0));
        assert!(WaterEntry::SEA.flow == [0, 0] && !WaterEntry::SEA.is_fall());
        // The words the shader's constants are.
        assert_eq!(WaterEntry::SEA.pack(), 0x00ff_0000);
        assert_eq!(WaterEntry::STILL.pack(), 0);
        assert_eq!(WaterEntry::unpack(WaterEntry::SEA.pack()), WaterEntry::SEA);
    }

    #[test]
    fn an_entry_is_four_bytes_that_unpack_to_what_was_packed() {
        for flow in [[0, 0], [127, -128], [-1, 1], [64, -33]] {
            for flags in 0..4 {
                let entry = WaterEntry::new([1.0, -3.0, 0.5], flow, 200, flags);
                assert_eq!(WaterEntry::unpack(entry.pack()), entry);
            }
        }
        assert_eq!(size_of::<u32>(), 4);
        let entry = WaterEntry {
            flow: [-2, 5],
            calm: 9,
            flags: WaterEntry::RIVER,
        };
        assert_eq!(entry.pack(), 0x02_09_05_fe);
    }

    #[test]
    fn the_reserved_flags_read_as_zero() {
        assert_eq!(WaterEntry::unpack(0xff00_0000).flags, 0x1f);
    }

    #[test]
    fn the_frame_is_the_longest_axis_and_its_sign() {
        for (up, axis, negative) in [
            ([5.0, 1.0, 1.0], 0, false),
            ([-5.0, 1.0, 1.0], 0, true),
            ([1.0, -7.0, 2.0], 1, true),
            ([1.0, 2.0, 3.0], 2, false),
            // Ties go to the first.
            ([2.0, 2.0, 2.0], 0, false),
            ([0.0, -2.0, 2.0], 1, true),
        ] {
            let entry = WaterEntry::new(up, [0, 0], 0, 0);
            assert_eq!(entry.frame(), (axis, negative), "{up:?}");
        }
    }

    #[test]
    fn the_velocity_is_tangent_to_the_planet_and_has_the_flows_components() {
        for up in [
            [3.0, 1.0, -2.0],
            [-1.0, 4.0, 0.5],
            [0.2, -0.3, -2.0],
            [10.0, 0.0, 0.0],
        ] {
            let entry = WaterEntry::new(up, [32, -16], 10, WaterEntry::RIVER);
            let v = entry.velocity(up);
            let along: f64 = (0..3).map(|i| v[i] * up[i]).sum();
            assert!(along.abs() < 1e-12, "{up:?}: {v:?}");
            let (a, _) = entry.frame();
            assert_eq!(v[(a + 1) % 3], 2.0);
            assert_eq!(v[(a + 2) % 3], -1.0);
        }
    }

    fn fall_entry() -> WaterEntry {
        WaterEntry::new([0.0, 1.0, 0.0], [0, 0], 10, WaterEntry::FALL)
    }

    /// Bricks between two falls of the list's tests: 16 m, further than one fall is wide.
    const APART: i32 = 40;

    fn big_profile() -> machine::Profile {
        machine::Profile {
            threads: 16,
            memory: 32 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        }
    }

    #[test]
    fn a_great_fall_is_listed_from_far_off_and_takes_in_the_brick_feet_in_its_mist() {
        let low = machine::Profile::LOW_END;
        let big = big_profile();
        let at = |m: f64| [m * VOXELS_PER_METRE, 0.0, 0.0];
        let brick = |m: f64, c: i32| FallFoot {
            at: at(m),
            coord: BrickCoord([c, 0, 0]),
            size: MIST_SIZE,
        };
        let great = [great_fall_foot(at(900.0), 200.0, 12.0), brick(2000.0, 9)];
        assert!(great[0].size[0] > MIST_SIZE[0] && great[0].size[1] > MIST_SIZE[1]);
        // Further than a brick's foot is listed, on a big machine only; never past its reach.
        assert_eq!(
            nearest_fall_feet([0.0; 3], &[], &great, &big),
            vec![great[0]]
        );
        assert!(nearest_fall_feet([0.0; 3], &[], &great, &low).is_empty());
        // Nearest first; a brick's foot inside the great fall's mist is left to it.
        let feet = [brick(898.0, 1), brick(10.0, 2)];
        let got = nearest_fall_feet([at(880.0)[0], 0.0, 0.0], &feet, &great[..1], &big);
        assert_eq!(got, vec![great[0]]);
        let got = nearest_fall_feet([0.0; 3], &feet, &great[..1], &big);
        assert_eq!(got, vec![feet[1], great[0]]);
    }

    #[test]
    fn the_falls_list_has_a_floor_and_a_ceiling_from_the_profile() {
        let low = machine::Profile::LOW_END;
        let big = big_profile();
        assert_eq!(falls_limit(&low), FALLS_FLOOR);
        assert_eq!(falls_limit(&big), FALLS_CEILING);
        assert_eq!(MAX_FALLS, FALLS_CEILING);
        const {
            assert!(FALLS_FLOOR > 0 && FALLS_FLOOR < FALLS_CEILING);
        }
        // Forty falls, further apart than one fall is wide and all within reach, on a planet's
        // surface (40 km out), so that side by side is not one above the other.
        let entries: Vec<_> = (1..=40)
            .map(|x| {
                (
                    BrickCoord([100_000, x % 8 * APART, x / 8 * APART]),
                    fall_entry(),
                )
            })
            .collect();
        // At the surface over the line's end, in Voxels (a brick is 8).
        let camera = [800_000.0, 0.0, 0.0];
        let a = gather_fall_feet(camera, entries.clone(), &low);
        let b = gather_fall_feet(camera, entries, &big);
        assert_eq!(a.len(), FALLS_FLOOR);
        assert_eq!(b.len(), FALLS_CEILING);
        assert_eq!(
            &b[..FALLS_FLOOR],
            &a[..],
            "the ceiling starts with the floor's list"
        );
        for w in b.windows(2) {
            let d = |f: &FallFoot| {
                (0..3)
                    .map(|i| {
                        let e = f.at[i] - camera[i];
                        e * e
                    })
                    .sum::<f64>()
            };
            assert!(d(&w[0]) <= d(&w[1]), "nearest first: {:?}", w);
        }
        // The two beside the camera are as near as each other: the lesser coordinate first.
        assert_eq!(b[0].coord, BrickCoord([100_000, 0, APART]));
    }

    #[test]
    fn the_falls_list_is_the_same_however_it_was_gathered_and_ties_break_by_coordinate() {
        // Two bricks equally near the origin from the camera, and a few others: only the fall
        // entries count.
        let coords = [
            BrickCoord([10, 0, 0]),
            BrickCoord([0, 10, 0]),
            BrickCoord([-5, 3, 0]),
            BrickCoord([2, -4, 1]),
            BrickCoord([7, 7, 1]),
        ]
        .map(|c| BrickCoord(c.0.map(|v| v * APART)));
        let entries: Vec<_> = coords
            .iter()
            .map(|&c| (c, fall_entry()))
            .chain(std::iter::once((
                BrickCoord([0, 0, 3]),
                WaterEntry::new([0.0, 1.0, 0.0], [1, 1], 10, WaterEntry::RIVER),
            )))
            .collect();
        let camera = [0.0; 3];
        let big = big_profile();
        let want = gather_fall_feet(camera, entries.clone(), &big);
        assert_eq!(want.len(), coords.len());
        assert!(!want.iter().any(|f| f.coord == BrickCoord([0, 0, 3])));
        let (ten_x, ten_y) = (
            BrickCoord([10 * APART, 0, 0]),
            BrickCoord([0, 10 * APART, 0]),
        );
        // The tie `[10, 0, 0]` and `[0, 10, 0]` go by coordinate.
        let pos = |c: BrickCoord| want.iter().position(|f| f.coord == c).unwrap();
        let d = |c: BrickCoord| {
            let f = want.iter().find(|f| f.coord == c).unwrap();
            (0..3).map(|i| f.at[i] * f.at[i]).sum::<f64>()
        };
        let (a, b) = (d(ten_y), d(ten_x));
        assert!((a - b).abs() < 1e-9, "the tie is a tie: {a} {b}");
        assert!(pos(ten_y) < pos(ten_x));
        // Any order gathered gives the same list.
        let mut reversed = entries.clone();
        reversed.reverse();
        assert_eq!(gather_fall_feet(camera, reversed, &big), want);
        let mut rotated = entries.clone();
        rotated.rotate_left(2);
        assert_eq!(gather_fall_feet(camera, rotated, &big), want);
        // Through the store, filled in two orders.
        let mut one = crate::BrickStore::new();
        for (coord, entry) in &entries {
            one.hold_water(0, *coord, *entry);
        }
        let mut two = crate::BrickStore::new();
        for (coord, entry) in entries.iter().rev() {
            two.hold_water(0, *coord, *entry);
        }
        assert_eq!(one.fall_feet(camera, &[], &big), want);
        assert_eq!(two.fall_feet(camera, &[], &big), want);
    }

    #[test]
    fn a_fall_has_one_foot_at_its_lowest_brick_however_many_bricks_its_curtain_is() {
        // A curtain 16 m high and 4 m wide on the +x side of the Planet (x is up there), its face
        // sloping: 1000 bricks, one foot, at the bottom.
        let base = 100_000;
        let entries: Vec<_> = (0..40)
            .flat_map(|h| (0..10).map(move |w| (BrickCoord([base + h, w, h / 4]), fall_entry())))
            .collect();
        let camera = [f64::from(base) * 8.0, 0.0, 0.0];
        let big = big_profile();
        let feet = gather_fall_feet(camera, entries.clone(), &big);
        assert_eq!(feet.len(), 1, "{feet:?}");
        assert_eq!(feet[0].coord.0[0], base);
        // A second fall 40 m along is its own, and a hole in the lowest row changes nothing.
        let mut two = entries.clone();
        two.push((BrickCoord([base + 2, 100, 0]), fall_entry()));
        assert_eq!(gather_fall_feet(camera, two.clone(), &big).len(), 2);
        // Through the store, and after the foot brick is taken out the next one up is the foot.
        let mut store = crate::BrickStore::new();
        for (coord, entry) in &two {
            store.hold_water(0, *coord, *entry);
        }
        let held = store.fall_feet(camera, &[], &big);
        assert_eq!(held, gather_fall_feet(camera, two, &big));
        store.discard(feet[0].coord);
        let after = store.fall_feet(camera, &[], &big);
        assert_eq!(after.len(), 2);
        assert!(after.iter().all(|f| f.coord != feet[0].coord));
    }

    #[test]
    fn a_frame_reads_the_last_feet_while_the_next_are_made() {
        let base = 100_000;
        let camera = [f64::from(base) * 8.0, 0.0, 0.0];
        let big = big_profile();
        let one = BrickCoord([base, 0, 0]);
        let two = BrickCoord([base, 100, 0]);
        let entries = |coords: &[BrickCoord]| {
            gather_fall_feet(camera, coords.iter().map(|&c| (c, fall_entry())), &big)
        };
        let mut store = crate::BrickStore::new();
        let asked = |store: &crate::BrickStore| store.fall_feet_without_waiting(camera, &[], &big);
        let until = |store: &crate::BrickStore, want: &[FallFoot]| {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while asked(store) != want {
                assert!(std::time::Instant::now() < end, "the list never came");
                std::thread::yield_now();
            }
        };
        assert_eq!(asked(&store), []);
        store.hold_water(0, one, fall_entry());
        // The frame that sees the change does not wait for the list.
        assert_eq!(asked(&store), []);
        until(&store, &entries(&[one]));
        store.hold_water(0, two, fall_entry());
        assert_eq!(asked(&store), entries(&[one]));
        // A change while a list is being made is made after it.
        store.discard(one);
        until(&store, &entries(&[two]));
        // A call that waits has the store's own list at once, whatever the thread still makes.
        store.hold_water(0, one, fall_entry());
        asked(&store);
        store.discard(two);
        assert_eq!(store.fall_feet(camera, &[], &big), entries(&[one]));
        assert_eq!(asked(&store), entries(&[one]));
        assert_eq!(store.clone().fall_feet(camera, &[], &big), entries(&[one]));
    }

    #[test]
    fn a_fall_further_than_near_is_not_gathered() {
        let near = (FALLS_NEAR_M * crate::VOXELS_PER_METRE / 8.0) as i32;
        let entries = vec![
            (BrickCoord([1, 0, 0]), fall_entry()),
            (BrickCoord([near + 10, 0, 0]), fall_entry()),
        ];
        let got = gather_fall_feet([0.0; 3], entries, &big_profile());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].coord, BrickCoord([1, 0, 0]));
    }

    #[test]
    fn the_hash_ignores_the_order_and_sees_the_entry_the_place_and_the_level() {
        let e = WaterEntry::new([1.0, 0.0, 0.0], [1, 2], 3, 1);
        let f = WaterEntry::new([1.0, 0.0, 0.0], [1, 3], 3, 1);
        let one = water_hash([(0, BrickCoord([1, 2, 3]), e), (1, BrickCoord([0, 0, 0]), f)]);
        let other = water_hash([(1, BrickCoord([0, 0, 0]), f), (0, BrickCoord([1, 2, 3]), e)]);
        assert_eq!(one, other);
        assert_ne!(
            one,
            water_hash([(0, BrickCoord([1, 2, 3]), f), (1, BrickCoord([0, 0, 0]), f)])
        );
        assert_ne!(
            one,
            water_hash([(0, BrickCoord([1, 2, 4]), e), (1, BrickCoord([0, 0, 0]), f)])
        );
        assert_ne!(
            one,
            water_hash([(2, BrickCoord([1, 2, 3]), e), (1, BrickCoord([0, 0, 0]), f)])
        );
    }
}
