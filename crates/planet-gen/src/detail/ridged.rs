//! The ridged layer of the detail (#295, chosen in #267): crests and creases along the range, so
//! that mountains read crisp from 5 km and from the ground.
//!
//! **What it is.** Up to five octaves (cells of 410 m, 102 m, 26 m, 6.4 m and 1.6 m: a preset of
//! the relief's drama, #383, gives each its share, and leaves out what it gives 0, see
//! [`crate::world_map::drama`]) of the gradient noise of #289
//! whose corner vectors are not the table's but the map's: at each lattice corner of an octave's
//! cell, the direction of the ground's slope there (uphill, along the ground, turned by up to
//! 40 degrees by a hash of the corner, so that the crests are not terraces) times a strength from
//! how steep the ground is and how high (a preset's: with today's, none on the plains and below
//! 250 m, all of it on the steep ground above 1.5 km; the stronger presets have all of it from a
//! lower slope and height) times a hashed factor of 0.4 to 1 and a sign. The noise of a cell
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
//! **Reach.** The octaves' amplitudes' sum is within [`REACH`], which is the strongest preset's, so
//! that the Planet's radii and the shortcuts' reach are the same whatever the preset; a preset's own
//! [`whole`] is its sum.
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
use crate::world_map::drama::{self, Look, RIDGED_CELLS};
use crate::world_map::warp::Warp;
use crate::world_map::{VOXELS_PER_POINT, WorldMap};
use crate::{corner_value, distance};

/// An octave: its cell in lattice points (a power of two) and its amplitude in Voxels (0: the
/// preset leaves it out).
#[derive(Clone, Copy)]
pub(super) struct Octave {
    cell: i32,
    amp: f64,
}

/// The octaves of the preset `look`: each amplitude is its share of its cell.
fn octaves(look: &Look) -> [Octave; RIDGED_CELLS.len()] {
    std::array::from_fn(|k| Octave {
        cell: RIDGED_CELLS[k],
        amp: look.ridged_share[k] * f64::from(RIDGED_CELLS[k]) * VOXELS_PER_POINT,
    })
}

/// The most the layer raises the ground of any preset, in Voxels: the strongest's amplitudes'
/// sum ([`drama::RIDGED_REACH`]).
pub(super) const REACH: f64 = drama::RIDGED_REACH;

/// The fold's scale: the noise (within 0.87 of the strength) times this is within `[-1.3, 1.3]`,
/// where the fold stays within `[-1, 1]` (it is `-1` at 0 and at `±4/3`).
const SHARP: f64 = 1.5;

/// The fewest samples an octave's cell must be for a brick sampled `size` Voxels apart to have
/// it (`detail`'s rule).
const MIN_CELL: f64 = 4.0;

fn has(o: Octave, size: f64) -> bool {
    o.amp > 0.0 && f64::from(o.cell) * VOXELS_PER_POINT >= MIN_CELL * size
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
pub(crate) fn corner_vector(seed: u64, corner: [i32; 3], map: &WorldMap, size: f64) -> [f64; 3] {
    let look = map.drama().look();
    let direction = corner.map(f64::from);
    let length = distance(direction);
    if length < 1.0 {
        return [0.0; 3];
    }
    let grain = map.grain_at_sized(direction, size);
    let steepness = distance(grain.slope);
    let strength = smooth(look.ridged_slope.0, look.ridged_slope.1, steepness)
        * smooth(
            look.ridged_height_m.0,
            look.ridged_height_m.1,
            grain.elevation / VOXELS_PER_METRE,
        );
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

/// The corner vectors that a thread made last: a cell shares each of its corners with seven
/// others, so the cells of the bricks swept one after another find most of theirs here. Direct
/// mapped by the corner's hash; each entry has the map's `uid`, the seed (of the layer and the
/// octave), the number of warp octaves the Voxels' size keeps, the corner and its vector.
const KEPT_CORNERS: usize = 8192;

type KeptCorner = Option<(u64, u64, u64, [i32; 3], [f64; 3])>;

thread_local! {
    static CORNERS: RefCell<Vec<KeptCorner>> = RefCell::new(vec![None; KEPT_CORNERS]);
}

/// [`corner_vector`] from this thread's table, or made.
fn kept_corner_vector(seed: u64, corner: [i32; 3], map: &WorldMap, size: f64) -> [f64; 3] {
    let slot = (corner[0].wrapping_mul(73_856_093)
        ^ corner[1].wrapping_mul(19_349_663)
        ^ corner[2].wrapping_mul(83_492_791)
        ^ (seed as i32).wrapping_mul(40_503)) as u32 as usize
        % KEPT_CORNERS;
    let uid = map.uid();
    let bits = Warp::kept(size) as u64;
    CORNERS.with(|corners| {
        let mut corners = corners.borrow_mut();
        if let Some((u, sd, sz, c, vector)) = corners[slot]
            && u == uid
            && sd == seed
            && sz == bits
            && c == corner
        {
            return vector;
        }
        let vector = corner_vector(seed, corner, map, size);
        corners[slot] = Some((uid, seed, bits, corner, vector));
        vector
    })
}

fn make_cell(seed: u64, k: usize, idx: [i32; 3], map: &WorldMap, size: f64) -> Cell {
    let cell = RIDGED_CELLS[k];
    let v: [[f64; 3]; 8] = std::array::from_fn(|i| {
        let corner = std::array::from_fn(|a| (idx[a] + ((i >> a) & 1) as i32).wrapping_mul(cell));
        kept_corner_vector(seed ^ (k as u64 + 1), corner, map, size)
    });
    // A corner vector is within 1 up to rounding: allow for it in the bounds.
    let m = v.iter().map(|&c| distance(c)).fold(0.0, f64::max) * (1.0 + 1e-12);
    Cell { v, m }
}

/// The cells that a thread made last, shared by the bricks it makes one after another: a table
/// per octave indexed by the cell's hash, each entry of the map (`WorldMap::uid`), the layer's seed
/// and the cell.
const KEPT: usize = 512;

type Kept = [Vec<Option<(u64, u64, u64, [i32; 3], Cell)>>; RIDGED_CELLS.len()];

thread_local! {
    static CELLS: RefCell<Kept> = RefCell::new(std::array::from_fn(|_| vec![None; KEPT]));
}

/// The cell `idx` of octave `k` of `cells`, from this thread's table or made, passed to `f` by
/// reference, for Voxels `size` wide: the warp of the shared map (`WorldMap::grain_at_sized`)
/// depends on the Voxels' size only by the octaves it keeps ([`Warp::kept`]), so their number is
/// part of the table's key. The table is borrowed once for a bounds pass.
fn with_cell_in<T>(
    cells: &mut Kept,
    seed: u64,
    k: usize,
    idx: [i32; 3],
    map: &WorldMap,
    size: f64,
    f: impl FnOnce(&Cell) -> T,
) -> T {
    let slot = (idx[0].wrapping_mul(73_856_093)
        ^ idx[1].wrapping_mul(19_349_663)
        ^ idx[2].wrapping_mul(83_492_791)) as u32 as usize
        % KEPT;
    let uid = map.uid();
    let bits = Warp::kept(size) as u64;
    if let Some((u, sd, sz, i, cell)) = &cells[k][slot]
        && *u == uid
        && *sd == seed
        && *sz == bits
        && *i == idx
    {
        return f(cell);
    }
    let cell = make_cell(seed, k, idx, map, size);
    cells[k][slot] = Some((uid, seed, bits, idx, cell));
    f(&cells[k][slot].as_ref().expect("just stored").4)
}

/// The cell `idx` of octave `k`, from this thread's table or made, for Voxels `size` wide.
fn kept_cell(seed: u64, k: usize, idx: [i32; 3], map: &WorldMap, size: f64) -> Cell {
    CELLS.with(|cells| {
        with_cell_in(&mut cells.borrow_mut(), seed, k, idx, map, size, |cell| {
            *cell
        })
    })
}

/// A brick's own last cell of each octave, so that its Voxels do not look in the table. A cache
/// may outlive a Planet (the Plants' is a thread's), so each cell is kept with its map's
/// [`WorldMap::uid`]. And the sum of the first two octaves at a point that [`Ridged::bounds_near`]
/// worked out, which [`Ridged::height`] at the same point starts from.
#[derive(Default)]
pub(super) struct Cache {
    cells: [Option<(u64, [i32; 3], Cell)>; RIDGED_CELLS.len()],
    near: Option<(u64, u64, [i32; 3], f64)>,
}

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
        // The long octaves that the bounds at this point already summed are the same terms in
        // the same order.
        let (mut total, skip) = match cache.near {
            Some((uid, seed, at_kept, sum))
                if size == 1.0 && uid == map.uid() && seed == self.seed && at_kept == at =>
            {
                (sum, 2)
            }
            _ => (0.0, 0),
        };
        for (k, o) in octaves(map.drama().look()).into_iter().enumerate() {
            if k < skip || !has(o, size) {
                continue;
            }
            let shift = o.cell.trailing_zeros();
            let idx = at.map(|p| p >> shift);
            let cell = match &cache.cells[k] {
                Some((uid, kept, cell)) if *uid == map.uid() && *kept == idx => *cell,
                _ => {
                    let cell = kept_cell(self.seed, k, idx, map, size);
                    cache.cells[k] = Some((map.uid(), idx, cell));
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

    /// Bounds on [`Ridged::height`] at `at` for Voxels 1 wide: the long octaves as they are,
    /// whose cells neighbouring points share, and the short ones as their extremes.
    pub fn bounds_near(&self, at: [i32; 3], map: &WorldMap, cache: &mut Cache) -> (f64, f64) {
        let (mut total, mut fine) = (0.0, 0.0);
        for (k, o) in octaves(map.drama().look()).into_iter().enumerate() {
            if !has(o, 1.0) {
                continue;
            }
            if k >= 2 {
                fine += o.amp;
                continue;
            }
            let shift = o.cell.trailing_zeros();
            let idx = at.map(|p| p >> shift);
            let cell = match &cache.cells[k] {
                Some((uid, kept, cell)) if *uid == map.uid() && *kept == idx => *cell,
                _ => {
                    let cell = kept_cell(self.seed, k, idx, map, 1.0);
                    cache.cells[k] = Some((map.uid(), idx, cell));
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
        cache.near = Some((map.uid(), self.seed, at, total));
        (total, total + fine)
    }

    /// Bounds `(lowest, highest)` on [`Ridged::height`] at every lattice point of the box from
    /// `low` to `high`, for a brick sampled `size` Voxels apart.
    pub fn bounds(&self, low: [i32; 3], high: [i32; 3], size: f64, map: &WorldMap) -> (f64, f64) {
        CELLS.with(|cells| {
            let mut cells = cells.borrow_mut();
            let (mut lo, mut hi) = (0.0, 0.0);
            for (k, o) in octaves(map.drama().look()).into_iter().enumerate() {
                if !has(o, size) {
                    continue;
                }
                let (a, b) = self.octave_bounds(k, low, high, map, size, &mut cells);
                lo += o.amp * a;
                hi += o.amp * b;
            }
            (lo, hi)
        })
    }

    /// Bounds on octave `k`'s [`shape`], in `[0, 1]`, over the box: a box across the face between
    /// two cells along an axis is cut there into up to eight, each in one cell, and the bounds
    /// joined (the points are lattice points, so each is in one of the pieces).
    fn octave_bounds(
        &self,
        k: usize,
        low: [i32; 3],
        high: [i32; 3],
        map: &WorldMap,
        size: f64,
        cells: &mut Kept,
    ) -> (f64, f64) {
        let o = octaves(map.drama().look())[k];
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
                    let (a, b) =
                        self.piece_bounds(k, [x.0, y.0, z.0], [x.1, y.1, z.1], map, size, cells);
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
    fn piece_bounds(
        &self,
        k: usize,
        low: [i32; 3],
        high: [i32; 3],
        map: &WorldMap,
        size: f64,
        cells: &mut Kept,
    ) -> (f64, f64) {
        let o = octaves(map.drama().look())[k];
        let shift = o.cell.trailing_zeros();
        let idx = low.map(|p| p >> shift);
        let inverse = 1.0 / f64::from(o.cell);
        let origin = idx.map(|c| f64::from(c) * f64::from(o.cell));
        let at = |p: [i32; 3]| -> [f64; 3] {
            std::array::from_fn(|a| (f64::from(p[a]) - origin[a]) * inverse)
        };
        let (f_lo, f_hi) = (at(low), at(high));
        // The box's centre and half-extents, in fractions of the cell.
        let f: [f64; 3] = std::array::from_fn(|a| (f_lo[a] + f_hi[a]) * 0.5);
        let r: [f64; 3] = std::array::from_fn(|a| (f_hi[a] - f_lo[a]) * 0.5);
        with_cell_in(cells, self.seed, k, idx, map, size, |cell| {
            if cell.m == 0.0 {
                return (0.0, 0.0);
            }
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
        })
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

/// The most the layer of the preset `look` raises the ground over the whole Planet, for a brick
/// sampled `size` apart.
pub(super) fn whole(size: f64, look: &Look) -> f64 {
    octaves(look)
        .into_iter()
        .filter(|&o| has(o, size))
        .map(|o| o.amp)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_map::drama::Strength;
    use crate::world_map::{TEST_MAP_SIZE, TEST_RADIUS};
    use std::sync::OnceLock;

    /// Lattice points of the test Planet's sea level from the centre.
    const SEA_POINTS: f64 = TEST_RADIUS as f64 / VOXELS_PER_POINT;

    /// The test Planet's map of each preset of the relief's drama (#383), built once.
    fn maps() -> &'static [(Strength, WorldMap); 3] {
        static MAPS: OnceLock<[(Strength, WorldMap); 3]> = OnceLock::new();
        MAPS.get_or_init(|| {
            Strength::ALL.map(|s| {
                let map =
                    WorldMap::with_drama(4, TEST_MAP_SIZE, TEST_RADIUS, machine::threads(), s).0;
                (s, map)
            })
        })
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
    /// in them, in every octave, at every level (a brick of level `l` is sampled `2^l` Voxels
    /// apart), for every preset of the relief's drama (#383), and the layer is somewhere there (the
    /// test is not empty).
    #[test]
    fn the_bounds_over_a_box_hold_at_every_lattice_point_at_every_level_and_the_layer_is_there() {
        for (strength, map) in maps() {
            bounds_hold(*strength, map);
        }
    }

    fn bounds_hold(strength: Strength, map: &WorldMap) {
        let ridged = Ridged::new(11);
        let look = strength.look();
        let (mut mountains, mut checked, mut decided) = (0, 0, 0);
        for (n, low) in points(1_500).enumerate() {
            let width = [3, 7, 31, 90, 300, 1_000, 3_000][n % 7];
            let high = low.map(|l| l + width);
            // Levels 0 to 10 and the coarsest, every one of them several times.
            let size = f64::from(1u32 << [0, 1, 2, 3, 4, 5, 6, 8, 10][n % 9]);
            let (lo, hi) = ridged.bounds(low, high, size, map);
            assert!(
                0.0 <= lo && lo <= hi && hi <= whole(size, look) + 1e-6,
                "{strength:?} {lo} {hi}"
            );
            decided += i32::from(hi - lo < 1e-9);
            mountains += i32::from(hi > 0.0);
            let stride = (width / 12).max(1) as usize;
            let mut cache = Cache::default();
            for x in (low[0]..=high[0]).step_by(stride) {
                for y in (low[1]..=high[1]).step_by(stride) {
                    for z in (low[2]..=high[2]).step_by(stride) {
                        let h = ridged.height([x, y, z], size, map, &mut cache);
                        assert!(
                            lo - 1e-6 <= h && h <= hi + 1e-6,
                            "{strength:?} {low:?} {width} {size}: {lo} {h} {hi}"
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert!(
            mountains > 100 && checked > 50_000,
            "{strength:?} {mountains} {checked}"
        );
        assert!(
            decided > 100,
            "{strength:?} {decided} boxes decided of 1 500"
        );
    }

    /// [`Ridged::bounds_near`] holds the height at the point it is asked for, for every preset of
    /// the relief's drama: at points across the Planet and at both sides of the faces of every
    /// octave's cells, with one cache shared with the heights (as a Plant's candidates share it),
    /// in ridged country and out of it.
    #[test]
    fn the_bounds_near_a_point_hold_its_height_across_cell_faces_and_in_ridged_country() {
        for (strength, map) in maps() {
            let ridged = Ridged::new(11);
            let (mut cache, mut mountains, mut checked) = (Cache::default(), 0, 0);
            for (n, at) in points(3_000).enumerate() {
                let cell = RIDGED_CELLS[n % RIDGED_CELLS.len()];
                // The point as it is, and at the two sides of a face of a cell, one axis at a time.
                let face = at.map(|p| p.div_euclid(cell) * cell);
                let mut near = vec![at, face, face.map(|p| p - 1)];
                for a in 0..3 {
                    let mut p = at;
                    p[a] = face[a];
                    near.push(p);
                    p[a] -= 1;
                    near.push(p);
                }
                // A run of near points, so that the cache answers for some.
                near.extend((1..6).map(|k| at.map(|p| p + 3 * k)));
                for p in near {
                    let (lo, hi) = ridged.bounds_near(p, map, &mut cache);
                    let h = ridged.height(p, 1.0, map, &mut cache);
                    assert!(
                        0.0 <= lo && lo - 1e-6 <= h && h <= hi + 1e-6,
                        "{strength:?} {p:?}: {lo} {h} {hi}"
                    );
                    assert!(
                        hi <= whole(1.0, strength.look()) + 1e-6,
                        "{strength:?} {hi}"
                    );
                    mountains += i32::from(h > 0.5 * whole(1.0, strength.look()));
                    checked += 1;
                }
            }
            assert!(
                mountains > 100 && checked > 30_000,
                "{strength:?} {mountains} {checked}"
            );
        }
    }

    /// The declared reach is the strongest preset's sum, each preset's own is under it, and a
    /// brick of level 0 has every octave.
    #[test]
    fn the_reach_is_the_strongest_presets_and_every_preset_is_under_it() {
        assert!((whole(1.0, Strength::Strong.look()) - REACH).abs() < 1e-9);
        for s in Strength::ALL {
            assert!(whole(1.0, s.look()) <= REACH + 1e-9, "{s:?}");
            // A coarser brick has fewer octaves, never more.
            let mut last = f64::INFINITY;
            for level in 0..14 {
                let w = whole(f64::from(1u32 << level), s.look());
                assert!(w <= last, "{s:?} {level}");
                last = w;
            }
        }
        // A Voxel is under a lattice point of the finest cell, so level 0 has the finest octave.
        assert!(has(octaves(Strength::Medium.look())[4], 1.0));
        assert!(
            !has(octaves(Strength::Mild.look())[4], 1.0),
            "mild leaves it out"
        );
        assert!(
            !has(octaves(Strength::Mild.look())[0], 1.0),
            "and the widest"
        );
    }

    /// Where the map is a plain the layer is nothing, and it is continuous across the faces of
    /// an octave's cells, which share their corners' vectors.
    #[test]
    fn the_layer_is_continuous_and_there_is_none_on_the_plain() {
        for (strength, map) in maps() {
            continuous_with_no_plain(*strength, map);
        }
    }

    fn continuous_with_no_plain(strength: Strength, map: &WorldMap) {
        let ridged = Ridged::new(11);
        let mut cache = Cache::default();
        let (mut worst, mut seen, mut flat) = (0.0f64, 0, 0);
        for at in points(600) {
            let h0 = ridged.height(at, 1.0, map, &mut cache);
            seen += i32::from(h0 > 0.0);
            flat += i32::from(h0 == 0.0);
            for a in 0..3 {
                let mut next = at;
                next[a] += 1;
                let h1 = ridged.height(next, 1.0, map, &mut cache);
                worst = worst.max((h1 - h0).abs());
            }
        }
        // One lattice point (10 cm) moves each octave's crest by a gradient of at most the noise's
        // bound over its cell: the sum over the preset's octaves.
        let limit: f64 = octaves(strength.look())
            .into_iter()
            .map(|o| SHARP * GRADIENT_BOUND / f64::from(o.cell) * o.amp)
            .sum();
        assert!(worst <= limit, "{strength:?} {worst} {limit}");
        assert!(seen > 20 && flat > 20, "{strength:?} {seen} {flat}");
    }

    /// A cache that served another map answers as a fresh one: a thread's Plant cache outlives a
    /// Planet, and the next Planet asks for the same cells.
    #[test]
    fn a_cache_that_served_another_map_gives_the_same_heights() {
        let maps = maps();
        let ridged = Ridged::new(11);
        let mut shared = Cache::default();
        let mut differ = 0;
        for at in points(300) {
            let mut heights = Vec::new();
            for (strength, map) in maps {
                let fresh = ridged.height(at, 1.0, map, &mut Cache::default());
                let got = ridged.height(at, 1.0, map, &mut shared);
                assert_eq!(got.to_bits(), fresh.to_bits(), "{strength:?} {at:?}");
                heights.push(fresh);
            }
            differ += i32::from(heights.windows(2).any(|w| w[0] != w[1]));
        }
        assert!(differ > 100, "{differ}");
    }

    /// The layer is the same whatever the brick's cache holds and whatever thread asks.
    #[test]
    fn the_height_does_not_depend_on_the_cache_or_the_thread() {
        for (_, map) in maps() {
            the_same_whatever_the_cache_and_the_thread(map);
        }
    }

    fn the_same_whatever_the_cache_and_the_thread(map: &WorldMap) {
        let ridged = Ridged::new(11);
        let ats: Vec<[i32; 3]> = points(300).collect();
        let fresh: Vec<f64> = ats
            .iter()
            .map(|&at| ridged.height(at, 1.0, map, &mut Cache::default()))
            .collect();
        let mut shared = Cache::default();
        let ridged_ref = &ridged;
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
