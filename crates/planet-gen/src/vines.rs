//! Vines on cliffs (#530, `docs/plants.md` §7): the clinging skin on steep rock, and the cords of
//! the curtains that hang from a leaning cliff's lip. Both are a function of the seed and the
//! position alone.
//!
//! - **The skin** repaints rock that is already there ([`covered`] says where), so it changes no
//!   Voxel from solid to air or back, and no bound of a brick.
//! - **A curtain** is many [`Strand`]s: thin walk-through cords of leaf clumps round a stem, hung
//!   in the air. The cliff that they hang from lays them out (`formation/cliff/curtains.rs`);
//!   here is what a Voxel of one is made of. Levels 0 and 1 have every cord, levels 2 and 3 one
//!   column for each bunch, and none above [`STRAND_MAX_LEVEL`].

use brick_store::Material;

use crate::world_map::voxels;
use crate::{distance, hash, value_noise};

/// The skin of vines on a steep rock face: the rock, painted.
pub const CLIFF_VINE: Material = Material(247);

/// The leaves of a cliff's curtains, walk-through.
pub const CLIFF_VINE_LEAVES: Material = Material(248);

/// The stem in the middle of a cord.
const STEM: Material = Material(216);

/// The last mip level with curtains: Voxels of 40 cm.
pub const STRAND_MAX_LEVEL: usize = 3;

const fn v(metres: f64) -> f64 {
    voxels(metres) as f64
}

/// The patches of the skin: (cell in Voxels, weight), 26 m down to 40 cm.
const PATCHES: [(i32, f64); 4] = [(512, 0.2), (64, 0.45), (16, 0.22), (8, 0.13)];
/// How much taller than wide the patches are: vines follow the seeps down a face.
const TALL: f64 = 3.0;
/// How much the noise is stretched about its middle: a sum of value noises sits near its middle.
const GAIN: f64 = 1.6;
/// How far the threshold moves for a share of 1: the share covered follows the share asked.
const SPREAD: f64 = 0.55;
const PATCH_SALT: u64 = 0x7669_6e65_5ca1_0530;
/// The leaf-sized grain of a patch, at levels 0 and 1: cells of 10 cm, which move the threshold
/// by up to half of this each way (ragged edges and specks), ...
const RAGGED: f64 = 0.3;
/// ... and slits of bare rock where the 40 cm noise is over this.
const SLIT: f64 = 0.3;
/// How much of its share a patch loses to the slits: a coarser Voxel, which holds neither, takes
/// that much less, so the share stays the same from far.
const SLIT_LOSS: f64 = 0.07;

/// Whether the skin covers the rock at `point` (in Voxels from the centre), where `share` of the
/// rock is under it: the patches that a Voxel `size` Voxels wide can hold.
pub(crate) fn covered(seed: u64, point: [f64; 3], sea: f64, size: f64, share: f64) -> bool {
    if share <= 0.0 {
        return false;
    }
    let radius = distance(point);
    let scale = (sea + (radius - sea) / TALL) / radius;
    let at = point.map(|c| (c * scale).floor() as i32);
    let fine = size <= 2.0;
    let mut total = 0.0;
    for (k, &(cell, weight)) in PATCHES.iter().enumerate() {
        if f64::from(cell) >= 4.0 * size {
            let salt = seed ^ PATCH_SALT ^ (k as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let noise = value_noise(salt, at, cell, &mut None);
            if fine && cell == 8 && noise > SLIT {
                return false;
            }
            total += weight * noise;
        }
    }
    let grain = if fine {
        let cell = point.map(|c| (c / 2.0).floor() as i32);
        RAGGED * ((hash(seed ^ PATCH_SALT, cell) & 0xff) as f64 / 255.0 - 0.5)
    } else {
        SLIT_LOSS
    };
    0.5 + 0.5 * GAIN * total + grain < 0.5 + (share - 0.5) * SPREAD
}

/// The radius of a cord's stem.
const STEM_RADIUS: f64 = v(0.035);
/// The least and the greatest radius of the clumps of leaves along a cord.
const CLUMPS: (f64, f64) = (v(0.08), v(0.26));
/// The length of cord with one clump.
const CLUMP_LENGTH: f64 = v(0.45);
/// The greatest a cord swings out of the straight, to each side.
const SWAY: f64 = v(0.2);
/// The length of cord between two bends.
const BEND: f64 = v(1.6);
/// The radius of the column that stands for a bunch at levels 2 and 3.
const COLUMN_RADIUS: f64 = v(0.35);
/// The farthest a Voxel of a cord is from its straight line at a Voxel of level 0 or 1.
pub(crate) const STRAND_REACH: f64 = COLUMN_RADIUS + SWAY + v(0.3);

/// One hanging cord: from `top` along `down` (a unit vector) for `length` Voxels, swinging along
/// the two `side` directions.
#[derive(Clone, Copy, Debug)]
pub struct Strand {
    pub top: [f64; 3],
    pub down: [f64; 3],
    pub side: [[f64; 3]; 2],
    pub length: f64,
    pub seed: u64,
    /// Whether this cord stands for its bunch at levels 2 and 3.
    pub lead: bool,
}

impl Strand {
    /// The least and the greatest corner of a box that holds the cord's Voxels.
    pub(crate) fn bounds(&self) -> ([f64; 3], [f64; 3]) {
        let end: [f64; 3] = std::array::from_fn(|a| self.top[a] + self.down[a] * self.length);
        (
            std::array::from_fn(|a| self.top[a].min(end[a]) - STRAND_REACH),
            std::array::from_fn(|a| self.top[a].max(end[a]) + STRAND_REACH),
        )
    }

    /// Whether a Voxel of the cord may have its middle in the box from `low` to `high`.
    pub(crate) fn may_be_in(&self, low: [f64; 3], high: [f64; 3]) -> bool {
        let (least, most) = self.bounds();
        (0..3).all(|a| least[a] <= high[a] && most[a] >= low[a])
    }

    fn draw(&self, what: i32, k: i32) -> f64 {
        (hash(self.seed, [what, k, 0]) >> 11) as f64 / (1u64 << 53) as f64
    }

    /// The Material that the cord gives the Voxel of width `size` at `point`, if it holds it.
    pub(crate) fn material(&self, point: [f64; 3], size: f64) -> Option<Material> {
        let coarse = size > 2.0;
        if size > f64::from(1u32 << STRAND_MAX_LEVEL) || (coarse && !self.lead) {
            return None;
        }
        let from: [f64; 3] = std::array::from_fn(|a| point[a] - self.top[a]);
        let along = from[0] * self.down[0] + from[1] * self.down[1] + from[2] * self.down[2];
        if !(0.0..=self.length).contains(&along) {
            return None;
        }
        let bend = (along / BEND).floor();
        let part = along / BEND - bend;
        // No swing at the top, where it hangs.
        let grown = (along / BEND).min(1.0);
        let swing: [f64; 2] = std::array::from_fn(|i| {
            let at = |k: i32| SWAY * (2.0 * self.draw(1 + i as i32, k) - 1.0);
            let k = bend as i32;
            grown * (at(k) + (at(k + 1) - at(k)) * part)
        });
        let off: [f64; 3] = std::array::from_fn(|a| {
            from[a] - self.down[a] * along - self.side[0][a] * swing[0] - self.side[1][a] * swing[1]
        });
        let far = distance(off);
        if coarse {
            // Thick enough that a column is never broken between two Voxels.
            return (far <= COLUMN_RADIUS.max(0.87 * size)).then_some(CLIFF_VINE_LEAVES);
        }
        if far <= STEM_RADIUS.max(0.87 * size) && self.draw(4, (along / v(1.0)) as i32) < 0.7 {
            return Some(STEM);
        }
        let clump = (along / CLUMP_LENGTH).floor();
        // Thickest in the middle of a clump, thinner between two and toward the tip.
        let middle = 1.0 - 0.9 * ((along / CLUMP_LENGTH - clump) - 0.5).abs();
        let tip = ((self.length - along) / v(1.5)).min(1.0) * 0.6 + 0.4;
        let drawn = self.draw(3, clump as i32);
        let radius = (CLUMPS.0 + (CLUMPS.1 - CLUMPS.0) * drawn * drawn) * middle * tip;
        if far > radius {
            return None;
        }
        // Leaves with gaps: a third of the 10 cm cells are open.
        let cell = point.map(|c| (c / 2.0).floor() as i32);
        (hash(self.seed, cell) & 0xff >= 80).then_some(CLIFF_VINE_LEAVES)
    }
}
