//! The ridged layer of the detail (#295, chosen in #267): crests and creases along the range, so
//! that mountains read crisp from 5 km and from the ground.
//!
//! **What it is.** Three octaves (cells of 102 m, 26 m and 6.4 m) of the gradient noise of #289
//! whose corner vectors are not the table's but the map's: at each lattice corner of an octave's
//! cell, the direction of the ground's slope there (uphill, along the ground, turned by up to
//! 40 degrees by a hash of the corner, so that the crests are not terraces) times a strength from
//! how steep the ground is and how high (none on the plains and below 250 m, all of it on the
//! steep ground above 1.5 km) times a hashed factor of 0.4 to 1 and a sign. The noise of a cell
//! blends `v_c · d_c` like Perlin's, so it varies mostly along the slope, and its zero surfaces
//! (and the creases where it is folded) run along the contours: the range's own axis. The
//! blend is continuous across cells, as every corner has one vector. The direction at a corner is
//! the gradient of the map's bilinear elevation there (`WorldMap::grain_at`), which is continuous
//! between the texels and does not jump at their borders.
//!
//! **The shape** is #289's fold (`noise::fold`, Vanilla's peaks and valleys) of the noise times
//! [`SHARP`]: a sharp crest where the noise is two thirds of the fold's scale and a crease where
//! it is zero, raised by one and halved to lie in `[0, 1]`, so that where the strength is 0 the
//! layer is 0 and meets the plain. Each octave's height is its amplitude (a share of its cell)
//! times that. The octaves' sum is within `[0, REACH]`.
//!
//! **Bounds (ADR 0012).** The noise is within `UNIT_VALUE_BOUND · m` and its gradient within
//! `GRADIENT_BOUND · m / cell` and its Hessian within the bounds of `noise` ("Corner vectors that
//! are not the table's"), where `m` is the longest corner vector of the cell. A box in one cell is
//! bounded by the noise at its centre and the second-order bound from the gradient there, then
//! carried through the fold's range; a box across the face between cells by the value bound over
//! those cells' corners; a wider one by the layer's whole range.
//!
//! **Cost.** A cell's eight corners are eight reads of the map, a few hundred ns each, made once
//! per cell and thread: the cells of a brick are kept in its `Cache`, and the last cells of a
//! thread in a table that the bricks swept one after another share.

use std::cell::RefCell;

use brick_store::VOXELS_PER_METRE;

use crate::noise::{
    GRADIENT_BOUND, UNIT_VALUE_BOUND, blend_cell, blend_cell_d, blend_cell_range,
    centre_plus_gradient, fold, taylor_margin,
};
use crate::world_map::{VOXELS_PER_POINT, WorldMap};
use crate::{corner_value, distance};

/// An octave: its cell in lattice points (a power of two) and its amplitude in Voxels.
#[derive(Clone, Copy)]
pub(super) struct Octave {
    cell: i32,
    amp: f64,
}

/// An octave's amplitude as a share of its cell: the crest to the crease.
const SHARE: f64 = 0.10;

const fn octave(cell: i32) -> Octave {
    Octave {
        cell,
        amp: SHARE * cell as f64 * VOXELS_PER_POINT,
    }
}

pub(super) const OCTAVES: [Octave; 3] = [octave(1024), octave(256), octave(64)];

/// The most the layer raises the ground, in Voxels: the amplitudes' sum.
pub(super) const REACH: f64 = {
    let mut sum = 0.0;
    let mut k = 0;
    while k < OCTAVES.len() {
        sum += OCTAVES[k].amp;
        k += 1;
    }
    sum
};

/// The fold's scale: the noise (within 0.87 of the strength) times this is within `[-1.3, 1.3]`,
/// where the fold stays within `[-1, 1]` (it is `-1` at 0 and at `±4/3`).
const SHARP: f64 = 1.5;

/// The slope (rise over run) below which a corner has no strength and from which it has all of it.
const SLOPE: (f64, f64) = (0.08, 0.40);
/// The height in metres below which a corner has no strength and from which it has all of it.
const HEIGHT_M: (f64, f64) = (250.0, 1500.0);

/// The fewest samples an octave's cell must be for a brick sampled `size` Voxels apart to have
/// it (`detail`'s rule).
const MIN_CELL: f64 = 4.0;

pub(super) fn has(o: Octave, size: f64) -> bool {
    f64::from(o.cell) * VOXELS_PER_POINT >= MIN_CELL * size
}

fn smooth(from: f64, to: f64, x: f64) -> f64 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// A cell of an octave: the vector of each corner (x fastest) and the longest of them, `m`.
#[derive(Clone, Copy)]
pub(super) struct Cell {
    v: [[f64; 3]; 8],
    m: f64,
}

/// The vector of the corner at the lattice point `corner`: see the module documentation.
fn corner_vector(seed: u64, corner: [i32; 3], map: &WorldMap) -> [f64; 3] {
    let direction = corner.map(f64::from);
    let length = distance(direction);
    if length < 1.0 {
        return [0.0; 3];
    }
    let grain = map.grain_at(direction);
    let steepness = distance(grain.slope);
    let strength = smooth(SLOPE.0, SLOPE.1, steepness)
        * smooth(HEIGHT_M.0, HEIGHT_M.1, grain.elevation / VOXELS_PER_METRE);
    if strength == 0.0 {
        return [0.0; 3];
    }
    let h = |k: u64| corner_value(seed ^ k.wrapping_mul(0x9e37_79b9_7f4a_7c15), corner);
    let up = direction.map(|c| c / length);
    let uphill = grain.slope.map(|c| c / steepness);
    let side = cross(up, uphill);
    let turn = (2.0 * h(1) - 1.0) * 0.84;
    let axis: [f64; 3] = std::array::from_fn(|k| uphill[k] + turn * side[k]);
    let along = distance(axis);
    let sign = if h(3) < 0.5 { -1.0 } else { 1.0 };
    let scale = strength * (0.4 + 0.6 * h(2)) * sign / along;
    axis.map(|c| c * scale)
}

fn make_cell(seed: u64, k: usize, idx: [i32; 3], map: &WorldMap) -> Cell {
    let cell = OCTAVES[k].cell;
    let v: [[f64; 3]; 8] = std::array::from_fn(|i| {
        let corner = std::array::from_fn(|a| (idx[a] + ((i >> a) & 1) as i32).wrapping_mul(cell));
        corner_vector(seed ^ (k as u64 + 1), corner, map)
    });
    // A corner vector is within 1 up to rounding: allow for it in the bounds.
    let m = v.iter().map(|&c| distance(c)).fold(0.0, f64::max) * (1.0 + 1e-12);
    Cell { v, m }
}

/// The cells that a thread made last, shared by the bricks it makes one after another: a table
/// per octave indexed by the cell's hash, each entry of the map (`WorldMap::uid`), the layer's seed
/// and the cell.
const KEPT: usize = 64;

type Kept = [Vec<Option<(u64, u64, [i32; 3], Cell)>>; OCTAVES.len()];

thread_local! {
    static CELLS: RefCell<Kept> = RefCell::new(std::array::from_fn(|_| vec![None; KEPT]));
}

/// The cell `idx` of octave `k`, from this thread's table or made.
fn kept_cell(seed: u64, k: usize, idx: [i32; 3], map: &WorldMap) -> Cell {
    let slot = (idx[0].wrapping_mul(73_856_093)
        ^ idx[1].wrapping_mul(19_349_663)
        ^ idx[2].wrapping_mul(83_492_791)) as u32 as usize
        % KEPT;
    let uid = map.uid();
    CELLS.with(|cells| {
        let mut cells = cells.borrow_mut();
        if let Some((u, sd, i, cell)) = cells[k][slot]
            && u == uid
            && sd == seed
            && i == idx
        {
            return cell;
        }
        let cell = make_cell(seed, k, idx, map);
        cells[k][slot] = Some((uid, seed, idx, cell));
        cell
    })
}

/// A brick's own last cell of each octave, so that its Voxels do not look in the table.
#[derive(Default)]
pub(super) struct Cache([Option<([i32; 3], Cell)>; OCTAVES.len()]);

/// The ridged layer of one Planet.
#[derive(Clone, Copy, Debug)]
pub(super) struct Ridged {
    seed: u64,
}

impl Ridged {
    pub fn new(seed: u64) -> Ridged {
        Ridged {
            seed: seed ^ 0x51ed_270b_4e5c_9a3d,
        }
    }

    /// The layer's height at the lattice point `at`, in Voxels, in `[0, REACH]`, for a brick
    /// sampled `size` Voxels apart.
    pub fn height(&self, at: [i32; 3], size: f64, map: &WorldMap, cache: &mut Cache) -> f64 {
        let mut total = 0.0;
        for (k, o) in OCTAVES.into_iter().enumerate() {
            if !has(o, size) {
                continue;
            }
            let shift = o.cell.trailing_zeros();
            let idx = at.map(|p| p >> shift);
            let cell = match &cache.0[k] {
                Some((kept, cell)) if *kept == idx => *cell,
                _ => {
                    let cell = kept_cell(self.seed, k, idx, map);
                    cache.0[k] = Some((idx, cell));
                    cell
                }
            };
            if cell.m == 0.0 {
                continue;
            }
            let inverse = 1.0 / f64::from(o.cell);
            let f = at.map(|p| f64::from(p & (o.cell - 1)) * inverse);
            total += o.amp * shape(blend_cell(&cell.v, f));
        }
        total
    }

    /// Bounds `(lowest, highest)` on [`Ridged::height`] at every lattice point of the box from
    /// `low` to `high`, for a brick sampled `size` Voxels apart.
    pub fn bounds(&self, low: [i32; 3], high: [i32; 3], size: f64, map: &WorldMap) -> (f64, f64) {
        let (mut lo, mut hi) = (0.0, 0.0);
        for (k, o) in OCTAVES.into_iter().enumerate() {
            if !has(o, size) {
                continue;
            }
            let (a, b) = self.octave_bounds(k, low, high, map);
            lo += o.amp * a;
            hi += o.amp * b;
        }
        (lo, hi)
    }

    /// Bounds on octave `k`'s [`shape`], in `[0, 1]`, over the box: a box across the face between
    /// two cells along an axis is cut there into up to eight, each in one cell, and the bounds
    /// joined (the points are lattice points, so each is in one of the pieces).
    fn octave_bounds(&self, k: usize, low: [i32; 3], high: [i32; 3], map: &WorldMap) -> (f64, f64) {
        let o = OCTAVES[k];
        let shift = o.cell.trailing_zeros();
        let (first, last) = (low.map(|p| p >> shift), high.map(|p| p >> shift));
        if (0..3).any(|a| last[a] - first[a] > 1) {
            return (0.0, 1.0);
        }
        let pieces = |a: usize| {
            if first[a] == last[a] {
                [Some((low[a], high[a])), None]
            } else {
                let face = last[a] << shift;
                [Some((low[a], face - 1)), Some((face, high[a]))]
            }
        };
        let (xs, ys, zs) = (pieces(0), pieces(1), pieces(2));
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for x in xs.into_iter().flatten() {
            for y in ys.into_iter().flatten() {
                for z in zs.into_iter().flatten() {
                    let (a, b) = self.piece_bounds(k, [x.0, y.0, z.0], [x.1, y.1, z.1], map);
                    lo = lo.min(a);
                    hi = hi.max(b);
                }
            }
        }
        (lo, hi)
    }

    /// Bounds on octave `k`'s [`shape`] over a box in one cell: the interval arithmetic of the
    /// cell's blend ([`blend_cell_range`]) and the second-order bound from the noise and its
    /// gradient at the centre, each the tighter where it is, and the value bound of the cell.
    fn piece_bounds(&self, k: usize, low: [i32; 3], high: [i32; 3], map: &WorldMap) -> (f64, f64) {
        let o = OCTAVES[k];
        let shift = o.cell.trailing_zeros();
        let idx = low.map(|p| p >> shift);
        let cell = kept_cell(self.seed, k, idx, map);
        if cell.m == 0.0 {
            return (0.0, 0.0);
        }
        let inverse = 1.0 / f64::from(o.cell);
        let origin = idx.map(|c| f64::from(c) * f64::from(o.cell));
        let at = |p: [i32; 3]| -> [f64; 3] {
            std::array::from_fn(|a| (f64::from(p[a]) - origin[a]) * inverse)
        };
        let (f_lo, f_hi) = (at(low), at(high));
        // The box's centre and half-extents, in fractions of the cell.
        let f: [f64; 3] = std::array::from_fn(|a| (f_lo[a] + f_hi[a]) * 0.5);
        let r: [f64; 3] = std::array::from_fn(|a| (f_hi[a] - f_lo[a]) * 0.5);
        let (n, grad) = blend_cell_d(&cell.v, f);
        let half = distance(r);
        let (l_lo, l_hi) = centre_plus_gradient(n, GRADIENT_BOUND * cell.m, half);
        let t = taylor_margin(grad, r, cell.m);
        let slack = 1e-9 * (1.0 + n.abs());
        let (i_lo, i_hi) = blend_cell_range(&cell.v, f_lo, f_hi);
        let reach = UNIT_VALUE_BOUND * cell.m * (1.0 + 1e-9);
        let lo = l_lo.max(n - t - slack).max(i_lo).max(-reach);
        let hi = l_hi.min(n + t + slack).min(i_hi).min(reach);
        shape_range(lo, hi)
    }
}

/// An octave's height as a share of its amplitude, from its noise `n`: the fold of `SHARP · n`,
/// from `[-1, 1]` to `[0, 1]`.
fn shape(n: f64) -> f64 {
    (fold(SHARP * n) + 1.0) * 0.5
}

/// The least and greatest [`shape`] of a noise within `[lo, hi]`. The fold is linear between its
/// kinks at 0 and `±2/3`, so the extremes are at the ends and the kinks inside.
fn shape_range(lo: f64, hi: f64) -> (f64, f64) {
    let (a, b) = (SHARP * lo, SHARP * hi);
    let (mut least, mut greatest) = (fold(a).min(fold(b)), fold(a).max(fold(b)));
    for kink in [-2.0 / 3.0, 0.0, 2.0 / 3.0] {
        if a < kink && kink < b {
            least = least.min(fold(kink));
            greatest = greatest.max(fold(kink));
        }
    }
    (
        ((least + 1.0) * 0.5 - 1e-12).max(0.0),
        ((greatest + 1.0) * 0.5 + 1e-12).min(1.0),
    )
}

/// The most the layer raises the ground over the whole Planet, for a brick sampled `size` apart.
pub(super) fn whole(size: f64) -> f64 {
    OCTAVES
        .into_iter()
        .filter(|&o| has(o, size))
        .map(|o| o.amp)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_map::TEST_RADIUS;

    /// Lattice points of the test Planet's sea level from the centre.
    const SEA_POINTS: f64 = TEST_RADIUS as f64 / VOXELS_PER_POINT;

    fn map() -> WorldMap {
        WorldMap::for_tests(4)
    }

    /// Lattice points across the test Planet: hashed directions, some in the mountains.
    fn points(count: i32) -> impl Iterator<Item = [i32; 3]> {
        (0..count).map(|k| {
            let d = [
                k * 37 % 1009 - 504,
                k * 53 % 1013 - 506,
                k * 71 % 1019 - 509,
            ]
            .map(f64::from);
            let len = distance(d);
            d.map(|c| (c / len * SEA_POINTS) as i32)
        })
    }

    /// The layer's bounds over hashed boxes of every width hold at every lattice point sampled
    /// in them, in every octave, and the layer is somewhere there (the test is not empty).
    #[test]
    fn the_bounds_over_a_box_hold_at_every_lattice_point_and_the_layer_is_there() {
        let map = map();
        let ridged = Ridged::new(11);
        let (mut mountains, mut checked, mut decided) = (0, 0, 0);
        for (n, low) in points(1_500).enumerate() {
            let width = [3, 7, 31, 90, 300, 1_000, 3_000][n % 7];
            let high = low.map(|l| l + width);
            let size = if n % 5 == 0 { 8.0 } else { 1.0 };
            let (lo, hi) = ridged.bounds(low, high, size, &map);
            assert!(
                0.0 <= lo && lo <= hi && hi <= whole(size) + 1e-6,
                "{lo} {hi}"
            );
            decided += i32::from(hi - lo < 1e-9);
            mountains += i32::from(hi > 0.0);
            let stride = (width / 12).max(1) as usize;
            let mut cache = Cache::default();
            for x in (low[0]..=high[0]).step_by(stride) {
                for y in (low[1]..=high[1]).step_by(stride) {
                    for z in (low[2]..=high[2]).step_by(stride) {
                        let h = ridged.height([x, y, z], size, &map, &mut cache);
                        assert!(
                            lo - 1e-6 <= h && h <= hi + 1e-6,
                            "{low:?} {width} {size}: {lo} {h} {hi}"
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert!(mountains > 100 && checked > 50_000, "{mountains} {checked}");
        assert!(decided > 100, "{decided} boxes decided of 1 500");
    }

    /// Where the map is a plain the layer is nothing, and it is continuous across the faces of
    /// an octave's cells, which share their corners' vectors.
    #[test]
    fn the_layer_is_continuous_and_there_is_none_on_the_plain() {
        let map = map();
        let ridged = Ridged::new(11);
        let mut cache = Cache::default();
        let (mut worst, mut seen, mut flat) = (0.0f64, 0, 0);
        for at in points(600) {
            let h0 = ridged.height(at, 1.0, &map, &mut cache);
            seen += i32::from(h0 > 0.0);
            flat += i32::from(h0 == 0.0);
            for a in 0..3 {
                let mut next = at;
                next[a] += 1;
                let h1 = ridged.height(next, 1.0, &map, &mut cache);
                worst = worst.max((h1 - h0).abs());
            }
        }
        // One lattice point (10 cm) across the finest octave's cell of 6.4 m moves a crest of 12.8
        // Voxels by a gradient of at most the noise's bound over its cell.
        let finest = OCTAVES[2];
        let limit = (SHARP * GRADIENT_BOUND / f64::from(finest.cell) * finest.amp)
            + (SHARP * GRADIENT_BOUND / f64::from(OCTAVES[1].cell) * OCTAVES[1].amp)
            + (SHARP * GRADIENT_BOUND / f64::from(OCTAVES[0].cell) * OCTAVES[0].amp);
        assert!(worst <= limit, "{worst} {limit}");
        assert!(seen > 20 && flat > 20, "{seen} {flat}");
    }

    /// The layer is the same whatever the brick's cache holds and whatever thread asks.
    #[test]
    fn the_height_does_not_depend_on_the_cache_or_the_thread() {
        let map = map();
        let ridged = Ridged::new(11);
        let ats: Vec<[i32; 3]> = points(300).collect();
        let fresh: Vec<f64> = ats
            .iter()
            .map(|&at| ridged.height(at, 1.0, &map, &mut Cache::default()))
            .collect();
        let mut shared = Cache::default();
        let (map, ridged_ref) = (&map, &ridged);
        let threads: Vec<Vec<f64>> = std::thread::scope(|scope| {
            (0..4)
                .map(|t| {
                    let ats = &ats;
                    scope.spawn(move || {
                        ats.iter()
                            .rev()
                            .cycle()
                            .skip(t * 7)
                            .take(ats.len())
                            .map(|&at| ridged_ref.height(at, 1.0, map, &mut Cache::default()))
                            .collect()
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|h| h.join().unwrap())
                .collect()
        });
        for (t, got) in threads.iter().enumerate() {
            for (i, h) in got.iter().enumerate() {
                let at = (ats.len() - 1 + ats.len() - (i + t * 7) % ats.len()) % ats.len();
                assert_eq!(h.to_bits(), fresh[at].to_bits());
            }
        }
        for (&at, &h) in ats.iter().zip(&fresh) {
            assert_eq!(
                ridged.height(at, 1.0, map, &mut shared).to_bits(),
                h.to_bits()
            );
        }
    }
}
