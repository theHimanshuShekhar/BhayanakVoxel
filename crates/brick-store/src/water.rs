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
use crate::coord::BrickCoord;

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
