//! Detail at generation (ADR 0008): the ground's shape between the world map's texels (about
//! 240 m) down to a few metres, made per brick from the map's height and a stateless noise of
//! the seed, so that there is nothing to precompute below the texel, no seams, and the same
//! ground on every machine at every level of detail.
//!
//! The ground's height above sea level at a point is the map's elevation there (bilinear between
//! texel centres, see `WorldMap::elevation_at`) plus the *detail*: a sum of octaves of gradient noise (#289's)
//! on the sphere of sea level, in the 10 cm lattice of the map, with cells from 205 m down to
//! 3.2 m. Each octave's amplitude is [`AMPLITUDE`] of its cell, so the ground gets rougher at
//! every scale alike (hills of 17 m on 205 m, rises of 0.3 m on 3 m). The three widest are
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

use crate::Corners;
use crate::detail::ridged::Ridged;
use crate::noise::{
    GRADIENT_BOUND, GradientCache, HESSIAN_BOUND, Linear, VALUE_BOUND, centre_gradient_hessian,
    centre_plus_gradient, gradient_d, lattice_gradient, lattice_linear, lattice_range,
    lattice_range_linear, lattice_taylor,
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

/// How many of the first octaves [`Detail::height_bounds_near`] works out as they are.
const COARSE: usize = 4;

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

/// How much rougher than gradient noise made to fill `[-1, 1]` an octave's noise is made: gradient
/// noise is smoother than the value noise the octaves had, its root mean square is 0.22 where the
/// value noise's was 0.37, so a hill was 40% lower and a ridged octave's valleys were wider. The
/// noise is scaled by this to have the old root mean square back (a test holds it), so the
/// amplitudes are the old octaves' scale again and not their bound: the noise (and a ridged
/// octave's fold of it) goes to `LIFT` times its amplitude where it is greatest.
const LIFT: f64 = 1.68;

/// The gradient noise of #289 is within `VALUE_BOUND` (about 1.22; the largest found is 1.04), so
/// each octave's noise is scaled by this to be within `[-LIFT, LIFT]`.
const UNIT: f64 = LIFT / VALUE_BOUND;

/// An octave's amplitude in Voxels.
const fn amplitude(o: Octave) -> f64 {
    o.cell as f64 * VOXELS_PER_POINT * AMPLITUDE
}

/// How far the ground can be below the map's elevation by a river channel, in Voxels, beyond the
/// detail: the channel's depth and the drop of the water below the Relief (12 m and 8 m at the
/// widest, rounded up to 3 m under the 20 m that the detail already has so that the figure is the
/// 23 m it was with the valley, and the planet's radii do not move).
const CHANNEL: f64 = 3.0 * VOXELS_PER_METRE;

/// How far an octave's shape goes below and above its amplitude, whatever the noise: a plain
/// octave's noise is within `[-LIFT, LIFT]`; a ridged one's fold of it (`2|n| - 1`) is within
/// `[-1, 2 LIFT - 1]`.
const fn extent(o: Octave) -> (f64, f64) {
    if o.ridged {
        (-1.0, 2.0 * LIFT - 1.0)
    } else {
        (-LIFT, LIFT)
    }
}

/// The most that the detail and the channels lower the ground from the map's, in Voxels: the
/// octaves' amplitudes times how far each can go down, and [`CHANNEL`]. The ridged layer does not
/// lower it.
pub const REACH_DOWN: f64 = {
    let (mut sum, mut k) = (0.0, 0);
    while k < OCTAVES.len() {
        sum -= amplitude(OCTAVES[k]) * extent(OCTAVES[k]).0;
        k += 1;
    }
    sum + CHANNEL
};

/// The most that the detail, the ridged layer and the channels raise the ground above the map's,
/// in Voxels (ADR 0012's declared reach): the octaves' amplitudes times how far each can go up,
/// the ridged layer's amplitudes, and [`CHANNEL`] (a margin, as the channels do not raise it).
pub const REACH: f64 = {
    let (mut sum, mut k) = (0.0, 0);
    while k < OCTAVES.len() {
        sum += amplitude(OCTAVES[k]) * extent(OCTAVES[k]).1;
        k += 1;
    }
    sum + ridged::REACH + CHANNEL
};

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

/// How much of the ridged layer is kept where the map's `rough` is as given: the octaves' share
/// of the roughness, so that smooth ground (ice, a desert) has crests no more than it has hills.
fn ridge_scale(rough: f64) -> f64 {
    0.35 + 0.65 * rough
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
    /// The corners of the octaves of the Biomes' mixing noise (4), the reef's patches (2) and the
    /// edge of the turf (2) (`planet::surface`, #294, #362, #533).
    pub(crate) mix: [Option<Corners>; 8],
    /// The corners of the octaves of the noise that fades layered rock in at a Province border
    /// (`planet::surface`, #418).
    pub(crate) fade: [Option<Corners>; 2],
    /// The lattice cells and, for a level-0 brick, the lattice points of the shared map warp
    /// (#417).
    pub(crate) warp: crate::world_map::WarpCache,
    /// The Province cell of the strata's steps (#418, `strata`).
    pub(crate) strata: crate::strata::Cache,
    /// The octaves' sum and, when it has been asked for, the ridged layer's, at a lattice point.
    sums: Vec<Option<Sum>>,
    /// The sum of the first [`COARSE`] octaves at a lattice point, made by
    /// [`Detail::height_bounds_near`] and reused by [`Detail::height`] for the same point, seed
    /// and Voxel size 1.
    near_sum: Option<(u64, [i32; 3], f64)>,
    ridged: ridged::Cache,
    /// The rivers and lakes near the points asked for (#292): for one brick, those that can reach
    /// it (`Some(None)` when none can), made once with its bounds; else those near the last point,
    /// made as it is asked.
    near: Option<Option<Rc<Near>>>,
    /// The last ground tile a brick's points were in (#562).
    pub(crate) tile: crate::planet::GroundTile,
    /// What the fill knows of the last brick whose Voxels were asked for.
    pub(crate) stand: Option<crate::planet::GroundStand>,
    pub(crate) for_brick: bool,
    /// The box that holds the points beside and above the brick's Voxels, which are asked one at
    /// a time (`Planet::expose`), if it has been given.
    pub(crate) around: Option<Around>,
}

/// A box round a brick's Voxels, for Voxels `size` apart, and whether any added Formation is
/// allowed in reach of it, once a point in it has asked (`Planet::adds_at`).
pub(crate) struct Around {
    pub low: [f64; 3],
    pub high: [f64; 3],
    pub size: f64,
    pub bare: Option<bool>,
}

/// The octaves' sum at a lattice point, and the ridged layer's there if it has been asked for.
type Sum = ([i32; 3], f64, Option<f64>);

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
    /// made for the texel the point is over ([`Near::for_texel`]), kept while the points asked are
    /// ones that it [covers](Near::covers).
    pub fn near(&mut self, map: &WorldMap, point: [f64; 3], size: f64) -> Option<&Near> {
        if !self.for_brick {
            let covered =
                matches!(&self.near, Some(Some(n)) if n.covers(map, point, size, &mut self.warp));
            if !covered {
                self.near = Some(Near::for_texel_shared(map, point, size));
            }
        }
        self.near.as_ref().and_then(|n| n.as_deref())
    }

    /// [`Cache::near`] with a handle to the rivers and lakes, so that the cache's warp too can be
    /// borrowed while it is used.
    pub fn near_rc(&mut self, map: &WorldMap, point: [f64; 3], size: f64) -> Option<Rc<Near>> {
        if !self.for_brick {
            let covered =
                matches!(&self.near, Some(Some(n)) if n.covers(map, point, size, &mut self.warp));
            if !covered {
                self.near = Some(Near::for_texel_shared(map, point, size));
            }
        }
        self.near.as_ref().and_then(|n| n.clone())
    }

    /// Forgets the rivers and lakes of the last point, so that what is asked next is worked out
    /// from its own point and not from where this cache was last: the set that [`Near::build`]
    /// keeps depends on the point it was built for (a channel at the edge of its reach has a
    /// weight in the last digits of a height), so a result that must not depend on what this
    /// cache did before (a cube of Plants) starts from here.
    pub fn forget_near(&mut self) {
        if !self.for_brick {
            self.near = None;
        }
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
            warp: crate::world_map::WarpCache::for_brick(size),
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
        point.map(|c| crate::round_i32(c * scale))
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
        let kept = match cache.sums.get(slot) {
            Some(Some((kept, total, ridge))) if *kept == at => Some((*total, *ridge)),
            _ => None,
        };
        let (total, ridge) = match kept {
            Some((total, Some(ridge))) => (total, ridge),
            Some((total, None)) if share == 0.0 => {
                return total * scale(elevation, rough);
            }
            kept => {
                let total = kept.map_or_else(
                    || {
                        // The coarse octaves that the candidate's bounds already worked out at
                        // this point are the same terms in the same order, so start from them.
                        let (mut total, mut k) = match cache.near_sum {
                            Some((seed, at_kept, sum))
                                if size == 1.0 && seed == self.seed && at_kept == at =>
                            {
                                (sum, COARSE)
                            }
                            _ => (0.0, 0),
                        };
                        for (o, cached) in OCTAVES.into_iter().zip(&mut cache.corners).skip(k) {
                            if has(o, size) {
                                let n =
                                    lattice_gradient(salt(self.seed, k), at, o.cell, cached) * UNIT;
                                total += amplitude(o) * shape(o, n);
                            }
                            k += 1;
                        }
                        total
                    },
                    |(total, _)| total,
                );
                // The ridged layer is where the ground is high, at the point and at the corners
                // of its cells, so most of the Planet pays nothing for it. A sum kept without it
                // (from a point where it was not wanted) has it made when it is.
                let ridge =
                    (share > 0.0).then(|| self.ridged.height(at, size, map, &mut cache.ridged));
                if let Some(kept) = cache.sums.get_mut(slot) {
                    *kept = Some((at, total, ridge));
                }
                match ridge {
                    Some(ridge) => (total, ridge),
                    None => return total * scale(elevation, rough),
                }
            }
        };
        total * scale(elevation, rough) + ridge * share * ridge_scale(rough)
    }

    /// Bounds `(lowest, highest)` on [`Detail::height`] at one point where the map's fields are
    /// `fields` (any size of Voxel, and no river's channel: see [`rivers::Near`]): the octaves'
    /// extremes and the ridged layer's, scaled as the height scales them, so that where the
    /// ground is calm they are a few metres, and not the whole [`REACH`] that holds at any point.
    pub fn height_bounds_at(fields: Fields) -> (f64, f64) {
        let (mut below, mut above) = (0.0, 0.0);
        for o in OCTAVES {
            let (down, up) = extent(o);
            below += amplitude(o) * down;
            above += amplitude(o) * up;
        }
        let kept = scale(fields.elevation, fields.rough);
        let ridge = ridged::REACH * ridged_share(fields.elevation) * ridge_scale(fields.rough);
        (below * kept - SLACK, above * kept + ridge + SLACK)
    }

    /// Bounds `(lowest, highest)` on [`Detail::height`] at `point`, `radius` from the centre, where
    /// the map's fields are `fields`, for a brick sampled one Voxel apart (the finest, with every
    /// octave): the first [`COARSE`] octaves as they are there, which the cells of neighbouring
    /// points share (the cache has them), and the rest, the fine ones, as their extremes, and the
    /// ridged layer the same way ([`ridged::Ridged::bounds_near`]). A few metres where
    /// [`Detail::height_bounds_at`]'s are tens, for the price of a few octaves, which is what a candidate site of a Plant is first judged
    /// by before its height is worked out (#205).
    pub fn height_bounds_near(
        &self,
        point: [f64; 3],
        radius: f64,
        fields: Fields,
        map: &WorldMap,
        cache: &mut Cache,
    ) -> (f64, f64) {
        let at = self.lattice(point, radius);
        let (mut total, mut below, mut above) = (0.0, 0.0, 0.0);
        for (k, (o, cached)) in OCTAVES.into_iter().zip(&mut cache.corners).enumerate() {
            if k < COARSE {
                let n = lattice_gradient(salt(self.seed, k), at, o.cell, cached) * UNIT;
                total += amplitude(o) * shape(o, n);
            } else {
                let (down, up) = extent(o);
                below += amplitude(o) * down;
                above += amplitude(o) * up;
            }
        }
        cache.near_sum = Some((self.seed, at, total));
        let kept = scale(fields.elevation, fields.rough);
        let share = ridged_share(fields.elevation) * ridge_scale(fields.rough);
        let ridge = if share > 0.0 {
            let (lo, hi) = self.ridged.bounds_near(at, map, &mut cache.ridged);
            (lo * share, hi * share)
        } else {
            (0.0, 0.0)
        };
        (
            (total + below) * kept + ridge.0 - SLACK,
            (total + above) * kept + ridge.1 + SLACK,
        )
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
        // The ridged share and its scale rise with the height and the roughness, and the layer is
        // not negative: its least is at the least of both and its greatest at the greatest.
        let (share_lo, share_hi) = (
            ridged_share(fields.elevation.0) * ridge_scale(fields.rough.0),
            ridged_share(fields.elevation.1) * ridge_scale(fields.rough.1),
        );
        (
            extremes.into_iter().fold(f64::INFINITY, f64::min) + ridge_lo * share_lo - SLACK,
            extremes.into_iter().fold(f64::NEG_INFINITY, f64::max) + ridge_hi * share_hi + SLACK,
        )
    }

    /// The box of lattice points that holds the sphere of sea level's points under the box that
    /// has `corners` among its corners; `None` near the centre, where there is none to give.
    fn lattice_box(&self, corners: &[[f64; 3]]) -> Option<([i32; 3], [i32; 3])> {
        // Where the box's points are on the sphere of sea level, in lattice points, as real
        // numbers before the rounding to the lattice: the box that holds the corners', and room
        // for the sphere's curve between them.
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        for &corner in corners {
            let radius = crate::distance(corner);
            // Near the centre the directions of the box's points are not those of its corners.
            if radius < self.sea * VOXELS_PER_POINT / 2.0 {
                return None;
            }
            let scale = self.sea / radius;
            for a in 0..3 {
                let at = corner[a] * scale;
                low[a] = low[a].min(at);
                high[a] = high[a].max(at);
            }
        }
        let span = (0..3).map(|a| high[a] - low[a]).fold(0.0, f64::max);
        // A point of the box is within the corners' projections but for the sphere's curve between
        // them: a box that straddles two coordinate planes at a face's centre bulges across both,
        // the cap over a box `span` wide being `span^2 / (4 sea)` deep, twice what one axis's
        // bulge is. The room is of the real projection, not of the rounded one, so that a box a
        // few points wide is a few points wide (a whole point each way for the rounding, and
        // another for any curve at all, was twice its width), and the rounding to the lattice is
        // monotone, so the points of the box round to within the rounded ends.
        let room = (span + 1.0) * (span + 1.0) / (4.0 * self.sea) + 1e-6;
        Some((
            low.map(|l| (l - room).round() as i32),
            high.map(|h| (h + room).round() as i32),
        ))
    }

    /// Bounds on the sum of the octaves, before it is scaled, and on the ridged layer's, before its
    /// share of the height.
    ///
    /// The box is not cut into pieces for its bounds: that was built (a box wider than 32 lattice
    /// points cut into up to 8 an axis, the pieces' bounds joined) and is off, since a piece costs
    /// about 25 us and a coarse brick 30 to 60, so a brick of levels 4 to 9 cost 140 to 580 us
    /// against `main`'s 33 to 20 (`docs/terrain.md`, "Bounds and reach"). A level 0 brick is 5
    /// lattice points wide and was never cut. The ring's own bound is cut into tiles instead
    /// (`Planet::heights_near`).
    fn sum_bounds(
        &self,
        map: &WorldMap,
        corners: &[[f64; 3]],
        size: f64,
        fields: FieldRange,
    ) -> ((f64, f64), (f64, f64)) {
        let Some((low, high)) = self.lattice_box(corners) else {
            return (
                self.whole(size),
                (0.0, ridged::whole(size, map.drama().look())),
            );
        };
        // No point of the sphere in the box (a box's bounds are those of its cap, so this is not
        // for a box of the Planet's, but no bound is wrong to give).
        if !self.near_sea(low, high) {
            return (
                self.whole(size),
                (0.0, ridged::whole(size, map.drama().look())),
            );
        }
        let (lo, hi) = self.octaves_bounds(low, high, size);
        // None of the layer is under the height where it starts: nothing to read of the map.
        let ridge = if ridged_share(fields.elevation.1) > 0.0 {
            self.ridged.bounds(low, high, size, map)
        } else {
            (0.0, 0.0)
        };
        ((lo, hi), ridge)
    }

    /// Whether the box of lattice points from `low` to `high` is within a lattice point of the
    /// sphere of sea level's shell: the points of the sphere are rounded to the lattice, by up to
    /// `sqrt(3) / 2` each way, so no point of one is in a box that is farther than that.
    fn near_sea(&self, low: [i32; 3], high: [i32; 3]) -> bool {
        let (mut near, mut far) = (0.0, 0.0);
        for a in 0..3 {
            let (l, h) = (f64::from(low[a]), f64::from(high[a]));
            let nearest = if l > 0.0 {
                l
            } else if h < 0.0 {
                -h
            } else {
                0.0
            };
            let farthest = l.abs().max(h.abs());
            near += nearest * nearest;
            far += farthest * farthest;
        }
        near.sqrt() <= self.sea + 1.0 && far.sqrt() >= self.sea - 1.0
    }

    /// Bounds on the sum of the octaves over the box of lattice points from `low` to `high`.
    ///
    /// Each octave's own bounds ([`noise_range`], through the shape) summed, and, for the octaves
    /// in one cell over the box whose shape is linear in the noise there (a plain octave, or a
    /// ridged one whose noise is all of one sign), their *joint* bound: the sum of their values at
    /// the box's centre, plus and minus, over the axes, the greatest `|Σ cₖ ∂ₐ nₖ|` over the box
    /// times the half-extent ([`lattice_linear`]'s range of each gradient: the mean value
    /// theorem). The octaves' gradients point every way, so their sum is less than the sum of
    /// their sizes, and each octave is the same share of its own cell, so each adds as much
    /// slope as the next: the joint bound is much tighter over a brick's box than the sum of the
    /// octaves' own. The tighter of the two at each end is taken.
    fn octaves_bounds(&self, low: [i32; 3], high: [i32; 3], size: f64) -> (f64, f64) {
        let (mut sum_lo, mut sum_hi) = (0.0, 0.0);
        let mut joint = Joint::default();
        // A brick's box, a few points wide: the shortcuts below are for it. A wide box (a ring's,
        // hundreds of points) has the ranges, which are tighter there (the linear form's remainder
        // grows with the square of the box, the ranges' by less).
        let small = (0..3).all(|a| high[a] - low[a] <= SMALL_BOX);
        with_kept_all(|caches| {
            for (k, o) in OCTAVES.into_iter().enumerate() {
                if !has(o, size) {
                    continue;
                }
                let cache = &mut caches[k];
                let seed = salt(self.seed, k);
                let shift = o.cell.trailing_zeros();
                let single = (0..3).all(|a| low[a] >> shift == high[a] >> shift);
                // A plain octave in one cell has its linear form for the joint, whose own bounds
                // (the value at the centre and the gradient's greatest times the half-extents) are
                // the octave's, so the range of its blend (a pass of interval arithmetic more) is
                // not made: the joint is the bound that counts. A ridged octave in one cell reads
                // its cell once for the range, the taylor bound and the linear form.
                let mut linear = None;
                let mut tried = false;
                let (n_lo, n_hi) = if !o.ridged && small {
                    tried = true;
                    linear = lattice_linear(seed, low, high, o.cell, cache);
                    match &linear {
                        Some(linear) => {
                            let (lo, hi) = linear.bounds();
                            ((lo * UNIT).max(-LIFT), (hi * UNIT).min(LIFT))
                        }
                        None => noise_range_in(seed, low, high, o.cell, cache),
                    }
                } else if o.ridged && single {
                    let (range, lin) = lattice_range_linear(seed, low, high, o.cell, cache)
                        .expect("a single-cell box is in one cell");
                    linear = Some(lin);
                    ((range.0 * UNIT).max(-LIFT), (range.1 * UNIT).min(LIFT))
                } else {
                    noise_range_in(seed, low, high, o.cell, cache)
                };
                // The slope of the shape in the noise, where it is the same over the box.
                let slope = if !o.ridged {
                    Some(1.0)
                } else if n_lo >= 0.0 {
                    Some(2.0)
                } else if n_hi <= 0.0 {
                    Some(-2.0)
                } else {
                    None
                };
                // A box across cells has no linear form, and a try that found none would find
                // none again: only a box in one cell that has not been tried yet asks.
                if slope.is_some() && linear.is_none() && single && !tried {
                    linear = lattice_linear(seed, low, high, o.cell, cache);
                }
                let (s_lo, s_hi) = shape_bounds(o, n_lo, n_hi);
                sum_lo += amplitude(o) * s_lo;
                sum_hi += amplitude(o) * s_hi;
                let scale = amplitude(o) * UNIT;
                match slope {
                    Some(slope) => match linear {
                        Some(linear) => joint.add(scale, slope, o.ridged, &linear),
                        None => {
                            joint.other.0 += amplitude(o) * s_lo;
                            joint.other.1 += amplitude(o) * s_hi;
                        }
                    },
                    None => {
                        joint.other.0 += amplitude(o) * s_lo;
                        joint.other.1 += amplitude(o) * s_hi;
                    }
                }
            }
        });
        let (joint_lo, joint_hi) = joint.bounds();
        (sum_lo.max(joint_lo), sum_hi.min(joint_hi))
    }

    /// The bounds over the whole Planet.
    fn whole(&self, size: f64) -> (f64, f64) {
        OCTAVES
            .into_iter()
            .filter(|&o| has(o, size))
            .fold((0.0, 0.0), |(lo, hi), o| {
                let (below, above) = extent(o);
                (lo + amplitude(o) * below, hi + amplitude(o) * above)
            })
    }
}

/// The octaves of a box that are bounded together: see `Detail::octaves_bounds`.
#[derive(Default)]
struct Joint {
    any: bool,
    /// The sum of `c n(centre)` and of the shapes' constants.
    centre: f64,
    /// The sum over the octaves of `|c n(centre)|` (the rounding is of this).
    size: f64,
    /// Per axis, the range of the sum of `c ∂ₐ n`.
    gradient: [(f64, f64); 3],
    half: [f64; 3],
    /// The bounds of the octaves that are not in it, summed.
    other: (f64, f64),
}

impl Joint {
    /// Adds an octave whose shape has the slope `slope` in the noise, whose amplitude times
    /// `UNIT` is `scale`, and whose noise over the box is `linear`.
    fn add(&mut self, scale: f64, slope: f64, folded: bool, linear: &Linear) {
        let c = scale * slope;
        self.any = true;
        self.centre += c * linear.value;
        self.size += (c * linear.value).abs();
        if folded {
            // A ridged octave is `2|n| - 1`, and the `2|n|` is `slope n`: the `-1` is its constant.
            self.centre -= scale / UNIT;
        }
        for a in 0..3 {
            let (x, y) = (c * linear.gradient[a].0, c * linear.gradient[a].1);
            self.gradient[a] = (self.gradient[a].0 + x.min(y), self.gradient[a].1 + x.max(y));
        }
        self.half = linear.half;
    }

    fn bounds(&self) -> (f64, f64) {
        if !self.any {
            return (f64::NEG_INFINITY, f64::INFINITY);
        }
        let margin: f64 = (0..3)
            .map(|a| self.gradient[a].0.abs().max(self.gradient[a].1.abs()) * self.half[a])
            .sum::<f64>()
            * (1.0 + 1e-9)
            + 1e-9 * (1.0 + self.size);
        (
            self.centre - margin + self.other.0,
            self.centre + margin + self.other.1,
        )
    }
}

thread_local! {
    /// The corner gradients of the last cell of each octave that this thread made bounds in,
    /// which the bounds of the bricks one after another share. It only saves the hash.
    static KEPT: std::cell::RefCell<[GradientCache; OCTAVES.len()]> =
        std::cell::RefCell::new([GradientCache::default(); OCTAVES.len()]);
}

/// The corner gradients of the last cell of octave `k` that this thread made bounds in, which the
/// bounds of the bricks one after another share. It only saves the hash.
#[cfg(test)]
fn with_kept<T>(k: usize, f: impl FnOnce(&mut GradientCache) -> T) -> T {
    KEPT.with(|kept| f(&mut kept.borrow_mut()[k]))
}

/// All the octaves' corner caches, borrowed once for one bounds pass.
fn with_kept_all<T>(f: impl FnOnce(&mut [GradientCache; OCTAVES.len()]) -> T) -> T {
    KEPT.with(|kept| f(&mut kept.borrow_mut()))
}

/// The widest box, in lattice points, that has the shortcut of a linear form:
/// a brick's is 5 to 8 points wide at level 0 (a ring's or a region's is hundreds).
const SMALL_BOX: i32 = 16;

/// The cells from which a box is bounded by `lattice_taylor` too: from 128 lattice points, a brick
/// is under 0.04 of one, and the bound is under 1.3 times the box's own variation.
const TAYLOR_FROM: i32 = 128;

/// Bounds on octave `k`'s noise (scaled to `[-LIFT, LIFT]`) at every lattice point of the box from `low`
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
#[cfg(test)]
fn noise_range(seed: u64, k: usize, low: [i32; 3], high: [i32; 3], cell: i32) -> (f64, f64) {
    with_kept(k, |cache| noise_range_in(seed, low, high, cell, cache))
}

/// [`noise_range`] with the octave's corners taken from `cache`.
fn noise_range_in(
    seed: u64,
    low: [i32; 3],
    high: [i32; 3],
    cell: i32,
    cache: &mut GradientCache,
) -> (f64, f64) {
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
    ((lo * UNIT).max(-LIFT), (hi * UNIT).min(LIFT))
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
    (lo.max(-LIFT), hi.min(LIFT))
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
                assert!(-LIFT <= lo && hi <= LIFT && lo <= hi);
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
    fn the_reaches_are_the_amplitudes_times_how_far_each_octave_goes_and_the_channels() {
        let ridged = ridged::REACH / VOXELS_PER_METRE;
        // The strongest preset's amplitudes (#383; it was 13.44 m of three octaves).
        assert!((ridged - 72.1).abs() < 0.01, "{ridged}");
        // The ridged octaves (17.92 m of amplitude) go down by it and up by 2 LIFT - 1 times it,
        // the plain ones (2.4 m) by LIFT times it either way, and the channels 3 m.
        let (plain, folded) = (2.4, 17.92);
        let down = folded + plain * LIFT + 3.0;
        let up = folded * (2.0 * LIFT - 1.0) + plain * LIFT + 3.0 + ridged;
        assert!(
            (REACH_DOWN / VOXELS_PER_METRE - down).abs() < 0.01,
            "{REACH_DOWN}"
        );
        assert!((REACH / VOXELS_PER_METRE - up).abs() < 0.01, "{REACH}");
    }

    /// The octaves are as rough as the value noise they were: a plain octave's noise has a root
    /// mean square of 0.37 (gradient noise scaled to fill `[-1, 1]` has 0.22, a hill 40% lower),
    /// and a ridged octave's `2|n| - 1` the mean of -0.395 (it was -0.641, valleys too wide).
    #[test]
    fn the_octaves_have_the_roughness_of_the_value_noise_they_replaced() {
        let n = 400_000usize;
        let mut cache = GradientCache::default();
        let (mut square, mut folded) = (0.0, 0.0);
        for (k, cell) in [(0usize, 256), (1, 128), (2, 64), (3, 32)] {
            let seed = salt(21, k);
            let (mut sq, mut fold) = (0.0, 0.0);
            for t in 0..n {
                // Lattice points spread over many cells and across each one.
                let h = |m: i32| ((t as i32).wrapping_mul(7_919 + m * 104_729) >> 3) % 40_000;
                let v = lattice_gradient(seed, [h(1), h(2), h(3)], cell, &mut cache) * UNIT;
                sq += v * v;
                fold += 2.0 * v.abs() - 1.0;
            }
            square += sq / n as f64;
            folded += fold / n as f64;
        }
        let (rms, mean) = ((square / 4.0).sqrt(), folded / 4.0);
        assert!((rms - 0.37).abs() < 0.01, "root mean square {rms}");
        assert!((mean + 0.395).abs() < 0.02, "ridged mean {mean}");
    }

    /// The ridged layer is scaled by the Biome's roughness as the octaves are: where it is smooth the
    /// crests are a third of what they are where it is rough, whatever the height (#295).
    #[test]
    fn the_ridged_layer_follows_the_roughness_of_the_map() {
        let detail = Detail::new(5, SEA);
        let map = map();
        let fields = |rough| Fields {
            elevation: 40_000.0,
            rough,
            drainage: 0.0,
            ice: f64::NEG_INFINITY,
        };
        let (mut seen, mut ratio) = (0, 0.0f64);
        for at in points() {
            let radius = crate::distance(at);
            let h = |rough: f64| {
                let mut cache = Cache::default();
                let with = detail.height(&map, at, radius, fields(rough), 1.0, &mut cache);
                // The octaves alone, at the same fields: the layer is the difference.
                let at_point = detail.lattice(at, radius);
                let octaves: f64 = OCTAVES
                    .into_iter()
                    .enumerate()
                    .map(|(k, o)| {
                        let n = lattice_gradient(
                            salt(detail.seed, k),
                            at_point,
                            o.cell,
                            &mut GradientCache::default(),
                        ) * UNIT;
                        amplitude(o) * shape(o, n)
                    })
                    .sum::<f64>()
                    * scale(40_000.0, rough);
                with - octaves
            };
            let (smooth, rough) = (h(0.0), h(1.0));
            if rough.abs() > 1e-6 {
                seen += 1;
                ratio = ratio.max((smooth / rough - 0.35).abs());
            }
        }
        assert!(seen > 5, "{seen} points have the layer");
        assert!(ratio < 1e-9, "{ratio}");
    }

    /// The bounds on the octaves' sum over a box (the joint and the separate) hold at every lattice
    /// point of it, for boxes of the width of a brick to 40 lattice points at every octave's
    /// cells, and are not far above what a brick's holds.
    #[test]
    fn the_octaves_bounds_hold_at_every_lattice_point_of_a_box_and_the_joint_is_tight() {
        let detail = Detail::new(13, SEA);
        let (mut checked, mut width, mut held) = (0, 0.0, 0.0);
        for n in 0..400i32 {
            let h = |m: i32| (n * 7919 + m * 104_729) % 8_191 - 4_095;
            let low = [h(1), h(2), h(3)];
            let side = [4, 6, 9, 17, 40][n as usize % 5];
            let high = low.map(|l| l + side);
            let (lo, hi) = detail.octaves_bounds(low, high, 1.0);
            let mut caches = [GradientCache::default(); OCTAVES.len()];
            let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
            for x in low[0]..=high[0] {
                for y in low[1]..=high[1] {
                    for z in low[2]..=high[2] {
                        let total: f64 = OCTAVES
                            .into_iter()
                            .enumerate()
                            .map(|(k, o)| {
                                let v = lattice_gradient(
                                    salt(detail.seed, k),
                                    [x, y, z],
                                    o.cell,
                                    &mut caches[k],
                                ) * UNIT;
                                amplitude(o) * shape(o, v)
                            })
                            .sum();
                        assert!(
                            lo <= total && total <= hi,
                            "{low:?} {side}: {lo} {total} {hi}"
                        );
                        least = least.min(total);
                        most = most.max(total);
                        checked += 1;
                    }
                }
            }
            if side <= 9 {
                width += hi - lo;
                held += most - least;
            }
        }
        assert!(checked > 50_000, "{checked}");
        // The boxes of a brick's width (to 9 points) are within 2.78 times what they hold with the
        // expansion off (3.55 times with the noise's expansion from the cells of 256, #295), where the
        // octaves' own bounds summed are four to five times. The test keeps the old 3.7 margin.
        assert!(width < 3.7 * held, "{width} {held}");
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
            ice: f64::NEG_INFINITY,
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

    /// The detail at a point is within [`Detail::height_bounds_at`] of the fields there, at every
    /// size of Voxel and every height and roughness: the Plants' placement leaves out the ground
    /// that the bounds say it is not at, so that a Plant is never left out that stands on it.
    #[test]
    fn the_height_is_within_the_bounds_that_the_fields_give_at_a_point() {
        let detail = Detail::new(9, SEA);
        let map = map();
        let (mut checked, mut calm, mut whole) = (0, f64::INFINITY, 0.0f64);
        for at in points() {
            let radius = crate::distance(at);
            for elevation in [-500.0, 0.0, 800.0, 3_000.0, 10_000.0, 30_000.0] {
                for rough in [0.0, 0.3, 1.0] {
                    let fields = Fields {
                        elevation,
                        rough,
                        drainage: 0.0,
                        ice: f64::NEG_INFINITY,
                    };
                    let (low, high) = Detail::height_bounds_at(fields);
                    assert!(low <= 0.0 && high >= 0.0, "{low} {high}");
                    if elevation == 800.0 && rough == 0.3 {
                        calm = calm.min(high - low);
                    }
                    whole = whole.max(high - low);
                    for size in [1.0, 2.0, 8.0, 128.0] {
                        let h =
                            detail.height(&map, at, radius, fields, size, &mut Cache::default());
                        assert!(
                            low <= h && h <= high,
                            "{at:?} {fields:?} size {size}: {h} not in [{low}, {high}]"
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 20_000, "{checked}");
        // Where the ground is calm the bounds are a fraction of what holds anywhere.
        assert!(calm < 0.4 * (REACH + REACH_DOWN), "{calm}");
        assert!(whole <= REACH + REACH_DOWN, "{whole}");
    }

    /// The bounds that a Plant's candidate site is first judged by (the coarse octaves as they
    /// are, the fine ones as bounds) hold the height at the finest size, are inside the bounds of
    /// the fields alone, and are narrower than them where the ground is calm: the candidates they
    /// leave out are ones that the whole height would have left out (#205).
    #[test]
    fn the_height_is_within_the_bounds_that_the_coarse_octaves_give_at_a_point() {
        let detail = Detail::new(9, SEA);
        let map = map();
        let (mut checked, mut width_near, mut width_at) = (0, 0.0, 0.0);
        for at in points() {
            let radius = crate::distance(at);
            for elevation in [-500.0, 0.0, 800.0, 3_000.0, 10_000.0, 30_000.0] {
                for rough in [0.0, 0.3, 1.0] {
                    let fields = Fields {
                        elevation,
                        rough,
                        drainage: 0.0,
                        ice: f64::NEG_INFINITY,
                    };
                    let mut cache = Cache::default();
                    let (low, high) =
                        detail.height_bounds_near(at, radius, fields, &map, &mut cache);
                    let (low_at, high_at) = Detail::height_bounds_at(fields);
                    let h = detail.height(&map, at, radius, fields, 1.0, &mut Cache::default());
                    assert!(
                        low <= h && h <= high,
                        "{at:?} {fields:?}: {h} not in [{low}, {high}]"
                    );
                    assert!(
                        low_at - 1e-6 <= low && high <= high_at + 1e-6,
                        "{at:?} {fields:?}: [{low}, {high}] not in [{low_at}, {high_at}]"
                    );
                    if elevation == 800.0 && rough == 0.3 {
                        width_near += high - low;
                        width_at += high_at - low_at;
                    }
                    checked += 1;
                }
            }
        }
        assert!(checked > 1000, "{checked}");
        assert!(
            width_near < 0.7 * width_at,
            "narrower where calm: {width_near} against {width_at}"
        );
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
                    // High ground, where the ridged layer is whole, smooth and rough.
                    ((10_000.0, 30_000.0), (0.0, 1.0), (0.0, 1.0)),
                    ((20_000.0, 20_000.0), (0.0, 0.0), (0.0, 0.0)),
                ] {
                    let range = FieldRange {
                        elevation,
                        rough,
                        drainage,
                        ice: f64::NEG_INFINITY,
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
                                ice: f64::NEG_INFINITY,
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

    /// A brick's box of lattice points is a few points wide (a brick's corners, projected onto the
    /// sphere of sea level, then rounded), not the hundreds an over-wide margin made of it, and it
    /// holds the lattice point of every Voxel of the brick.
    #[test]
    fn a_bricks_lattice_box_is_a_few_points_wide_and_holds_every_voxel_of_it() {
        let detail = Detail::new(0, SEA);
        let sea = f64::from(SEA);
        let mut widest = 0;
        for k in 0..400u64 {
            let unit = |i: u64| {
                let mut z = (k * 8 + i).wrapping_add(0x9e37_79b9_7f4a_7c15);
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                ((z ^ (z >> 31)) >> 11) as f64 / 9_007_199_254_740_992.0
            };
            let face = (k % 3) as usize;
            let at = |u: f64, v: f64, w: f64| {
                let mut p = [0.0; 3];
                p[face] = sea + w;
                p[(face + 1) % 3] = u;
                p[(face + 2) % 3] = v;
                p
            };
            let (u, v) = ((unit(0) - 0.5) * 8_000.0, (unit(1) - 0.5) * 8_000.0);
            let w = (unit(2) - 0.5) * 60.0;
            let corners: Vec<[f64; 3]> = (0..8)
                .map(|i| {
                    at(
                        u + 8.0 * f64::from(i & 1),
                        v + 8.0 * f64::from(i >> 1 & 1),
                        w + 8.0 * f64::from(i >> 2 & 1),
                    )
                })
                .collect();
            let (low, high) = detail.lattice_box(&corners).unwrap();
            for a in 0..3 {
                widest = widest.max(high[a] - low[a]);
            }
            for i in 0..=8 {
                for j in 0..=8 {
                    for l in [0.0, 8.0] {
                        let p = at(u + f64::from(i), v + f64::from(j), w + l);
                        let held = detail.lattice(p, crate::distance(p));
                        for a in 0..3 {
                            assert!(low[a] <= held[a] && held[a] <= high[a], "{k} {a}");
                        }
                    }
                }
            }
        }
        assert!(widest <= 8, "{widest} points wide");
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
            ice: f64::NEG_INFINITY,
        };
        let (low, high) = detail.bounds(&map, &corners, 1.0, still(10_000.0, 1.0, 0.0));
        assert!(high - low < 30.0 * VOXELS_PER_METRE, "{low} {high}");
        let wide = [[0.0, 0.0, 1.0], [f64::from(SEA) * 2.0, 0.0, 1.0]];
        let (low, high) = detail.bounds(&map, &wide, 1.0, still(50_000.0, 1.0, 1.0));
        // The octaves' sums, down, and up with the ridged layer's all: the map's preset's (the
        // declared reach is the strongest's).
        let whole = ridged::whole(1.0, map.drama().look());
        let (down, up) = (REACH_DOWN - CHANNEL, REACH - CHANNEL - ridged::REACH);
        assert!(
            (high - up - whole).abs() < 1e-3 && (low + down).abs() < 1e-3,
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
