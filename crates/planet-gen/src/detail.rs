//! Detail at generation (ADR 0008): the ground's shape between the world map's texels (about
//! 240 m) down to a few metres, made per brick from the map's height and a stateless noise of
//! the seed, so that there is nothing to precompute below the texel, no seams, and the same
//! ground on every machine at every level of detail.
//!
//! The ground's height above sea level at a point is the map's elevation there (bilinear between
//! texel centres, see `WorldMap::elevation_at`) plus the *detail*: a sum of octaves of gradient noise (#289's)
//! on the sphere of sea level, in the 10 cm lattice of the map, with cells from 205 m down to
//! 3.2 m. Each octave's amplitude is [`AMPLITUDE`] of its cell, so the ground gets rougher at
//! every scale alike (hills of 10 m on 205 m, rises of 0.2 m on 3 m). The three widest are
//! *ridged* (`2|n| - 1`), which cuts a valley along each line where the noise is zero: the small
//! valleys of the issue. The whole is scaled by how rough the map says the ground is there, which
//! is [`factor`] of the map's height (the sea floor and the lowlands are gentle, the mountains
//! rough) times `0.35 + 0.65 * rough`, where the map's `rough` field is made from the slope
//! (steeper is rougher), the biome (volcanic is jagged, desert smooth) and the drainage (calmer
//! in a valley). Where much water drains the river channels of `rivers` cut the ground (#292; the
//! valley this module cut along the drainage until then is gone) and damp this detail. All the
//! fields are interpolated between texels like the elevation, so the ground is continuous
//! everywhere, over the edges of the cube's faces too.
//!
//! A brick's Voxels of mip `level` are samples `size = 2^level` Voxels apart. An octave whose
//! cell is under [`MIN_CELL`] samples is left out of them: it is under a Voxel's own amplitude,
//! and a coarse Voxel is a sample, not an average. [`Detail::bounds`] gives bounds on the detail
//! over a box that the shortcuts of `planet` rely on (a brick that is all above or all below the
//! ground is not worked out Voxel by Voxel): tight over a few lattice cells,
//! and the whole amplitude where the box is wider (interval arithmetic on each octave's cell, and a
//! second-order bound from the gradient there, for a box in one cell; see `noise_range`).

use std::rc::Rc;

mod ridged;

use brick_store::VOXELS_PER_METRE;

use crate::detail::ridged::Ridged;
use crate::noise::{
    GRADIENT_BOUND, GradientCache, HESSIAN_BOUND, VALUE_BOUND, centre_gradient_hessian,
    centre_plus_gradient, gradient_d, lattice_gradient, lattice_range, lattice_taylor,
};
use crate::rivers::Near;
use crate::world_map::{FieldRange, Fields, VOXELS_PER_POINT, WorldMap};

/// An octave: its cell in lattice points (10 cm, a power of two) and whether it is ridged.
#[derive(Clone, Copy)]
struct Octave {
    cell: i32,
    ridged: bool,
}

const fn octave(cell: i32, ridged: bool) -> Octave {
    Octave { cell, ridged }
}

const OCTAVES: [Octave; 7] = [
    octave(2048, true),
    octave(1024, true),
    octave(512, true),
    octave(256, false),
    octave(128, false),
    octave(64, false),
    octave(32, false),
];

/// An octave's amplitude as a share of its cell.
const AMPLITUDE: f64 = 0.05;

/// The gradient noise of #289 is within `VALUE_BOUND` (about 1.22; the largest found is 1.04), so
/// each octave's noise is scaled by this to be within `[-1, 1]` and the amplitudes are the most an
/// octave moves the ground.
const UNIT: f64 = 1.0 / VALUE_BOUND;

/// An octave's amplitude in Voxels.
const fn amplitude(o: Octave) -> f64 {
    o.cell as f64 * VOXELS_PER_POINT * AMPLITUDE
}

/// How far the ground can be below the map's elevation by a river channel, in Voxels, beyond the
/// detail: the channel's depth and the drop of the water below the Relief (12 m and 8 m at the
/// widest, rounded up to 3 m under the 20 m that the detail already has so that the figure is the
/// 23 m it was with the valley, and the planet's radii do not move).
const CHANNEL: f64 = 3.0 * VOXELS_PER_METRE;

/// The most that the detail and the channels lower the ground from the map's, in Voxels: the
/// amplitudes' sum (20 m) and [`CHANNEL`]. The ridged layer does not lower it.
pub const REACH_DOWN: f64 = {
    let (mut sum, mut k) = (0.0, 0);
    while k < OCTAVES.len() {
        sum += amplitude(OCTAVES[k]);
        k += 1;
    }
    sum + CHANNEL
};

/// The most that the detail, the ridged layer and the channels raise the ground above the map's,
/// in Voxels (ADR 0012's declared reach): [`REACH_DOWN`] and the ridged layer's amplitudes (13.4 m).
pub const REACH: f64 = REACH_DOWN + ridged::REACH;

/// The height in metres below which the ridged layer is not and from which it is whole, at the
/// point (a corner of its cells has its own, higher, ramp): so that a box under it has none.
const RIDGED_FROM_M: (f64, f64) = (150.0, 400.0);

/// How much of the ridged layer is kept where the map's elevation is `elevation` Voxels.
fn ridged_share(elevation: f64) -> f64 {
    let t = ((elevation / VOXELS_PER_METRE - RIDGED_FROM_M.0)
        / (RIDGED_FROM_M.1 - RIDGED_FROM_M.0))
        .clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The fewest samples an octave's cell must be for a brick sampled `size` Voxels apart to have it.
const MIN_CELL: f64 = 4.0;

/// How rough the ground is at the sea floor and in the lowlands, against the mountains' 1.
const CALM: f64 = 0.35;
/// The height above sea level, in Voxels, where the ground is as rough as it gets: 600 m.
const ROUGH_FROM: f64 = 600.0 * VOXELS_PER_METRE;

/// How rough the ground is where the map's elevation is `elevation` Voxels above sea level:
/// `CALM` at and below sea level, rising to 1 at 600 m, never more.
fn factor(elevation: f64) -> f64 {
    CALM + (1.0 - CALM) * (elevation / ROUGH_FROM).clamp(0.0, 1.0)
}

/// How much of the octaves' sum is kept where the map's fields are `elevation` Voxels and `rough`
/// (of 1): `factor` of the height, and from 0.35 of that where the map says the ground is smooth
/// to all of it where it is rough. Rises with both.
fn scale(elevation: f64, rough: f64) -> f64 {
    factor(elevation) * (0.35 + 0.65 * rough)
}

/// Whether a brick sampled `size` Voxels apart has the octave.
fn has(o: Octave, size: f64) -> bool {
    f64::from(o.cell) * VOXELS_PER_POINT >= MIN_CELL * size
}

/// The last lattice cell of each octave and its corner gradients, so that the Voxels of a brick,
/// which nearly always share one, hash its corners once. It only saves work.
///
/// And, for one brick ([`Cache::for_brick`]), the sum of the octaves at the lattice points it was
/// asked for: a Voxel of level 0 is half a lattice point, so the 512 Voxels of a brick are on 125
/// of them, and so are their neighbours', and the Voxel's top is on the lattice point of its middle.
/// The sum is the same with or without it.
#[derive(Default)]
pub(crate) struct Cache {
    corners: [GradientCache; OCTAVES.len()],
    sums: Vec<Option<([i32; 3], f64, f64)>>,
    ridged: ridged::Cache,
    /// The rivers and lakes near the points asked for (#292): for one brick, those that can reach
    /// it (`Some(None)` when none can), made once with its bounds; else those near the last point,
    /// made as it is asked.
    near: Option<Option<Rc<Near>>>,
    for_brick: bool,
}

/// Lattice points whose sums a [`Cache`] keeps.
const SUMS: usize = 256;

impl Cache {
    /// This cache with the rivers and lakes of the brick it is for: `near` is what
    /// [`Near::build`] made for the box that holds its Voxels and their neighbours.
    pub fn with_near(mut self, near: Option<Rc<Near>>) -> Cache {
        self.near = Some(near);
        self.for_brick = true;
        self
    }

    /// The rivers and lakes that can reach `point`, for Voxels `size` apart: the brick's, or those
    /// made for the texels the point is over.
    pub fn near(&mut self, map: &WorldMap, point: [f64; 3], size: f64) -> Option<&Near> {
        if !self.for_brick {
            let covered = matches!(&self.near, Some(Some(n)) if n.covers(map, point, size));
            if !covered {
                self.near = Some(Near::build(map, &[point], size).map(Rc::new));
            }
        }
        self.near.as_ref().and_then(|n| n.as_deref())
    }

    /// The rivers and lakes this cache has, without making any: those of the brick it is for.
    pub fn current_near(&self) -> Option<&Near> {
        self.near.as_ref().and_then(|n| n.as_deref())
    }

    /// A cache for the Voxels of one brick sampled `size` Voxels apart: only those of level 0
    /// (1 apart) share lattice points.
    pub fn for_brick(size: f64) -> Cache {
        Cache {
            sums: if size < VOXELS_PER_POINT {
                vec![None; SUMS]
            } else {
                Vec::new()
            },
            ..Cache::default()
        }
    }
}

/// The detail of one Planet.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Detail {
    seed: u64,
    /// Radius of sea level in lattice points.
    sea: f64,
    ridged: Ridged,
}

/// The salt of octave `k`'s noise.
fn salt(seed: u64, k: usize) -> u64 {
    seed ^ (k as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

/// An octave's value from the noise `n` in `[-1, 1)`: ridged, or as it is.
fn shape(o: Octave, n: f64) -> f64 {
    if o.ridged { 2.0 * n.abs() - 1.0 } else { n }
}

/// The bounds on [`shape`] over noise within `[lo, hi]`.
fn shape_bounds(o: Octave, lo: f64, hi: f64) -> (f64, f64) {
    if !o.ridged {
        return (lo, hi);
    }
    let top = 2.0 * lo.abs().max(hi.abs()) - 1.0;
    let bottom = if lo <= 0.0 && hi >= 0.0 {
        -1.0
    } else {
        2.0 * lo.abs().min(hi.abs()) - 1.0
    };
    (bottom, top)
}

impl Detail {
    /// The detail of the Planet of `seed` whose sea level is `radius` Voxels from the centre.
    pub fn new(seed: u64, radius: i32) -> Detail {
        Detail {
            seed: seed ^ 0x6a09_e667_f3bc_c908,
            sea: f64::from(radius) / VOXELS_PER_POINT,
            ridged: Ridged::new(seed),
        }
    }

    /// The lattice point of the sphere of sea level under `point`, which is `radius` from the
    /// centre.
    fn lattice(&self, point: [f64; 3], radius: f64) -> [i32; 3] {
        let scale = self.sea / radius;
        point.map(|c| (c * scale).round() as i32)
    }

    /// The detail, in Voxels, at `point`, `radius` from the centre (not zero), where the map's
    /// fields are `fields`, in a brick sampled `size` Voxels apart.
    pub fn height(
        &self,
        map: &WorldMap,
        point: [f64; 3],
        radius: f64,
        fields: Fields,
        size: f64,
        cache: &mut Cache,
    ) -> f64 {
        let Fields {
            elevation, rough, ..
        } = fields;
        let at = self.lattice(point, radius);
        let slot = (at[0].wrapping_mul(73_856_093)
            ^ at[1].wrapping_mul(19_349_663)
            ^ at[2].wrapping_mul(83_492_791)) as u32 as usize
            % SUMS;
        let share = ridged_share(elevation);
        if let Some(Some((kept, total, ridge))) = cache.sums.get(slot)
            && *kept == at
        {
            return total * scale(elevation, rough) + ridge * share;
        }
        let mut total = 0.0;
        for (k, (o, cached)) in OCTAVES.into_iter().zip(&mut cache.corners).enumerate() {
            if has(o, size) {
                let n = lattice_gradient(salt(self.seed, k), at, o.cell, cached) * UNIT;
                total += amplitude(o) * shape(o, n);
            }
        }
        // The ridged layer is where the ground is high, at the point and at the corners of its
        // cells, so most of the Planet pays nothing for it.
        let ridge = if share > 0.0 {
            self.ridged.height(at, size, map, &mut cache.ridged)
        } else {
            0.0
        };
        if let Some(kept) = cache.sums.get_mut(slot) {
            *kept = Some((at, total, ridge));
        }
        total * scale(elevation, rough) + ridge * share
    }

    /// Bounds `(lowest, highest)` on [`Detail::height`] at every point in the box that has
    /// `corners` among its corners (the hull of them), for a brick sampled `size` Voxels apart,
    /// where the map's fields are within `fields`.
    pub fn bounds(
        &self,
        map: &WorldMap,
        corners: &[[f64; 3]],
        size: f64,
        fields: FieldRange,
    ) -> (f64, f64) {
        // The scale rises with each field, so its extremes are at the ends.
        let calm = scale(fields.elevation.0, fields.rough.0);
        let rough = scale(fields.elevation.1, fields.rough.1);
        let ((lo, hi), (ridge_lo, ridge_hi)) = self.sum_bounds(map, corners, size, fields);
        let extremes = [lo * calm, lo * rough, hi * calm, hi * rough];
        // The ridged share rises with the height, and the layer is not negative: its least is
        // at the least share and its greatest at the greatest.
        let (share_lo, share_hi) = (
            ridged_share(fields.elevation.0),
            ridged_share(fields.elevation.1),
        );
        (
            extremes.into_iter().fold(f64::INFINITY, f64::min) + ridge_lo * share_lo - SLACK,
            extremes.into_iter().fold(f64::NEG_INFINITY, f64::max) + ridge_hi * share_hi + SLACK,
        )
    }

    /// The box of lattice points that holds the sphere of sea level's points under the box that
    /// has `corners` among its corners; `None` near the centre, where there is none to give.
    fn lattice_box(&self, corners: &[[f64; 3]]) -> Option<([i32; 3], [i32; 3])> {
        // Where the box's points are on the sphere of sea level, in lattice points: the box that
        // holds the corners', and room for the sphere's curve between them and the rounding.
        let mut low = [i32::MAX; 3];
        let mut high = [i32::MIN; 3];
        for &corner in corners {
            let radius = crate::distance(corner);
            // Near the centre the directions of the box's points are not those of its corners.
            if radius < self.sea * VOXELS_PER_POINT / 2.0 {
                return None;
            }
            let at = self.lattice(corner, radius);
            for a in 0..3 {
                low[a] = low[a].min(at[a]);
                high[a] = high[a].max(at[a]);
            }
        }
        let span = (0..3)
            .map(|a| f64::from(high[a] - low[a]))
            .fold(0.0, f64::max);
        // The rounding of a point to its lattice point is monotone, so a point of the box is
        // within the corners' lattice points but for the sphere's curve between them. A box that
        // straddles two coordinate planes at a face's centre bulges across both: the cap over a
        // box `span` wide is `span^2 / (4 sea)` deep, twice what one axis's bulge is.
        let margin = 1 + (span * span / (4.0 * self.sea)).ceil() as i32;
        Some((low.map(|l| l - margin), high.map(|h| h + margin)))
    }

    /// Bounds on the sum of the octaves, before it is scaled, and on the ridged layer's, before its
    /// share of the height.
    fn sum_bounds(
        &self,
        map: &WorldMap,
        corners: &[[f64; 3]],
        size: f64,
        fields: FieldRange,
    ) -> ((f64, f64), (f64, f64)) {
        let Some((low, high)) = self.lattice_box(corners) else {
            return (self.whole(size), (0.0, ridged::whole(size)));
        };
        // None of the layer is under the height where it starts: nothing to read of the map.
        let ridge = if ridged_share(fields.elevation.1) > 0.0 {
            self.ridged.bounds(low, high, size, map)
        } else {
            (0.0, 0.0)
        };
        let (mut lo, mut hi) = (0.0, 0.0);
        for (k, o) in OCTAVES.into_iter().enumerate() {
            if !has(o, size) {
                continue;
            }
            let (n_lo, n_hi) = noise_range(salt(self.seed, k), k, low, high, o.cell);
            let (s_lo, s_hi) = shape_bounds(o, n_lo, n_hi);
            lo += amplitude(o) * s_lo;
            hi += amplitude(o) * s_hi;
        }
        ((lo, hi), ridge)
    }

    /// The bounds over the whole Planet.
    fn whole(&self, size: f64) -> (f64, f64) {
        let sum: f64 = OCTAVES
            .into_iter()
            .filter(|&o| has(o, size))
            .map(amplitude)
            .sum();
        (-sum, sum)
    }
}

/// The cells from which a box is bounded by `lattice_taylor` too: from 128 lattice points, a brick
/// is under 0.04 of one, and the bound is under 1.3 times the box's own variation.
const TAYLOR_FROM: i32 = 128;

/// Bounds on octave `k`'s noise (scaled to `[-1, 1]`) at every lattice point of the box from `low`
/// to `high`, for a cell of `cell` points.
///
/// A box in one cell is bounded by interval arithmetic on the cell's blend
/// ([`lattice_range`]): the width is about the box's own variation, where the second-order bound
/// is two to ten times that for a box a few hundredths of the cell. A box across the face
/// between two cells along an axis is cut there into up to eight, each in one cell, and the
/// bounds joined (the points are lattice points, so each is in one of the pieces). A box across
/// more cells than two along an axis is bounded from its centre: the noise there plus and minus
/// the greatest gradient anywhere times the half-diagonal, or the second-order bound from the
/// gradient there and the greatest Hessian, the tighter of each end ([`noise`]'s "Proven
/// bounds"), and never beyond the noise's own range.
fn noise_range(seed: u64, k: usize, low: [i32; 3], high: [i32; 3], cell: i32) -> (f64, f64) {
    thread_local! {
        static KEPT: std::cell::RefCell<[GradientCache; OCTAVES.len()]> =
            std::cell::RefCell::new([GradientCache::default(); OCTAVES.len()]);
    }
    let shift = cell.trailing_zeros();
    let (first, last) = (low.map(|l| l >> shift), high.map(|h| h >> shift));
    if (0..3).any(|a| last[a] - first[a] > 1) {
        return wide_range(seed, low, high, cell);
    }
    // The pieces along each axis: the box's span, or the two sides of the face between two cells.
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
    KEPT.with(|kept| {
        let cache = &mut kept.borrow_mut()[k];
        for x in xs.into_iter().flatten() {
            for y in ys.into_iter().flatten() {
                for z in zs.into_iter().flatten() {
                    let (from, to) = ([x.0, y.0, z.0], [x.1, y.1, z.1]);
                    let (mut a, mut b) =
                        lattice_range(seed, from, to, cell, cache).expect("a piece is in one cell");
                    // A small share of a cell: the second-order bound, which is the tighter.
                    if cell >= TAYLOR_FROM
                        && let Some((c, d)) = lattice_taylor(seed, from, to, cell, cache)
                    {
                        (a, b) = (a.max(c), b.min(d));
                    }
                    lo = lo.min(a);
                    hi = hi.max(b);
                }
            }
        }
    });
    ((lo * UNIT).max(-1.0), (hi * UNIT).min(1.0))
}

/// [`noise_range`] for a box from its centre: see there.
fn wide_range(seed: u64, low: [i32; 3], high: [i32; 3], cell: i32) -> (f64, f64) {
    let inverse = 1.0 / f64::from(cell);
    let (low, high) = (low.map(f64::from), high.map(f64::from));
    let centre: [f64; 3] = std::array::from_fn(|a| (low[a] + high[a]) * 0.5 * inverse);
    let half = (0..3)
        .map(|a| (high[a] - low[a]) * (high[a] - low[a]))
        .sum::<f64>()
        .sqrt()
        * 0.5
        * inverse;
    let (value, gradient) = gradient_d(seed, centre);
    let (first_lo, first_hi) = centre_plus_gradient(value, GRADIENT_BOUND, half);
    let (second_lo, second_hi) = centre_gradient_hessian(value, gradient, HESSIAN_BOUND, half);
    let lo = first_lo.max(second_lo) * UNIT;
    let hi = first_hi.min(second_hi) * UNIT;
    (lo.max(-1.0), hi.min(1.0))
}

/// Room for the rounding of the sums in the bounds.
const SLACK: f64 = 1e-6;

#[cfg(test)]
mod tests {
    use super::*;

    const SEA: i32 = 800_000;

    fn map() -> WorldMap {
        WorldMap::for_tests(4)
    }

    /// Hashed boxes of lattice points, from 3 to 3 000 wide, in cells of every octave's size: the
    /// noise at every lattice point of the box is within the range, and the range is within the
    /// noise's own.
    #[test]
    fn the_noise_range_over_a_box_holds_at_every_lattice_point() {
        let mut checked = 0;
        for (k, o) in OCTAVES.into_iter().enumerate() {
            let seed = salt(9, k);
            for n in 0..40i32 {
                let h = |m: i32| (n * 7919 + m * 104_729) % 8_191 - 4_095;
                let width = [3, 7, 31, 90, 300, 3_000][n as usize % 6];
                let low = [h(1), h(2), h(3)];
                let high = low.map(|l| l + width);
                // Sample the box's lattice points on a stride (every one for the small boxes).
                let stride = (width / 40).max(1) as usize;
                let (lo, hi) = noise_range(seed, k, low, high, o.cell);
                assert!(-1.0 <= lo && hi <= 1.0 && lo <= hi);
                let mut cache = GradientCache::default();
                for x in (low[0]..=high[0]).step_by(stride) {
                    for y in (low[1]..=high[1]).step_by(stride) {
                        for z in (low[2]..=high[2]).step_by(stride) {
                            let v = lattice_gradient(seed, [x, y, z], o.cell, &mut cache) * UNIT;
                            assert!(lo <= v && v <= hi, "octave {k} {low:?} {width}: {v}");
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert!(checked > 100_000, "{checked}");
    }

    #[test]
    fn the_amplitudes_sum_to_twenty_metres_and_the_channels_are_three_more() {
        let ridged = ridged::REACH / VOXELS_PER_METRE;
        assert!((ridged - 13.44).abs() < 0.01, "{ridged}");
        assert!(
            (REACH / VOXELS_PER_METRE - 23.32 - ridged).abs() < 0.01,
            "{REACH}"
        );
    }

    #[test]
    fn each_field_shapes_the_detail_the_way_it_is_said_to() {
        let detail = Detail::new(5, SEA);
        let at = [f64::from(SEA) + 1.0, 4_000.0, 9_000.0];
        let radius = crate::distance(at);
        let fields = |elevation, rough, drainage| Fields {
            elevation,
            rough,
            drainage,
        };
        let map = map();
        let h = |f: Fields| detail.height(&map, at, radius, f, 1.0, &mut Cache::default());
        // Rougher ground (from slope or biome) is moved more, either way.
        let (smooth, rough) = (h(fields(30_000.0, 0.0, 0.0)), h(fields(30_000.0, 1.0, 0.0)));
        assert!(
            smooth.abs() <= rough.abs() + 1e-9 && smooth != rough,
            "{smooth} {rough}"
        );
        // The drainage does not move the detail: the channels of `rivers` cut for it (#292).
        assert_eq!(h(fields(30_000.0, 0.5, 0.0)), h(fields(30_000.0, 0.5, 1.0)));
        // Higher ground is rougher: the same noise, scaled up.
        let (low, high) = (h(fields(0.0, 0.5, 0.0)), h(fields(30_000.0, 0.5, 0.0)));
        assert!(low.abs() < high.abs(), "{low} {high}");
    }

    /// Points on the ground's sphere, and boxes of Voxels at them.
    fn points() -> impl Iterator<Item = [f64; 3]> {
        (0..300).map(|k: i32| {
            let d = [k * 37 % 101 - 50, k * 53 % 103 - 51, k * 71 % 107 - 53].map(f64::from);
            let len = crate::distance(d);
            d.map(|c| c / len * f64::from(SEA))
        })
    }

    #[test]
    fn the_height_is_within_its_bounds_everywhere_in_a_box() {
        let detail = Detail::new(9, SEA);
        let map = map();
        for (n, centre) in points().enumerate() {
            for (width, size) in [
                (7.0, 1.0),
                (63.0, 8.0),
                (1000.0, 1.0),
                (3_500.0, 1.0),
                (60_000.0, 1.0),
            ] {
                let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
                    std::array::from_fn(|a| centre[a] + if i >> a & 1 == 0 { 0.0 } else { width })
                });
                for (elevation, rough, drainage) in [
                    ((-300.0, 100.0), (0.0, 1.0), (0.0, 1.0)),
                    ((0.0, 5_000.0), (0.2, 0.6), (0.3, 0.9)),
                    ((-200.0, -100.0), (0.5, 0.5), (0.0, 0.0)),
                    ((1_000.0, 3_000.0), (0.0, 1.0), (0.5, 0.5)),
                ] {
                    let range = FieldRange {
                        elevation,
                        rough,
                        drainage,
                    };
                    let (low, high) = detail.bounds(&map, &corners, size, range);
                    assert!(low <= high);
                    for k in 0..27 {
                        let at: [f64; 3] = std::array::from_fn(|a| {
                            centre[a] + width * f64::from(k / 3i32.pow(a as u32) % 3) / 2.0
                        });
                        let radius = crate::distance(at);
                        for t in [0.0, 0.5, 1.0] {
                            let mix = |(a, b): (f64, f64)| a + (b - a) * t;
                            let fields = Fields {
                                elevation: mix(elevation),
                                rough: mix(rough),
                                drainage: mix(drainage),
                            };
                            let h = detail.height(
                                &map,
                                at,
                                radius,
                                fields,
                                size,
                                &mut Cache::default(),
                            );
                            assert!(
                                (low..=high).contains(&h),
                                "{n} {width} {range:?}: {low} {h} {high}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// The box of lattice points holds every point of a box across a face's centre, 3 000 to
    /// 4 000 Voxels wide at the test Planet's radius (the bulge there is across two axes: with
    /// the margin of one axis, `span^2 / (8 sea)`, a point of the box falls outside it).
    #[test]
    fn the_lattice_box_holds_every_point_of_a_box_across_the_centre_of_a_face() {
        let detail = Detail::new(0, SEA);
        let sea = f64::from(SEA);
        let mut worst = 0;
        for width in [3_000.0, 3_500.0, 4_000.0, 8_192.0] {
            for lift in [0.0, 0.5, 1.0] {
                for face in 0..3 {
                    let at = |u: f64, v: f64, w: f64| {
                        let mut p = [0.0; 3];
                        p[face] = sea - width * lift + w;
                        p[(face + 1) % 3] = u - width / 2.0;
                        p[(face + 2) % 3] = v - width / 2.0;
                        p
                    };
                    let corners: Vec<[f64; 3]> = (0..8)
                        .map(|i| {
                            let c = |bit: i32| width * f64::from(i >> bit & 1);
                            at(c(0), c(1), c(2))
                        })
                        .collect();
                    let (low, high) = detail.lattice_box(&corners).unwrap();
                    for i in 0..=32 {
                        for j in 0..=32 {
                            for w in [0.0, width] {
                                let p =
                                    at(width * f64::from(i) / 32.0, width * f64::from(j) / 32.0, w);
                                let held = detail.lattice(p, crate::distance(p));
                                for a in 0..3 {
                                    worst = worst.max(low[a] - held[a]).max(held[a] - high[a]);
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(worst <= 0, "{worst} lattice points outside the box");
    }

    #[test]
    fn a_small_box_has_tight_bounds_and_the_whole_planets_are_the_amplitudes() {
        let detail = Detail::new(3, SEA);
        let map = map();
        let centre = [f64::from(SEA), 100.0, 100.0];
        let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
            std::array::from_fn(|a| centre[a] + if i >> a & 1 == 0 { 0.0 } else { 7.0 })
        });
        let still = |elevation: f64, rough: f64, drainage: f64| FieldRange {
            elevation: (elevation, elevation),
            rough: (rough, rough),
            drainage: (drainage, drainage),
        };
        let (low, high) = detail.bounds(&map, &corners, 1.0, still(10_000.0, 1.0, 0.0));
        assert!(high - low < 30.0 * VOXELS_PER_METRE, "{low} {high}");
        let wide = [[0.0, 0.0, 1.0], [f64::from(SEA) * 2.0, 0.0, 1.0]];
        let (low, high) = detail.bounds(&map, &wide, 1.0, still(50_000.0, 1.0, 1.0));
        // The octaves' sum, down, and up with the ridged layer's all.
        let octaves = REACH_DOWN - CHANNEL;
        assert!(
            (high - octaves - ridged::REACH).abs() < 1e-3 && (low + octaves).abs() < 1e-3,
            "{low} {high} {REACH}"
        );
    }

    #[test]
    fn the_calm_ground_is_calmer_than_the_mountains_and_the_factor_is_continuous() {
        assert_eq!(factor(-5_000.0), CALM);
        assert_eq!(factor(0.0), CALM);
        assert_eq!(factor(ROUGH_FROM * 3.0), 1.0);
        assert!((factor(1e-9) - factor(0.0)).abs() < 1e-6);
    }
}
