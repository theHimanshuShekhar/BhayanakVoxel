//! The warp of the Biomes' borders (#362).
//!
//! A Biome is a texel's, so where two Biomes meet the line between them follows the map's
//! texels, a stair of 245 m steps. Mixing the Biomes by a noise (`planet::surface`) breaks the line
//! up at most a band either side of it, and not at all for the coarse Voxels that the far ground is
//! drawn with unless the mixing noise has an octave as wide as four of them, so from a few
//! kilometres off the border was the texels' own line. **The Biomes are weighed at a place that
//! the point is moved to** instead: the point's direction, displaced by a noise of five octaves,
//! from 6.5 km cells down to 100 m (`OCTAVES`). The elevation, the temperature and the slope are
//! read where the point is, so the ground does not move; only which Biome's ground it is made of
//! does. A border is then an irregular line, wandering by several texels at the scales of
//! kilometres and of hundreds of metres, whose octaves a coarse Voxel keeps down to the ones as
//! wide as four of its own, like the mixing noise's.
//!
//! The displacement is a vector of three noises (a vector whose parts are continuous is
//! continuous on the whole sphere, which a displacement along a face's two axes is not at the
//! cube's edges), added to the point's unit direction, so the Biome weights are continuous across
//! the map as the bilinear ones always were.

use crate::world_map::VOXELS_PER_POINT;
use crate::{Corners, distance, value_noise};

/// The octaves of the warp: (cell in lattice points, amplitude in texels). A cell of 65 536
/// points is 6.5 km (a lattice point is 10 cm). The long octave wanders by 2.5 texels, and the
/// 819 m and 410 m octaves (0.8 and 0.6 texel) are kept at level 11, the far ground's Voxels of
/// 102 m, so the border is not a straight stair there either. The sum of the amplitudes, 5.25
/// texels, is the most the warp moves a point.
pub(crate) const OCTAVES: [(i32, f64); 5] = [
    (65_536, 2.5),
    (16_384, 1.2),
    (8_192, 0.8),
    (4_096, 0.6),
    (1_024, 0.15),
];

/// How many cached lattice cells a point's displacement keeps: one for each octave of each of
/// its three parts.
pub(crate) const SLOTS: usize = 3 * OCTAVES.len();

/// The warp's per-thread cache: the last lattice cells of the octaves, and, for a level-0 brick,
/// the displacement at each lattice point the Voxels are on (a level-0 brick has only tens of
/// them, and its 512 Voxels ask the noise for the same ones many times).
#[derive(Default)]
pub(crate) struct Cache {
    corners: [Option<Corners>; SLOTS],
    points: Vec<Point>,
    /// The point last found or added: the Voxels of a brick walk repeat one often.
    last: Option<Point>,
    caching: bool,
}

/// The displacement at one lattice point, for Voxels `size` apart.
#[derive(Clone, Copy)]
struct Point {
    at: [i32; 3],
    size: u64,
    moved: [f64; 3],
}

impl Cache {
    /// A cache for the Voxels of one brick `size` Voxels apart: the lattice points are kept only
    /// for level 0, where Voxels half a lattice point apart share them.
    pub fn for_brick(size: f64) -> Cache {
        Cache {
            caching: size < VOXELS_PER_POINT,
            ..Cache::default()
        }
    }

    /// The displacement at `point`, `radius` from the centre, for Voxels `size` wide: one of the
    /// cached lattice points, or worked out and kept.
    fn moved(&mut self, warp: &Warp, point: [f64; 3], radius: f64, size: f64) -> [f64; 3] {
        let at = lattice_point_with(point, warp.sea, radius);
        let bits = size.to_bits();
        if self.caching {
            if let Some(last) = self.last
                && last.at == at
                && last.size == bits
            {
                return last.moved;
            }
            if let Some(&hit) = self.points.iter().find(|p| p.at == at && p.size == bits) {
                self.last = Some(hit);
                return hit.moved;
            }
        }
        let moved = warped(warp, at, size, &mut self.corners);
        if self.caching {
            if self.points.is_empty() {
                self.points.reserve_exact(128);
            }
            let point = Point {
                at,
                size: bits,
                moved,
            };
            self.points.push(point);
            self.last = Some(point);
        }
        moved
    }
}

/// The displacement at lattice point `at` straight from the octaves, with the last corners in
/// `kept`.
fn warped(warp: &Warp, at: [i32; 3], size: f64, kept: &mut [Option<Corners>; SLOTS]) -> [f64; 3] {
    std::array::from_fn(|part| {
        let mut total = 0.0;
        for (k, &(cell, amplitude)) in OCTAVES.iter().enumerate() {
            if Warp::has(cell, size) {
                let slot = &mut kept[part * OCTAVES.len() + k];
                total += amplitude * value_noise(warp.salt(part, k), at, cell, slot);
            }
        }
        total * warp.texel
    })
}

/// The cell of lattice points that the point `point`, `radius` from the centre, is in, as the
/// noises of a Planet whose sea level is `sea` lattice points out find it: the point brought to
/// sea level along its radius, rounded to a lattice point.
fn lattice_point_with(point: [f64; 3], sea: f64, radius: f64) -> [i32; 3] {
    let scale = sea / radius;
    point.map(|c| (c * scale).round() as i32)
}

/// The cell of lattice points that the point `point` (any distance from the centre) is in, as the
/// noises of a Planet whose sea level is `sea` lattice points out find it: the point brought to
/// sea level along its radius, rounded to a lattice point.
pub(crate) fn lattice_point(point: [f64; 3], sea: f64) -> [i32; 3] {
    lattice_point_with(point, sea, distance(point))
}

/// The least and the greatest that a sum of octaves of value noise, `weight * noise` over the
/// `octaves` of `(cell, weight)` (the octave `k` of the noise salted `salt(k)`), can be at any
/// point of the box that has `corners` (the eight, of a box at most a few Voxels wide), of the
/// octaves that a Voxel `size` wide has (those whose cell is at least four of them). The sum is
/// the one that `value_noise` makes at the point brought to sea level along its radius and
/// rounded to a lattice point (`sea` lattice points out): the box of those is found with a margin,
/// cut at the lattice planes, and the noise is between the least and the greatest of its values
/// at the corners of the pieces.
pub(crate) fn noise_range(
    sea: f64,
    octaves: &[(i32, f64)],
    salt: impl Fn(usize) -> u64,
    corners: &[[f64; 3]; 8],
    size: f64,
) -> (f64, f64) {
    // The box of lattice points: each corner's projected to sea level and rounded. The projection
    // bends a box by about its width squared over the radius (1e-5 of a lattice point for a
    // brick), so 0.01 covers that and the rounding at a lattice point's edge.
    let margin = 0.01;
    let (mut low, mut high) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for c in corners {
        let scale = sea / distance(*c);
        for a in 0..3 {
            let at = c[a] * scale;
            low[a] = low[a].min(at);
            high[a] = high[a].max(at);
        }
    }
    let low = low.map(|v| (v - margin).round() as i32);
    let high = high.map(|v| (v + margin).round() as i32);
    let (mut least, mut most) = (0.0, 0.0);
    for (k, &(cell, weight)) in octaves.iter().enumerate() {
        if f64::from(cell) * VOXELS_PER_POINT < 4.0 * size {
            continue;
        }
        // The noise is, in each lattice cell, a blend of the cell's corner values by fades that
        // rise with the point, so over a box in one cell it is least and greatest at the box's
        // corners; and it is continuous across the cells' faces. So cut the box at the lattice
        // planes and take the noise at every corner of the pieces. The box of a brick is a few
        // Voxels wide and the cells are at least 256: at most two planes cut it. A wider box (not
        // asked for) is bounded by the whole range.
        let along = |d: usize| {
            let mut cuts = [low[d]; 4];
            let mut n = 1;
            let mut plane = (low[d] >> cell.trailing_zeros() << cell.trailing_zeros()) + cell;
            while plane < high[d] && n < 3 {
                cuts[n] = plane;
                n += 1;
                plane += cell;
            }
            cuts[n] = high[d];
            (plane >= high[d]).then_some((cuts, n + 1))
        };
        let (Some(xs), Some(ys), Some(zs)) = (along(0), along(1), along(2)) else {
            // Not asked for: the whole range of every octave from here on.
            let rest: f64 = octaves[k..]
                .iter()
                .filter(|&&(cell, _)| f64::from(cell) * VOXELS_PER_POINT >= 4.0 * size)
                .map(|&(_, weight)| weight)
                .sum();
            return (least - rest, most + rest);
        };
        let salt = salt(k);
        let (mut a, mut b) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut kept = None;
        for &x in &xs.0[..xs.1] {
            for &y in &ys.0[..ys.1] {
                for &z in &zs.0[..zs.1] {
                    let v = value_noise(salt, [x, y, z], cell, &mut kept);
                    a = a.min(v);
                    b = b.max(v);
                }
            }
        }
        least += weight * a;
        most += weight * b;
    }
    (least, most)
}

/// The displacement of the Biomes' lookup (see the module documentation), for the Planet of one
/// world map.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Warp {
    seed: u64,
    /// The radius of sea level in lattice points.
    sea: f64,
    /// The angle of a texel at the middle of a face, in radians: what an amplitude in texels is.
    texel: f64,
}

impl Warp {
    /// The warp of the map of `seed` and `size` texels a face, of a Planet of `radius` Voxels.
    pub fn new(seed: u64, radius: i32, size: u32) -> Warp {
        Warp {
            seed: seed ^ 0x0b0d_e362_5eed_0001,
            sea: f64::from(radius) / VOXELS_PER_POINT,
            texel: std::f64::consts::FRAC_PI_2 / f64::from(size),
        }
    }

    /// The salt of octave `k` of part `part` of the displacement.
    fn salt(&self, part: usize, k: usize) -> u64 {
        self.seed
            ^ (part as u64 + 1).wrapping_mul(0xd6e8_feb8_6659_fd93)
            ^ (k as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)
    }

    /// Whether the octave with `cell` lattice points is kept for Voxels `size` wide.
    fn has(cell: i32, size: f64) -> bool {
        f64::from(cell) * VOXELS_PER_POINT >= 4.0 * size
    }

    /// The most that any part of the displacement can be, in texels and in radians, for Voxels
    /// `size` wide.
    pub fn most_texels(&self, size: f64) -> f64 {
        OCTAVES
            .iter()
            .filter(|&&(cell, _)| Warp::has(cell, size))
            .map(|&(_, amplitude)| amplitude)
            .sum()
    }

    /// [`Warp::most_texels`] in radians.
    pub fn most(&self, size: f64) -> f64 {
        self.most_texels(size) * self.texel
    }

    /// How far to move the point `point` (a Voxel `size` wide, any distance from the centre) in the
    /// unit sphere's own units: the vector to add to its direction. `cache` keeps the lattice
    /// cells and, for a level-0 brick, the displacement at each lattice point (it only saves
    /// work; the result is the same without it).
    #[cfg(test)]
    pub fn displacement(&self, point: [f64; 3], size: f64, cache: &mut Cache) -> [f64; 3] {
        let radius = distance(point);
        cache.moved(self, point, radius, size)
    }

    /// [`Warp::displacement`] for a point whose distance from the centre is already `radius`.
    pub fn displacement_with_radius(
        &self,
        point: [f64; 3],
        radius: f64,
        size: f64,
        cache: &mut Cache,
    ) -> [f64; 3] {
        cache.moved(self, point, radius, size)
    }

    /// The least and the greatest of each part of [`Warp::displacement_with_radius`] at any point
    /// of the box that has `corners`, for Voxels `size` wide.
    ///
    /// One displacement at the box's centre, widened by a bound on the noise's rate of change:
    /// a value noise of cell `c` moves by at most 3/c per lattice point along any axis (its
    /// fade's steepest slope is 3/2, over half the [0,1] corner difference, doubled to [-1,1]),
    /// so from the box's centre to any lattice point of it an octave of amplitude `a` moves by at
    /// most `a * 3 / c * h`, `h` the greatest L1 distance from the centre's lattice point to the
    /// box's. The box of lattice points is the corners' projected to sea level, rounded, plus a
    /// small margin; that covers every Voxel of the box.
    pub fn range(&self, corners: &[[f64; 3]; 8], size: f64) -> [(f64, f64); 3] {
        let center = std::array::from_fn(|a| {
            corners.iter().map(|c| c[a]).sum::<f64>() / corners.len() as f64
        });
        let center_at = lattice_point(center, self.sea);
        let moved = warped(self, center_at, size, &mut [None; SLOTS]);
        // The projection to sea level bends the box by about its width squared over the
        // radius (1e-5 of a lattice point for a brick); 0.01 covers that and the rounding at a
        // lattice point's edge.
        let margin = 0.01;
        let (mut low, mut high) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for c in corners {
            let scale = self.sea / distance(*c);
            for a in 0..3 {
                let at = c[a] * scale;
                low[a] = low[a].min(at);
                high[a] = high[a].max(at);
            }
        }
        let width: f64 = (0..3)
            .map(|a| {
                let (lo, hi) = (
                    (low[a] - margin).round() as i32,
                    (high[a] + margin).round() as i32,
                );
                let at = center_at[a];
                ((at - lo).max(0) as f64).max((hi - at).max(0) as f64)
            })
            .sum();
        let rate: f64 = OCTAVES
            .iter()
            .filter(|&&(cell, _)| Warp::has(cell, size))
            .map(|&(cell, amplitude)| amplitude * 3.0 / f64::from(cell))
            .sum();
        let spread = rate * width * self.texel;
        std::array::from_fn(|part| (moved[part] - spread, moved[part] + spread))
    }
}
