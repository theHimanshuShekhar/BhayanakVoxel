//! Trial #562 part 4, not for main: the strata height step in whole numbers.
//!
//! The same formulas run in `render/examples/ground_gpu_trial_2b.wgsl`. The CPU makes two flat
//! tables once (the beds of the Provinces, and the Province cells near each tile); [`step`] reads
//! only those tables, so the GPU needs no `f64`, no noise and no Province list of its own.
//!
//! Units: heights in 1/256 Voxel; thicknesses and layer coordinates in 1/4096 Voxel; a point's place (`fine`) in 1/256 lattice point
//! on the sea sphere; distances among the Provinces in 1/4096 km; shares in Q16, and places
//! within a pair of layers in Q24.
//!
//! The tables are rounded from `f64` values that use only IEEE basic operations (ADR 0003), so
//! they are the same on every machine, and both sides read the same tables.

use std::collections::BTreeMap;

use super::{Cache, JITTER, RISER, SEA_GUARD, SOFT_LEAST, SOFT_MOST, Strata};
use crate::world_map::WorldMap;

/// Words of one bed: the dip as a tangent vector times its slope (Q30, 3), strength (Q16),
/// thickness (1/4096 Voxel), `2^40 / thickness`, the mixed key (2), the site's place (3), the mixed key of the
/// colour bands (2), and whether the bands follow the layers.
pub const BED_WORDS: usize = 14;
/// Words after the last bed: the mixed keys of the two octaves of the border fade noise.
pub const FADE_WORDS: usize = 4;
/// Words of one tile's head in the cell table: the first cell (3), the cells along each axis (3),
/// where its list of record places starts, and 0.
pub const HEAD_WORDS: usize = 8;
/// Words of a cell record before its list of sites: eight corners (24) and the list's length.
pub const RECORD_WORDS: usize = 25;
/// Units of distance in one kilometre.
const UNITS_PER_KM: f64 = 4096.0;

const Q24: i32 = 1 << 24;
/// `2 × JITTER` in Q16.
const JITTER_TWICE: i32 = (2.0 * JITTER * 65536.0 + 0.5) as i32;
const SOFT_LEAST_Q24: u32 = (SOFT_LEAST * 16_777_216.0 + 0.5) as u32;
const SOFT_SPAN_Q16: u32 = ((SOFT_MOST - SOFT_LEAST) * 65536.0 + 0.5) as u32;
/// `RISER / 2` in Q30.
const HALF_RISER_Q30: u32 = (RISER / 2.0 * 1_073_741_824.0 + 0.5) as u32;
/// `1 / (1 - RISER)` in Q24: the slope of the hard layer's part of the remap, the same for every
/// pair.
const HARD_SLOPE_Q24: u32 = (16_777_216.0 / (1.0 - RISER) + 0.5) as u32;
/// The sea's guard in 1/256 Voxel.
const GUARD: i32 = (SEA_GUARD * 256.0) as i32;
/// `GENTLE` in the map's roughness units (65280 is 1): where the step starts, and over how much.
const GENTLE_FROM: i32 = 19_584;
const GENTLE_OVER: u32 = 13_056;

/// `(a * b) >> s`, rounded half up, for `0 < s < 32` and a result that fits.
fn mul_shift(a: u32, b: u32, s: u32) -> u32 {
    ((u64::from(a) * u64::from(b) + (1 << (s - 1))) >> s) as u32
}

/// [`mul_shift`] of the sizes, with the sign of the product.
fn signed_mul(a: i32, b: i32, s: u32) -> i32 {
    let size = mul_shift(a.unsigned_abs(), b.unsigned_abs(), s) as i32;
    if (a < 0) != (b < 0) { -size } else { size }
}

/// `floor(num * 2^30 / den)`, for `num <= den < 2^31`.
fn ratio_q30(num: u32, den: u32) -> u32 {
    ((u64::from(num) << 30) / u64::from(den)) as u32
}

/// `t² (3 − 2t)` in Q16, for `t <= 65536`.
fn smooth_q16(t: u32) -> u32 {
    if t >= 65536 {
        return 65536;
    }
    let t2 = (t * t + 0x8000) >> 16;
    ((u64::from(t2) * u64::from(196_608 - 2 * t) + 0x8000) >> 16) as u32
}

/// `a + (b - a) * t`, `t` in Q16.
fn blend(a: i32, b: i32, t: u32) -> i32 {
    a + ((i64::from(b - a) * i64::from(t) + 0x8000) >> 16) as i32
}

/// The share `u` of a pair moved as [`super::Bed`]'s remap moves it, less `u` itself, both Q24.
/// `soft` is the soft layer's share in Q24.
fn remap_move(u: u32, soft: u32) -> i32 {
    let half = soft >> 1;
    let p1 = half + mul_shift(Q24 as u32 - soft, HALF_RISER_Q30, 30);
    let p2 = Q24 as u32 - p1;
    // half / p1: the slope of the two soft parts.
    let slope = ratio_q30(half, p1);
    if u < p1 {
        -((u - mul_shift(u, slope, 30)) as i32)
    } else if u > p2 {
        let v = Q24 as u32 - u;
        (v - mul_shift(v, slope, 30)) as i32
    } else {
        (half + mul_shift(u - p1, HARD_SLOPE_Q24, 24)) as i32 - u as i32
    }
}

/// The top 24 bits of the hash of `[index, which, 0]` under a mixed key: `corner_value` in Q24.
fn draw(key: u64, index: i32, which: i32) -> u32 {
    let h = crate::mix(key ^ u64::from(index as u32));
    let h = crate::mix(h ^ u64::from(which as u32));
    (crate::mix(h) >> 40) as u32
}

/// The boundary under pair `index`, less `index`, in Q24.
fn jitter(key: u64, index: i32) -> i32 {
    signed_mul(draw(key, index, 0) as i32 - (Q24 >> 1), JITTER_TWICE, 16)
}

/// One pair of layers about a layer coordinate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    pub index: i32,
    /// The place in the pair, 0 to 1 in Q24.
    pub u: u32,
    /// The pair's length, in Q24 of the mean pair.
    pub length: u32,
    /// The soft layer's share, Q24.
    pub soft: u32,
}

/// The pair that the layer coordinate `w` (1/4096 Voxel) is in, for a bed of thickness `t`
/// (1/4096 Voxel) with `inverse = 2^40 / t` and mixed key `key`.
pub fn pair(key: u64, t: u32, inverse: u32, w: i32) -> Pair {
    let t = t as i32;
    let mut index = w.div_euclid(t);
    let rest = w.rem_euclid(t) as u32;
    let mut f = mul_shift(rest, inverse, 16) as i32;
    // All three are counted from pair `index`.
    let mut from = jitter(key, index);
    let to = if f < from {
        index -= 1;
        f += Q24;
        let to = Q24 + from;
        from = jitter(key, index);
        to
    } else {
        let mut to = Q24 + jitter(key, index + 1);
        if f >= to {
            index += 1;
            f -= Q24;
            from = to - Q24;
            to = Q24 + jitter(key, index + 1);
        }
        to
    };
    let length = (to - from) as u32;
    let soft = SOFT_LEAST_Q24 + mul_shift(draw(key, index, 1), SOFT_SPAN_Q16, 16);
    Pair {
        index,
        u: ratio_q30((f - from) as u32, length) >> 6,
        length,
        soft,
    }
}

/// How far the step of strength 1 moves the layer coordinate `w` (1/4096 Voxel), in 1/256 Voxel.
fn bed_shift(key: u64, t: u32, inverse: u32, w: i32) -> i32 {
    let p = pair(key, t, inverse, w);
    let in_pairs = signed_mul(remap_move(p.u, p.soft), p.length as i32, 24);
    signed_mul(in_pairs, t as i32, 28)
}

/// How much of the step Voxels of `level` have, Q16: nothing where the layers are too thin.
pub fn size_fade(thickness: u32, level: u32) -> u32 {
    // 2 × thickness / (8 × size) − 1, with thickness in 1/4096 Voxel.
    (((thickness << 2) >> level.min(31)) as i32 - 65536).clamp(0, 65536) as u32
}

/// What [`step`] found at one point. `site` is -1 where the step does not ask for one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub site: i32,
    pub inside: u32,
    pub strength: u32,
    /// The move of the ground, in 1/256 Voxel.
    pub shift: i32,
}

const NONE: Step = Step {
    site: -1,
    inside: 0,
    strength: 0,
    shift: 0,
};

/// The Province of a point of tile `tile` and how far inside it the point is (Q16): the lookup
/// part of [`step`], for every point of a tile that has cells.
pub fn place(
    beds: &[i32],
    cells: &[i32],
    cell_shift: u32,
    tile: usize,
    fine: [i32; 3],
) -> (usize, u32) {
    let head = &cells[tile * HEAD_WORDS..(tile + 1) * HEAD_WORDS];
    // The Province cell and the point's place in it.
    let cell: [i32; 3] = std::array::from_fn(|a| (fine[a] >> cell_shift) - head[a]);
    assert!(
        (0..3).all(|a| cell[a] >= 0 && cell[a] < head[3 + a]),
        "a point outside its tile's cells"
    );
    let at = (cell[2] * head[4] + cell[1]) * head[3] + cell[0];
    let record = &cells[cells[(head[6] + at) as usize] as usize..];
    let count = record[24] as usize;
    let sites = &record[RECORD_WORDS..RECORD_WORDS + count];
    let (mut site, mut inside) = (sites[0] as usize, 65536);
    if count > 1 {
        let t: [u32; 3] = std::array::from_fn(|a| {
            let rest = fine[a] as u32 & ((1 << cell_shift) - 1);
            if cell_shift >= 16 {
                rest >> (cell_shift - 16)
            } else {
                rest << (16 - cell_shift)
            }
        });
        let q: [i32; 3] = std::array::from_fn(|k| {
            let c = |i: usize| record[i * 3 + k];
            let x: [i32; 4] = std::array::from_fn(|j| blend(c(2 * j), c(2 * j + 1), t[0]));
            blend(blend(x[0], x[1], t[1]), blend(x[2], x[3], t[1]), t[2])
        });
        // The two least squared distances; the first site wins a tie.
        let (mut first, mut second) = (u64::MAX, u64::MAX);
        for &i in sites {
            let bed = &beds[i as usize * BED_WORDS..];
            let d: u64 = (0..3)
                .map(|k| {
                    let d = u64::from((q[k] - bed[8 + k]).unsigned_abs());
                    d * d
                })
                .sum();
            if d < first {
                (site, first, second) = (i as usize, d, first);
            } else if d < second {
                second = d;
            }
        }
        let apart = (second.isqrt() - first.isqrt()) as u32;
        // 4 km is 16384 units: Q16 is four times the units.
        inside = smooth_q16(apart.min(16_384) * 4);
    }
    (site, inside)
}

/// What the brick fill needs of one tile point for the beds' colour bands (#418): the Province
/// site, or -1 where the rock keeps its bands by depth, and the beds' dip there (`plane`, 1/256
/// Voxel). `at` is the point's lattice point; the last [`FADE_WORDS`] words of `beds` are the
/// keys of the border fade noise.
#[allow(clippy::too_many_arguments)]
pub fn node_bed(
    beds: &[i32],
    cells: &[i32],
    cell_shift: u32,
    tile: usize,
    fine: [i32; 3],
    at: [i32; 3],
    level: u32,
) -> [i32; 2] {
    if cells[tile * HEAD_WORDS + 3] == 0 {
        return [-1, 0];
    }
    let (site, inside) = place(beds, cells, cell_shift, tile, fine);
    let bed = &beds[site * BED_WORDS..(site + 1) * BED_WORDS];
    if bed[13] == 0 || size_fade(bed[4] as u32, level) == 0 {
        return [-1, 0];
    }
    if inside < 65_536 && fade(&beds[beds.len() - FADE_WORDS..], at) >= inside {
        return [-1, 0];
    }
    let plane: i32 = (0..3).map(|k| signed_mul(fine[k], bed[k], 29)).sum();
    [site as i32, plane]
}

/// The noise that fades the layered rock in at a Province border, Q16: two octaves of value
/// noise with cells of 4096 and 1024 lattice points (`Mixer::fade`).
fn fade(keys: &[i32], at: [i32; 3]) -> u32 {
    let octave = |k: usize, shift: u32| {
        let key = u64::from(keys[2 * k] as u32) | u64::from(keys[2 * k + 1] as u32) << 32;
        let t = at.map(|c| smooth_q16(((c & ((1 << shift) - 1)) as u32) << (16 - shift)));
        let v: [i32; 8] = std::array::from_fn(|i| {
            let mut h = key;
            for (a, c) in at.iter().enumerate() {
                h = crate::mix(h ^ u64::from(((c >> shift) + (i as i32 >> a & 1)) as u32));
            }
            (h >> 48) as i32 * 2 - 65_535
        });
        let x: [i32; 4] = std::array::from_fn(|j| blend(v[2 * j], v[2 * j + 1], t[0]));
        blend(blend(x[0], x[1], t[1]), blend(x[2], x[3], t[1]), t[2])
    };
    // 0.6 and 0.4 of the octaves, then 0.5 + 0.8 of the sum.
    let total = signed_mul(octave(0, 12), 39_322, 16) + signed_mul(octave(1, 10), 26_214, 16);
    (32_768 + signed_mul(total, 52_429, 16)).clamp(0, 65_536) as u32
}

/// The layer of `bed` at the layer coordinate `w` (1/4096 Voxel): its pair and whether it is
/// the hard one (`Bed::layer`).
pub fn layer(bed: &[i32], w: i32) -> (i32, bool) {
    let key = u64::from(bed[6] as u32) | u64::from(bed[7] as u32) << 32;
    let p = pair(key, bed[4] as u32, bed[5] as u32, w);
    let half = p.soft >> 1;
    (p.index, p.u >= half && p.u <= Q24 as u32 - half)
}

/// Which of `count` colour bands pair `index` of `bed` takes (`Bed::band_pick`).
pub fn band_pick(bed: &[i32], index: i32, count: u32) -> u32 {
    let key = u64::from(bed[11] as u32) | u64::from(bed[12] as u32) << 32;
    let h = crate::mix(key ^ u64::from(index as u32));
    (crate::mix(crate::mix(h)) % u64::from(count)) as u32
}

/// The strata step at a point of tile `tile`: `fine` its place on the sea sphere, `height` its
/// height before the step, `rough` the map's roughness (65280 is 1), `level` its Voxels' level.
/// `cell_shift` is [`Tables::cell_shift`].
#[allow(clippy::too_many_arguments)]
pub fn step(
    beds: &[i32],
    cells: &[i32],
    cell_shift: u32,
    tile: usize,
    fine: [i32; 3],
    height: i32,
    rough: i32,
    level: u32,
) -> Step {
    let head = &cells[tile * HEAD_WORDS..(tile + 1) * HEAD_WORDS];
    let margin = (height - GUARD).max(0) >> 1;
    let over = (rough - GENTLE_FROM).clamp(0, GENTLE_OVER as i32) as u32;
    let gentle = smooth_q16(over * 65536 / GENTLE_OVER);
    if margin == 0 || gentle == 0 || head[3] == 0 {
        return NONE;
    }
    let (site, inside) = place(beds, cells, cell_shift, tile, fine);
    let bed = &beds[site * BED_WORDS..(site + 1) * BED_WORDS];
    let thickness = bed[4] as u32;
    let strength = mul_shift(
        mul_shift(mul_shift(bed[3] as u32, inside, 16), gentle, 16),
        size_fade(thickness, level),
        16,
    );
    let mut shift = 0;
    if strength > 0 {
        let plane: i32 = (0..3).map(|k| signed_mul(fine[k], bed[k], 29)).sum();
        let key = u64::from(bed[6] as u32) | u64::from(bed[7] as u32) << 32;
        let moved = bed_shift(key, thickness, bed[5] as u32, (height - plane) << 4);
        shift = signed_mul(moved, strength as i32, 16).clamp(-margin, margin);
    }
    Step {
        site: site as i32,
        inside,
        strength,
        shift,
    }
}

/// The strata of one Planet, ready to be written as flat tables.
pub struct Tables<'a> {
    map: &'a WorldMap,
    strata: Strata,
}

/// The cell table of one batch of tiles.
pub struct Cells {
    /// What goes to the GPU: the heads, the lists of record places, the records.
    pub words: Vec<i32>,
    /// Different cells in it.
    pub cells: usize,
}

impl<'a> Tables<'a> {
    pub fn new(map: &'a WorldMap) -> Tables<'a> {
        let strata = Strata::new(map);
        assert!(
            strata.cell.fract() == 0.0 && (strata.cell as u32).is_power_of_two(),
            "a cell the step cannot index by shifting"
        );
        Tables { map, strata }
    }

    /// `fine >> cell_shift` is a point's cell.
    pub fn cell_shift(&self) -> u32 {
        8 + (self.strata.cell as u32).ilog2()
    }

    /// Every bed, [`BED_WORDS`] words each, in the order of the Province sites.
    pub fn beds(&self) -> Vec<i32> {
        let sea = f64::from(self.map.radius());
        let sites = self.map.provinces().sites();
        let mut out = Vec::with_capacity(sites.len() * BED_WORDS);
        for (bed, site) in self.strata.beds.iter().zip(sites) {
            let thickness = (bed.thickness * 4096.0).round() as u64;
            let key = crate::mix(bed.key);
            let bands = crate::mix(bed.key ^ 0x6261_6e64_5f70_6169);
            out.extend(
                bed.tilt
                    .map(|c| (c / sea * f64::from(1 << 30)).round() as i32),
            );
            out.push((bed.strength * 65536.0).round() as i32);
            out.push(thickness as i32);
            out.push(((1_u64 << 40) / thickness) as i32);
            out.extend([key as i32, (key >> 32) as i32]);
            out.extend(site.at().map(|c| (c * UNITS_PER_KM).round() as i32));
            out.extend([bands as i32, (bands >> 32) as i32, i32::from(bed.bands)]);
        }
        for k in 0..2_u64 {
            // `Mixer::new`'s seed, `Mixer::fade`'s salt, and octave `k`.
            let salt = self.map.seed()
                ^ 0x6d69_7869_6e67_0294
                ^ 0x03
                ^ (k + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let key = crate::mix(salt);
            out.extend([key as i32, (key >> 32) as i32]);
        }
        out
    }

    /// The record of one cell: the warped places of its eight corners and the sites near it.
    fn record(&self, index: [i32; 3]) -> Vec<i32> {
        let cell = self.strata.cell_made(self.map, index);
        let mut out: Vec<i32> = cell
            .q
            .iter()
            .flat_map(|q| q.map(|c| (c * UNITS_PER_KM).round() as i32))
            .collect();
        out.push(cell.near.len() as i32);
        out.extend(cell.near.iter().map(|&i| i32::from(i)));
        out
    }

    /// The cell table for tiles whose points lie within `boxes`: the least and the most of
    /// `fine` on each axis, or `None` for a tile that has no step (Voxels too wide). The records
    /// are made on every thread, in the order the cells first appear.
    pub fn cells(&self, boxes: &[Option<([i32; 3], [i32; 3])>]) -> Cells {
        self.cells_on(boxes, machine::threads())
    }

    /// [`Tables::cells`] on `threads` threads.
    pub fn cells_on(&self, boxes: &[Option<([i32; 3], [i32; 3])>], threads: usize) -> Cells {
        let shift = self.cell_shift();
        let mut heads = Vec::with_capacity(boxes.len() * HEAD_WORDS);
        let mut places: Vec<usize> = Vec::new();
        let mut seen: BTreeMap<[i32; 3], usize> = BTreeMap::new();
        let mut order: Vec<[i32; 3]> = Vec::new();
        for b in boxes {
            let (first, dims) = match b {
                Some((low, high)) => {
                    let first = low.map(|c| c >> shift);
                    (first, [0, 1, 2].map(|a| (high[a] >> shift) - first[a] + 1))
                }
                None => ([0; 3], [0; 3]),
            };
            heads.extend(first);
            heads.extend(dims);
            heads.extend([(boxes.len() * HEAD_WORDS + places.len()) as i32, 0]);
            for z in 0..dims[2] {
                for y in 0..dims[1] {
                    for x in 0..dims[0] {
                        let index = [first[0] + x, first[1] + y, first[2] + z];
                        let next = order.len();
                        let n = *seen.entry(index).or_insert(next);
                        if n == next {
                            order.push(index);
                        }
                        places.push(n);
                    }
                }
            }
        }
        let records = machine::par_map(&order, 4, threads, |&index| self.record(index));
        let mut offset = heads.len() + places.len();
        let offsets: Vec<i32> = records
            .iter()
            .map(|r| {
                let at = offset;
                offset += r.len();
                at as i32
            })
            .collect();
        let mut words = heads;
        words.extend(places.iter().map(|&n| offsets[n]));
        words.extend(records.iter().flatten());
        Cells {
            words,
            cells: order.len(),
        }
    }

    /// Whether any bed still has a step for Voxels of `level`.
    pub fn stepped_at(&self, level: u32) -> bool {
        self.strata.beds.iter().any(|b| {
            b.strength > 0.0 && size_fade((b.thickness * 4096.0).round() as u32, level) > 0
        })
    }

    /// Trial #562 part 6: today's step, with the Province cell kept in `cache` as a game column
    /// keeps it.
    pub(crate) fn today_cached(
        &self,
        up: [f64; 3],
        rough: f64,
        height: f64,
        size: f64,
        cache: &mut Cache,
    ) -> f64 {
        self.strata.step(self.map, up, rough, height, size, cache).0
    }

    /// Today's step in Voxels at the unit direction `up`, for comparisons.
    pub fn today(&self, up: [f64; 3], rough: f64, height: f64, level: u32) -> f64 {
        let mut cache = Cache::default();
        let size = f64::from(1_u32 << level);
        self.strata
            .step(self.map, up, rough, height, size, &mut cache)
            .0
    }
}

#[cfg(test)]
mod tests;
