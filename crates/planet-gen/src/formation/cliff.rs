//! Leaning cliffs (#302, reshaped in #593, docs/terrain.md, "Formations and Landmarks"): a broken
//! band of rock beds that juts out of a slope steeper than about 45°, an added Formation kind
//! (`Effect::Add`).
//!
//! - **The shape is a thickening of the slope**, not a body standing on it. In the slab's frame
//!   (`t` up, `x` along the contour, `z` downhill) the ground is about `t = a(x) - s·z`: `a` and
//!   the steepness `s` are fitted to the Planet's ground, its detail included, when the site is
//!   made ([`fit`]). With `t' = t - a(x)` the height above that, `u = z + t' / s` is how far a
//!   point juts out of the slope, level. A point is rock if `-BACK < u < P(t', x)`. So it has no
//!   back, no side walls and no floor: what is under the slope is in the hill.
//! - **`P` is broken in every direction.** Rock **beds** of 6.5 m, level at the same height in all
//!   the slabs of the Planet, each harder or softer by a hash, with vertical faces and a ledge on
//!   top; **blocks** of 6 to 18 m in each bed, standing out or cut back, one in twelve a deep
//!   notch; **columns** of 10 to 24 m, each with its own crest, so the top is jagged; a **lip** of
//!   up to 12 m on the upper 40%, which is the lean; a **crest** that falls back into the hill;
//!   a **skirt** under the foot that fades into the slope; and ends that sink into it.
//! - **Value.** [`Shape::value`] is the least of the distances to the smooth envelope of `P` and to
//!   the back, so it is above zero wherever the shape is and falls by at most [`Shape::slope`].
//!   [`Shape::reaches`] knows a tighter test from the slab's frame.
//! - **Where.** A site is a cube of 120 m, on a texel whose Biome row lists "leaning cliffs" and
//!   whose ground at the site is steeper than 45° (`>= 1` Voxel of rise for a Voxel of run, the
//!   map's slope there). The sites are grouped on **cliff lines**: not every block of 1.6 km
//!   has any ([`REGION_CHANCE`]), and in one only the sites within [`LINE_HALF`] of a level of
//!   every [`LINE_STEP`] of height stand, so slabs join into bands along the contour. The
//!   allowance is the row's density for the texel (the texel's steepest slope or a neighbour's
//!   must be 45° at least, which the site's slope is under). Slabs skip river channels and lakes.
//! - **Far away.** A leaning cliff keeps the normal rule: it agrees where it is 4 Voxels across
//!   and in volume (1.5×) below, and is not thickened. Bricks of level 10 and up (Voxels of 51 m
//!   and more) have none ([`COARSEST_LEVEL`], the user's decision of 2026-12-23). This is what
//!   their content holds; the bounds that are about the Voxels of level 0 (`solid_below`,
//!   `air_below`) have the slabs at every level.

use std::sync::{Arc, OnceLock};

mod curtains;

pub(crate) use curtains::CURTAIN_MARGIN;

use super::stand::{self, cross, dot, minus};
use super::{AllowedBy, Context, Effect, Ground, Kind, LEANING_CLIFFS, Lattice, Shape, cached};
use crate::biomes;
use crate::caves::Dice;
use crate::detail::{self, Detail};
use crate::vines::Strand;
use crate::world_map::{SEA_LEVEL, Texel, WorldMap};
use crate::{Corners, distance, hash, value_noise};

const fn v(metres: f64) -> f64 {
    stand::v(metres)
}

/// The cube of a site: 120 m, under the length of most slabs, so that those of a line join.
pub const CELL: i32 = v(120.0) as i32;
/// How far above the map's ground a slab reaches, at the most: 120 m.
pub const REACH_ABOVE: f64 = v(120.0);
/// The highest a slab's rock is over its anchor.
const TOP: f64 = REACH_ABOVE - v(2.0);
/// How far to the side of the site, level: 135 m.
pub const REACH_ASIDE: f64 = v(135.0);
/// How far from its site any of a slab is: 182 m (135 m to the side and 120 m up).
const REACH: f64 = v(182.0);

/// The slope's steepness above which a slab grows: 1, which is 45°.
pub const STEEP: f64 = 1.0;
/// The steepest slope a slab's back is worked out for.
const STEEPEST: f64 = 2.5;
/// The coarsest level whose bricks have leaning cliffs.
const COARSEST_LEVEL: usize = 9;
/// The slab's height to its highest crest (most are low: the draw is squared) and half length.
const HEIGHT: (f64, f64) = (v(15.0), v(60.0));
const HALF_LENGTH: (f64, f64) = (v(25.0), v(75.0));
/// A slab is at least this share of its greatest jut in half length, so it is low and long.
const LONG: f64 = 0.6;
/// How far the foot juts out of the slope at the site's height.
const FOOT: (f64, f64) = (v(5.0), v(13.0));
/// How much the face gains on the slope for a height of `1/s`: 1 would be a vertical face.
const FACE: f64 = 0.85;
/// The lip of the upper part, the lean: at the most, and at the most as a share of the height.
const LIP: f64 = v(12.0);
const LIP_SHARE: f64 = 0.4;
const LIP_FROM: f64 = 0.6;
/// How fast the skirt under the foot fades, and the crest falls back, as `du/dt`.
const SKIRT: f64 = 0.9;
const CREST: f64 = 2.0;
/// The height of a tread of the top.
const RISER: (f64, f64) = (v(2.0), v(6.0));
/// The rock goes this far under the slope, level, and no farther up the hill or out than this.
const BACK: f64 = v(30.0);
const Z_BACK: f64 = v(70.0);
const Z_FRONT: f64 = v(90.0);
/// How far under the slope the ends sink.
const DIP: f64 = v(8.0);
/// A bed's height, and how far a hard bed stands out or a soft one is cut back.
const BED: f64 = v(6.5);
const BED_STEP: f64 = v(3.0);
/// How far a bed's boundaries are off the even spacing, so that no two beds need be as thick.
const BED_JITTER: f64 = v(2.0);
/// The weathering of a block: how far its face falls back at a joint and at its top edge, and how
/// near to them.
const WORN: f64 = v(1.8);
const WORN_OVER: f64 = v(2.5);
/// How far a block's joints lean from the upright, and a column's crest from the level.
const SLANT: f64 = 0.4;
const TILT: f64 = 0.5;
/// How far a block's face is turned from the contour, as `du/dx`.
const TURN: f64 = 0.4;
/// How far a joint is off the even spacing, in blocks, and how much the share of an end that a
/// block has is off the smooth one.
const JOINT_JITTER: f64 = 0.3;
const END_ROUGH: f64 = 0.2;
/// The blocks of a bed: width, how far out or back, how deep a notch and how many are notches.
const BLOCK_WIDTH: (f64, f64) = (v(6.0), v(15.0));
const BLOCK_STEP: f64 = v(3.0);
const NOTCH: f64 = v(5.0);
const NOTCHES: f64 = 1.0 / 12.0;
/// The columns: width, how far out or back, and the least crest as a share of the height.
const COLUMN_WIDTH: (f64, f64) = (v(8.0), v(18.0));
const COLUMN_STEP: f64 = v(4.0);
const CREST_LEAST: f64 = 0.55;
/// How far the noise moves the face, at the most, and its cell (3.2 m).
const ROUGH: f64 = v(2.6);
const ROUGH_CELL: i32 = 64;

/// The ground under a slab is read where it is made, at [`COLUMNS`] places along the contour
/// and at [`ACROSS`] levels of `z` (downhill) at each: where the face stands.
const COLUMNS: usize = 9;
const ACROSS: [f64; 5] = [v(-48.0), v(-32.0), v(-16.0), 0.0, v(16.0)];
/// How far the fitted ground may be from the map's at the site, and from that along the slab.
const OFF_MOST: f64 = v(35.0);
const BEND_MOST: f64 = v(25.0);
/// The least fitted slope that has a slab.
const STEEP_FITTED: f64 = 0.7;

/// The blocks of the Planet that have cliff lines at all: 1.6 km, and the share that do.
const REGION: f64 = v(1600.0);
pub const REGION_CHANCE: f64 = 0.85;
/// The height between a block's cliff lines, and how far from its line a site may be.
pub const LINE_STEP: f64 = v(240.0);
pub const LINE_HALF: f64 = v(60.0);
/// The share of the sites on a line that a row's density of 1 gives a slab.
const CHANCE: f64 = 0.95;

const SALT: u64 = 0xc11f_f5a8_0000_0005;
const ROUGH_SALT: u64 = 0xc11f_0f0f_5eed_0006;
const REGION_SALT: u64 = 0xc11f_11e5_0000_0007;
const BED_SALT: u64 = 0xc11f_bed5_0000_0008;

/// The top 53 bits of a hash as a number in `[0, 1)`.
fn unit(seed: u64, at: [i32; 3]) -> f64 {
    (hash(seed, at) >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
}

/// How many columns and beds a slab draws when it is made: the columns about the middle one and
/// the beds from [`BEDS_UNDER`] under the anchor's. They cover what a slab can reach; one outside
/// them is drawn where it is asked for.
const COLUMNS_DRAWN: usize = 32;
const BEDS_DRAWN: usize = 52;
const BEDS_UNDER: i32 = 30;

/// The draws of a column: how its crest tilts and how high it is, and how far it stands out.
#[derive(Clone, Copy)]
struct Column {
    tilt: f64,
    crest: f64,
    step: f64,
}

impl Column {
    fn draw(salt: u64, column: i32) -> Column {
        Column {
            tilt: unit(salt, [column, 0, 9]),
            crest: unit(salt, [column, 0, 3]),
            step: unit(salt, [column, 0, 4]),
        }
    }
}

/// The draws of a bed: its floor over the sea and how hard it is, which every slab of the Planet
/// shares, and the width, slant and place of this slab's blocks in it.
#[derive(Clone, Copy)]
struct Bed {
    floor: f64,
    hard: f64,
    width: f64,
    slant: f64,
    phase: f64,
}

impl Bed {
    fn draw(seed: u64, salt: u64, bed: i32) -> Bed {
        let off = BED_JITTER * (2.0 * unit(seed ^ BED_SALT, [bed, 1, 0]) - 1.0);
        Bed {
            floor: f64::from(bed) * BED + off,
            hard: unit(seed ^ BED_SALT, [bed, 0, 0]),
            width: unit(salt, [bed, 0, 5]),
            slant: unit(salt, [bed, 0, 10]),
            phase: unit(salt, [bed, 0, 6]),
        }
    }
}

/// What a slab's columns and beds draw, once: every Voxel by the slab asks for them.
#[derive(Clone, Copy)]
struct Draws {
    seed: u64,
    /// The columns' width and place.
    width: f64,
    phase: f64,
    columns: [Column; COLUMNS_DRAWN],
    first_bed: i32,
    beds: [Bed; BEDS_DRAWN],
}

impl Draws {
    fn new(seed: u64, salt: u64, level: f64) -> Draws {
        let first_bed = (level / BED).floor() as i32 - BEDS_UNDER;
        let middle = (COLUMNS_DRAWN / 2) as i32;
        Draws {
            seed,
            width: unit(salt, [0, 0, 1]),
            phase: unit(salt, [0, 0, 2]),
            columns: std::array::from_fn(|k| Column::draw(salt, k as i32 - middle)),
            first_bed,
            beds: std::array::from_fn(|k| Bed::draw(seed, salt, first_bed + k as i32)),
        }
    }
}

impl std::fmt::Debug for Draws {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Draws")
    }
}

/// One slab. See the module documentation.
#[derive(Clone, Debug)]
pub struct Slab {
    /// The point of the map's ground it grows from, and the directions up, along the contour and
    /// downhill.
    pub anchor: [f64; 3],
    pub up: [f64; 3],
    pub along: [f64; 3],
    pub downhill: [f64; 3],
    /// The greatest height of its crest above the anchor.
    pub height: f64,
    pub half_length: f64,
    /// How much wider it is at the foot than at the crest, on each side.
    pub widen: f64,
    /// How steep the slope it grows from is, 1 to 2.5.
    pub steepness: f64,
    /// How far the foot juts out of the slope.
    pub foot: f64,
    /// The lip of the upper part.
    pub lip: f64,
    /// The hashes of its blocks and columns.
    pub salt: u64,
    /// The anchor's height over the sea's radius, which the beds are level by.
    pub level: f64,
    /// How far the fitted ground at `z = 0` is above the anchor's level, at [`COLUMNS`] places from
    /// `-(half_length + widen)` to `half_length + widen` along.
    pub offsets: [f64; COLUMNS],
    /// The hashes of `salt` and `level`, drawn once.
    draws: Draws,
    /// The Biome's `vines` where the slab grows (#530): 0 is bare rock.
    pub vines: f64,
    /// Its curtains' cords, laid out when a brick first asks (`curtains.rs`).
    cords: OnceLock<Box<[curtains::Cord]>>,
}

impl Slab {
    /// The coordinates of `point`: up, along the contour and downhill.
    fn local(&self, point: [f64; 3]) -> [f64; 3] {
        let from = minus(point, self.anchor);
        [
            dot(from, self.up),
            dot(from, self.along),
            dot(from, self.downhill),
        ]
    }

    /// The fitted ground's height above the anchor at `z = 0`, `x` along.
    pub(crate) fn ground(&self, x: f64) -> f64 {
        let span = self.half_length + self.widen;
        let at = ((x + span) / (2.0 * span)).clamp(0.0, 1.0) * (COLUMNS - 1) as f64;
        let k = (at as usize).min(COLUMNS - 2);
        self.offsets[k] + (self.offsets[k + 1] - self.offsets[k]) * (at - k as f64)
    }

    /// The least and the greatest of [`Slab::ground`] from `low` to `high` along.
    fn ground_range(&self, low: f64, high: f64) -> (f64, f64) {
        let span = self.half_length + self.widen;
        let ends = (self.ground(low), self.ground(high));
        let (mut least, mut most) = (ends.0.min(ends.1), ends.0.max(ends.1));
        for (k, &offset) in self.offsets.iter().enumerate() {
            let x = span * (2.0 * k as f64 / (COLUMNS - 1) as f64 - 1.0);
            if x > low && x < high {
                (least, most) = (least.min(offset), most.max(offset));
            }
        }
        (least, most)
    }

    /// The greatest rise of the fitted ground for a Voxel along.
    fn grade(&self) -> f64 {
        let step = 2.0 * (self.half_length + self.widen) / (COLUMNS - 1) as f64;
        (self.offsets.windows(2))
            .map(|pair| (pair[1] - pair[0]).abs() / step)
            .fold(0.0, f64::max)
    }

    /// `point` as `[t', x, z]`: how far above the fitted ground at `z = 0` it is, along, downhill.
    fn fitted(&self, point: [f64; 3]) -> [f64; 3] {
        let [t, x, z] = self.local(point);
        [t - self.ground(x), x, z]
    }

    /// How much the face gains on the slope for a Voxel of height.
    fn face(&self) -> f64 {
        FACE / self.steepness
    }

    /// The most the beds, blocks, columns and lip add to the face.
    fn steps(&self) -> f64 {
        BED_STEP + BLOCK_STEP + COLUMN_STEP + (BED + 2.0 * BED_JITTER) / self.steepness + self.lip
    }

    /// The greatest jut of the slab.
    pub(crate) fn jut(&self) -> f64 {
        self.foot + self.face() * self.height + self.steps()
    }

    /// The greatest jut at the height `t`: the skirt, the face, and the crest falling back.
    fn envelope(&self, t: f64) -> f64 {
        let rate = if t < 0.0 { SKIRT } else { self.face() };
        let face = self.foot + rate * t;
        let crest = self.foot + self.face() * self.height - CREST * (t - self.height);
        (face.min(crest) + self.steps()).max(-BACK)
    }

    /// Half the length at the height `t`.
    fn half_length_at(&self, t: f64) -> f64 {
        self.half_length + self.widen * (1.0 - (t / self.height).clamp(0.0, 1.0))
    }

    /// The share of the jut that there is `x` along, at the height `t`: 1 over the middle half,
    /// falling to 0 at the end.
    fn end(&self, t: f64, x: f64) -> f64 {
        (2.0 * (1.0 - x.abs() / self.half_length_at(t))).clamp(0.0, 1.0)
    }

    /// The most of [`Slab::end`] that any block with a point `x` along has: it goes by its
    /// middle, which is as far as half a block nearer the slab's.
    fn end_bound(&self, t: f64, x: f64) -> f64 {
        let slack = BLOCK_WIDTH.1 * (0.5 + JOINT_JITTER) + SLANT * (BED + 2.0 * BED_JITTER);
        (self.end(t, (x.abs() - slack).max(0.0)) + END_ROUGH).min(1.0)
    }

    /// The jut of a face whose own is `jut`, with the ends' share `end`: the ends sink [`DIP`]
    /// under the slope.
    fn sunk(jut: f64, end: f64) -> f64 {
        end * (jut + DIP) - DIP
    }

    /// The draws of bed `bed`.
    fn bed(&self, seed: u64, bed: i32) -> Bed {
        let drawn = self.draws.beds.get((bed - self.draws.first_bed) as usize);
        match drawn {
            Some(drawn) if seed == self.draws.seed => *drawn,
            _ => Bed::draw(seed, self.salt, bed),
        }
    }

    /// The crest of the column `x` along, and how far the column stands out.
    fn column(&self, x: f64) -> (f64, f64) {
        let width = COLUMN_WIDTH.0 + (COLUMN_WIDTH.1 - COLUMN_WIDTH.0) * self.draws.width;
        let at = x / width + self.draws.phase;
        let column = at.floor() as i32;
        let drawn = (self.draws.columns)
            .get((column + (COLUMNS_DRAWN / 2) as i32) as usize)
            .copied()
            .unwrap_or_else(|| Column::draw(self.salt, column));
        // The crest is not level: it falls to one side of the column or the other.
        let tilt = TILT * (2.0 * drawn.tilt - 1.0);
        let tilted = tilt * width * (at - f64::from(column) - 0.5);
        let crest = self.height * (CREST_LEAST + (1.0 - CREST_LEAST) * drawn.crest);
        let crest = (crest + tilted).clamp(CREST_LEAST * self.height, self.height);
        let step = COLUMN_STEP * (2.0 * drawn.step - 1.0);
        (crest, step)
    }

    /// The crest of the column `x` along: for the tests.
    #[cfg(test)]
    pub(crate) fn crest(&self, x: f64) -> f64 {
        self.column(x).0
    }

    /// The jut of the face at the height `t`, `x` along: the beds, blocks, columns and lip, and
    /// at the ends, block by block, how far it is drawn back into the slope.
    fn broken(&self, seed: u64, t: f64, x: f64) -> f64 {
        let (crest, column_step) = self.column(x);
        // The bed, level with the same bed of every other slab, and its block here.
        let level = self.level + self.ground(x);
        let height = level + t.min(crest);
        let mut bed = (height / BED).floor() as i32;
        let (mut drawn, mut above) = (self.bed(seed, bed), self.bed(seed, bed + 1));
        if height < drawn.floor {
            bed -= 1;
            (drawn, above) = (self.bed(seed, bed), drawn);
        } else if height >= above.floor {
            bed += 1;
            (drawn, above) = (above, self.bed(seed, bed + 1));
        }
        let (floor, ceiling) = (drawn.floor, above.floor);
        let width = BLOCK_WIDTH.0 + (BLOCK_WIDTH.1 - BLOCK_WIDTH.0) * drawn.width;
        let slant = SLANT * (2.0 * drawn.slant - 1.0);
        let at = (x + slant * (height - floor)) / width + drawn.phase;
        // The joints are off the even spacing, so the blocks of a bed are of many widths.
        let joint_at =
            |k: i32| f64::from(k) + JOINT_JITTER * (2.0 * unit(self.salt, [bed, k, 11]) - 1.0);
        let mut block = at.floor() as i32;
        if at < joint_at(block) {
            block -= 1;
        } else if at >= joint_at(block + 1) {
            block += 1;
        }
        let (first, last) = (joint_at(block), joint_at(block + 1));
        let draw = unit(self.salt, [bed, block, 7]);
        let block_step = if draw < NOTCHES {
            -NOTCH
        } else {
            BLOCK_STEP * (2.0 * unit(self.salt, [bed, block, 8]) - 1.0)
        };
        // Its edges are worn: at the joints and at the top, under which the next bed's ledge is.
        let joint = (at - first).min(last - at) * width;
        let near = (1.0 - joint.min(ceiling - height).max(0.0) / WORN_OVER).max(0.0);
        // Each block's face is turned its own way, so no two lie in one plane.
        let turn = TURN * (2.0 * unit(self.salt, [bed, block, 14]) - 1.0);
        let off = (at - 0.5 * (first + last)) * width;
        let step = column_step + block_step + turn * off - WORN * near * near;
        // The bed's bottom and middle, over the fitted ground.
        let bottom = floor - level;
        let middle = 0.5 * (floor + ceiling) - level;
        let hard = BED_STEP * (2.0 * drawn.hard - 1.0);
        let lip = |h: f64| if h > LIP_FROM * crest { self.lip } else { 0.0 };
        // The face's jut at the height `h`: vertical over a bed (the slope's lean taken out of
        // it). Under the foot it steps down bed by bed into the slope.
        let face = |h: f64| {
            if h < 0.0 {
                let from = middle.min(0.0);
                return self.foot + SKIRT * from + (h - from) / self.steepness + step;
            }
            let from = bottom.max(0.0);
            self.foot + self.face() * from + (h - from) / self.steepness + hard + step + lip(h)
        };
        // Over the crest the top steps back into the hill in treads, each block's of its own
        // height, never past the slope of [`CREST`].
        let riser = RISER.0 + (RISER.1 - RISER.0) * unit(self.salt, [bed, block, 13]);
        let jut = if t < crest {
            face(t)
        } else {
            face(crest) - CREST * riser * ((t - crest) / riser).ceil()
        };
        // The ends are drawn back block by block, by the share the block's middle has.
        let centre = x + (0.5 * (first + last) - at) * width;
        let end = self.end(middle.clamp(0.0, crest), centre);
        if end >= 1.0 {
            return jut;
        }
        let end = end + END_ROUGH * (2.0 * unit(self.salt, [bed, block, 12]) - 1.0);
        jut - (1.0 - end.clamp(0.0, 1.0)) * (face(middle.min(crest)).max(0.0) + DIP)
    }

    /// `u`, how far `[t, _, z]` juts out of the slope.
    fn out(&self, [t, _, z]: [f64; 3]) -> f64 {
        z + t / self.steepness
    }
}

impl Shape for Slab {
    fn value(&self, point: [f64; 3]) -> f64 {
        let local = self.fitted(point);
        let [t, x, z] = local;
        let u = self.out(local);
        (Slab::sunk(self.envelope(t), self.end_bound(t, x)) + ROUGH - u)
            .min(u + BACK)
            .min(z + Z_BACK)
            .min(Z_FRONT - z)
            .min(self.half_length + self.widen - x.abs())
            .min(TOP - self.local(point)[0])
    }

    /// The envelope's slopes: along (the ends), up (the face or the crest, the slope and the
    /// widening of the foot) and downhill (1).
    fn slope(&self) -> f64 {
        let most = (self.jut() + DIP).max(BACK);
        let along = 2.0 / self.half_length * most;
        let widening = 2.0 * self.widen / (self.height * self.half_length) * most;
        let up = widening + CREST.max(self.face()).max(SKIRT) + 1.0 / self.steepness;
        // The fitted ground rises along, which moves everything that goes by the height.
        let along = along + up * self.grade();
        (along * along + up * up + 1.0).sqrt()
    }

    /// The box's ball in the slab's frame against the greatest jut over it.
    fn reaches(&self, low: [f64; 3], high: [f64; 3], margin: f64) -> bool {
        let (middle, half) = super::middle_and_half_diagonal(low, high);
        let r = half + margin;
        let local = self.local(middle);
        let [t, x, z] = local;
        let (least, most_ground) = self.ground_range(x - r, x + r);
        let (bottom, top) = (t - r - most_ground, t + r - least);
        let nearest = (x.abs() - r).max(0.0);
        if nearest >= self.half_length + self.widen || z + r <= -Z_BACK || z - r >= Z_FRONT {
            return false;
        }
        // The greatest of the envelope over the heights: it rises to the crest and falls.
        let jut = self.envelope(self.height.clamp(bottom, top));
        let end = self.end_bound(bottom, nearest);
        let most = Slab::sunk(jut.max(-DIP), end) + ROUGH;
        // `u` over the ball, and over the ground that the ball is over.
        let low_u = self.out([t - most_ground, x, z]);
        let high_u = self.out([t - least, x, z]);
        let spread = r * (1.0 + 1.0 / (self.steepness * self.steepness)).sqrt();
        low_u - spread < most && high_u + spread > -BACK
    }

    fn covers(
        &self,
        seed: u64,
        point: [f64; 3],
        _shrink: f64,
        cache: &mut Option<Corners>,
    ) -> bool {
        let local = self.fitted(point);
        let [t, x, z] = local;
        let u = self.out(local);
        if u <= -BACK || z <= -Z_BACK || z >= Z_FRONT || self.local(point)[0] >= TOP {
            return false;
        }
        if x.abs() >= self.half_length + self.widen {
            return false;
        }
        let end = self.end_bound(t, x);
        if end <= 0.0 || u >= Slab::sunk(self.envelope(t), end) + ROUGH {
            return false;
        }
        // The face by the blocks, never past the smooth envelope, which the bounds are by.
        let envelope = Slab::sunk(self.envelope(t), end);
        let face = self.broken(seed, t, x).min(envelope);
        // The noise is only worked out where it decides.
        if u < face - ROUGH {
            return true;
        }
        if u >= face + ROUGH {
            return false;
        }
        // It is read on the slope, level with the point, so it only moves the face in or out and
        // cuts no bit of rock loose.
        let under = stand::plus(point, self.downhill, -u);
        let rough = value_noise(
            seed ^ ROUGH_SALT,
            under.map(|c| c.floor() as i32),
            ROUGH_CELL,
            cache,
        );
        u < face + ROUGH * rough
    }

    /// Below the crest of its column: what picks its Material from the Biome's strata.
    fn depth(&self, point: [f64; 3]) -> f64 {
        let [t, x, _] = self.fitted(point);
        (self.column(x).0 - t).max(0.0)
    }

    fn holds_snow(&self) -> bool {
        true
    }

    fn vines(&self) -> f64 {
        self.vines
    }

    fn skinned(&self, seed: u64, point: [f64; 3], sea: f64, size: f64) -> bool {
        self.skin(seed, point, sea, size)
    }

    fn strands(
        &self,
        seed: u64,
        low: [f64; 3],
        high: [f64; 3],
        size: f64,
        visit: &mut dyn FnMut(&Strand),
    ) {
        self.strands_in(seed, low, high, size, visit);
    }
}

/// How the allowance is worked out at a place.
type Rule = fn(&Ground<'_>, &'static str) -> f64;

/// The allowance of leaning cliffs: the Biome row's density where the texel, or a neighbour of it,
/// is steep enough to have a face of 45° in it.
fn cliff_rule(ground: &Ground<'_>, _: &'static str) -> f64 {
    match ground.density {
        Some(d) if ground.map.steepest_near(ground.direction) >= STEEP => d,
        _ => 0.0,
    }
}

/// The kind of leaning cliffs.
pub struct LeaningCliffs {
    rule: Rule,
    /// What the rule reads of the Biome rows ([`Kind::allowed_by`]).
    allowed_by: AllowedBy,
    /// The `vines` of every slab, in place of the Biome's: for tests.
    #[cfg(test)]
    vines: Option<f64>,
}

/// Whether the ground at `point`, `elevation` Voxels above the sea, is on a cliff line: in a block
/// that has lines, within [`LINE_HALF`] of one of its levels.
fn on_a_line(seed: u64, point: [f64; 3], elevation: f64) -> bool {
    let region = point.map(|c| (c / REGION).floor() as i32);
    if unit(seed ^ REGION_SALT, region) >= REGION_CHANCE {
        return false;
    }
    let first = LINE_STEP * unit(seed ^ REGION_SALT ^ 1, region);
    let steps = (elevation - first) / LINE_STEP;
    let off = (steps - (steps + 0.5).floor()).abs() * LINE_STEP;
    off <= LINE_HALF
}

/// The Planet's ground under the slab's frame at `anchor`, `span` along to each side: the
/// steepness that fits it best over all the places read, and at each column how far the fitted
/// ground at `z = 0` is above the anchor. The ground is the map's and its detail
/// (rivers are not read: a slab skips them).
fn fit(
    map: &WorldMap,
    anchor: [f64; 3],
    [up, along, downhill]: [[f64; 3]; 3],
    span: f64,
    most: f64,
) -> (f64, [f64; COLUMNS]) {
    let detail = Detail::new(map.seed(), map.radius());
    let mut cache = detail::Cache::default();
    let sea = f64::from(map.radius()) + f64::from(SEA_LEVEL);
    let middle = ACROSS.iter().sum::<f64>() / ACROSS.len() as f64;
    let (mut rise, mut run) = (0.0, 0.0);
    let means: [f64; COLUMNS] = std::array::from_fn(|k| {
        let x = span * (2.0 * k as f64 / (COLUMNS - 1) as f64 - 1.0);
        let heights = ACROSS.map(|z| {
            let at = stand::plus(stand::plus(anchor, along, x), downhill, z);
            let length = distance(at);
            let point = at.map(|c| c / length * sea);
            let fields = map.fields_at_sized(point, 1.0, &mut cache.warp);
            let height = fields.elevation + detail.height(map, point, sea, fields, 1.0, &mut cache);
            let ground = point.map(|c| c / sea * (sea + height));
            dot(minus(ground, anchor), up)
        });
        let mean = heights.iter().sum::<f64>() / ACROSS.len() as f64;
        for (z, t) in ACROSS.iter().zip(heights) {
            rise += (z - middle) * (t - mean);
            run += (z - middle) * (z - middle);
        }
        mean
    });
    let steepness = -rise / run;
    let used = steepness.clamp(STEEP_FITTED, STEEPEST);
    let mut offsets = means.map(|mean| mean + used * middle);
    let centre = offsets[COLUMNS / 2].clamp(-OFF_MOST, OFF_MOST);
    for offset in &mut offsets {
        *offset = offset.clamp(centre - BEND_MOST, (centre + BEND_MOST).min(most));
    }
    (steepness, offsets)
}

impl LeaningCliffs {
    pub fn new() -> LeaningCliffs {
        LeaningCliffs {
            rule: cliff_rule,
            allowed_by: AllowedBy::OwnRowSteep,
            #[cfg(test)]
            vines: None,
        }
    }

    /// This kind with `vines` on every slab, whatever the Biome's row says.
    #[cfg(test)]
    pub(crate) fn with_vines(mut self, vines: f64) -> LeaningCliffs {
        self.vines = Some(vines);
        self
    }

    /// This kind with its own allowance, which the tests put it where they want it with.
    pub fn with_rule(mut self, rule: Rule) -> LeaningCliffs {
        self.rule = rule;
        self.allowed_by = AllowedBy::Anywhere;
        self
    }

    pub fn lattice(&self) -> Lattice {
        Lattice {
            edge: CELL,
            overhang: REACH,
        }
    }

    pub fn cell_of(&self, point: [f64; 3]) -> [i32; 3] {
        point.map(|c| self.lattice().index(c))
    }

    /// The slab of the cube `cell`, if it has one.
    fn make(&self, map: &WorldMap, cell: [i32; 3]) -> Vec<Arc<Slab>> {
        let mut dice = Dice {
            seed: map.seed() ^ SALT,
            cube: cell,
            drawn: 0,
        };
        let Some(site) = stand::anchor_in_cube(map, &mut dice, cell, CELL) else {
            return Vec::new();
        };
        let draw = dice.next();
        if site.elevation < 0.0 || !on_a_line(map.seed(), site.point, site.elevation) {
            return Vec::new();
        }
        let ground = Ground::new(map, LEANING_CLIFFS, site.up);
        let density = self.allowance(&ground);
        if density <= 0.0 || draw >= (density * CHANCE).min(1.0) {
            return Vec::new();
        }
        // The slope here: steeper than 45°, and downhill is the way it falls.
        let slope = map.grain_at(site.up).slope;
        let steepness = distance(slope);
        if steepness < STEEP {
            return Vec::new();
        }
        let downhill = stand::minus([0.0; 3], slope.map(|c| c / steepness));
        let low = dice.next();
        let height = HEIGHT.0 + (HEIGHT.1 - HEIGHT.0) * low * low;
        let salt = hash(map.seed() ^ SALT, cell);
        let level = distance(site.point) - f64::from(map.radius()) - f64::from(SEA_LEVEL);
        let mut slab = Slab {
            anchor: site.point,
            up: site.up,
            along: cross(site.up, downhill),
            downhill,
            height,
            half_length: dice.between(HALF_LENGTH),
            widen: 0.0,
            steepness: 0.0,
            foot: dice.between(FOOT),
            lip: dice.between((0.0, LIP)).min(LIP_SHARE * height),
            salt,
            level,
            offsets: [0.0; COLUMNS],
            draws: Draws::new(map.seed(), salt, level),
            vines: {
                let vines = biomes::table().get(ground.texel.biome).vines;
                #[cfg(test)]
                let vines = self.vines.unwrap_or(vines);
                vines
            },
            cords: OnceLock::new(),
        };
        // The jut, which the length goes by, takes the map's slope until the ground is fitted.
        slab.steepness = steepness.min(STEEPEST);
        slab.half_length = slab.half_length.max(LONG * slab.jut());
        slab.widen = (0.3 * slab.half_length).min(LIP_SHARE * height);
        // Slabs skip river channels and lakes.
        if stand::near_water(map, site.up, slab.half_length + slab.widen) {
            return Vec::new();
        }
        let frame = [slab.up, slab.along, slab.downhill];
        // No crest over [`TOP`], with room for the rough face.
        let span = slab.half_length + slab.widen;
        let (fitted, offsets) = fit(map, slab.anchor, frame, span, TOP - height - v(3.0));
        if fitted < STEEP_FITTED {
            return Vec::new();
        }
        slab.steepness = fitted.min(STEEPEST);
        slab.offsets = offsets;
        vec![Arc::new(slab)]
    }

    fn cell(&self, at: Context<'_>, cell: [i32; 3]) -> Arc<Vec<Arc<Slab>>> {
        cached(at.planet, at.kind, cell, || self.make(at.map, cell))
    }

    /// The slabs of the cube `cell`: for the tests.
    pub fn slabs_of(&self, at: Context<'_>, cell: [i32; 3]) -> Arc<Vec<Arc<Slab>>> {
        self.cell(at, cell)
    }
}

impl Default for LeaningCliffs {
    fn default() -> LeaningCliffs {
        LeaningCliffs::new()
    }
}

impl Kind for LeaningCliffs {
    fn name(&self) -> &'static str {
        LEANING_CLIFFS
    }

    fn cache_key(&self) -> Option<u64> {
        #[cfg(test)]
        let vines_default = self.vines.is_none();
        #[cfg(not(test))]
        let vines_default = true;
        let default = std::ptr::fn_addr_eq(self.rule, cliff_rule as Rule)
            && self.allowed_by == AllowedBy::OwnRowSteep
            && vines_default;
        default.then_some(0x636c_6966_6673_0001)
    }

    /// Up to the Voxels of [`COARSEST_LEVEL`], 25.6 m. A slab is not thickened, so from the next
    /// level, whose Voxels of 51 m are thicker than most of a slab, asking for it costs more than
    /// the few Voxels it would give.
    fn seen_at(&self, size: f64) -> bool {
        size <= f64::from(1u32 << COARSEST_LEVEL)
    }

    fn effect(&self) -> Effect {
        Effect::Add
    }

    fn hangs(&self) -> bool {
        true
    }

    fn reach_above(&self) -> f64 {
        REACH_ABOVE
    }

    fn reach_aside(&self) -> f64 {
        REACH_ASIDE
    }

    fn allowance(&self, ground: &Ground<'_>) -> f64 {
        (self.rule)(ground, LEANING_CLIFFS)
    }

    fn may_allow(&self, texel: &Texel) -> bool {
        texel.elevation >= 0
    }

    fn allowed_by(&self) -> AllowedBy {
        self.allowed_by
    }

    fn near(
        &self,
        at: Context<'_>,
        low: [f64; 3],
        high: [f64; 3],
        margin: f64,
        visit: &mut dyn FnMut(&Arc<dyn Shape>) -> bool,
    ) -> bool {
        for cell in self.lattice().cells(low, high, margin) {
            for slab in self.cell(at, cell).iter() {
                if Shape::reaches(slab.as_ref(), low, high, margin) {
                    let shape: Arc<dyn Shape> = slab.clone();
                    if visit(&shape) {
                        return true;
                    }
                }
            }
        }
        false
    }
}
