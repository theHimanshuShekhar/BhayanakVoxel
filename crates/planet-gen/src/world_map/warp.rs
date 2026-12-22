//! One shared warp for every map lookup (#417, generalising #362's Biome border warp).
//!
//! The map is a grid of texels: its elevation, its Rivers, its Biomes and the strata that follow
//! them are read at texel centres (38 m apart at 100 km on the 4096-texel map). **Every lookup
//! reads the map at a place the point is moved to** by a noise of five octaves, from 6.5 km cells
//! down to 100 m (`OCTAVES`), so the grid's straight lines and square steps do not show in the
//! Relief, the rivers or the Biomes, and the rivers stay in the valleys they carved because the
//! Relief and the rivers read the same moved place. The amplitudes are in metres (the #362 warp's
//! 2.5 texels of the old 77 m map, restated in metres and so the same physical warp at 4096, 2048
//! or the test map), and a coarse Voxel keeps the octaves as wide as four of its own.
//!
//! The displacement is a vector of three noises (a vector whose parts are continuous is
//! continuous on the whole sphere, which a displacement along a face's two axes is not at the
//! cube's edges), added to the point's unit direction. It is a displacement of the unit sphere in
//! radians: a physical displacement in metres over the Planet's radius in metres.

use crate::world_map::VOXELS_PER_POINT;
use crate::{Corners, distance, value_noise};
use brick_store::VOXELS_PER_METRE;

/// How tight [`Warp::warped_box`] bounds the displacement over a box.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BoxMode {
    /// The tightest: every lattice point of a small box.
    Exact,
    /// Each octave's own range over the box ([`Warp::octave_range`]): cheap and valid.
    Quick,
}

/// The most lattice cells along an axis that [`Warp::octave_range`] reads; past it, the amplitude.
const RANGE_CELLS: usize = 3;

/// The last box [`Warp::warped_box`] worked out on this thread: a brick's height bounds and
/// its channels ask for the same box one after the other.
#[derive(Clone, Copy, PartialEq)]
struct BoxKey {
    seed: u64,
    sea: u64,
    size: u64,
    low: [u64; 3],
    high: [u64; 3],
}

#[derive(Clone, Copy)]
struct BoxCache {
    key: BoxKey,
    result: ([f64; 3], [f64; 3]),
}

/// One cached lattice cell: (map uid, cell, its eight corner values).
type CornerSlot = (u64, [i32; 3], [f64; 8]);

thread_local! {
    static LAST_BOX: std::cell::Cell<Option<BoxCache>> = const { std::cell::Cell::new(None) };
    /// The corner values of the last cell of each octave and part that [`Warp::octave_range`]
    /// read on this thread.
    static CORNERS: std::cell::RefCell<[Option<CornerSlot>; SLOTS]> =
        const { std::cell::RefCell::new([None; SLOTS]) };
    /// The last box [`Warp::warped_box_quick`] worked out on this thread (a brick's ground
    /// bounds, its range views and its water asks all use the same unit box).
    static LAST_QUICK: std::cell::Cell<Option<BoxCache>> = const { std::cell::Cell::new(None) };
}

/// The corner values of lattice cell `first` of the noise salted `salt`, x slowest (corner
/// `(x, y, z)` at `4x + 2y + z`), kept in the thread's `slot` of [`CORNERS`].
fn cell_corners(slot: usize, salt: u64, first: [i32; 3]) -> [f64; 8] {
    CORNERS.with(|kept| {
        let slot = &mut kept.borrow_mut()[slot];
        match slot {
            Some((s, at, c)) if *s == salt && *at == first => *c,
            _ => {
                let c = std::array::from_fn(|i| {
                    let d = [i >> 2 & 1, i >> 1 & 1, i & 1].map(|d| d as i32);
                    crate::corner_value(salt, std::array::from_fn(|a| first[a] + d[a]))
                });
                *slot = Some((salt, first, c));
                c
            }
        }
    })
}

/// The octaves of the warp: (cell in lattice points, amplitude in metres). A cell of 65 536
/// points is 6.5 km (a lattice point is 10 cm). The long octave wanders by 192 m (2.5 texels of
/// the old 77 m map at 100 km), and the 819 m and 410 m octaves (61 m and 46 m) are kept at
/// level 11's Voxels, so the far ground is not a straight stair either. The sum of the
/// amplitudes, 403 m, is the most the warp moves a point.
pub(crate) const OCTAVES: [(i32, f64); 5] = [
    (65_536, 192.0),
    (16_384, 92.0),
    (8_192, 61.0),
    (4_096, 46.0),
    (1_024, 12.0),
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
    /// The warp's salt that `corners` are of.
    seed: u64,
    points: Vec<Point>,
    /// The point last found or added: the Voxels of a brick walk repeat one often.
    last: Option<Point>,
    caching: bool,
}

/// The displacement at one lattice point, for Voxels `size` apart.
#[derive(Clone, Copy)]
struct Point {
    /// The warp's salt, so that a cache that is used for another map does not answer with it.
    seed: u64,
    at: [i32; 3],
    /// How many octaves the Voxels' size keeps ([`Warp::kept`]).
    kept: usize,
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
        let (seed, kept) = (warp.seed, Warp::kept(size));
        let same = |p: &Point| p.at == at && p.kept == kept && p.seed == seed;
        // One point is asked for its fields, its rivers and its Biomes one after the other.
        if let Some(last) = self.last
            && same(&last)
        {
            return last.moved;
        }
        if self.caching
            && let Some(&hit) = self.points.iter().find(|p| same(p))
        {
            self.last = Some(hit);
            return hit.moved;
        }
        if self.seed != seed {
            (self.seed, self.corners) = (seed, Default::default());
        }
        let moved = warped(warp, at, size, &mut self.corners);
        let point = Point {
            seed,
            at,
            kept,
            moved,
        };
        if self.caching {
            if self.points.is_empty() {
                self.points.reserve_exact(128);
            }
            self.points.push(point);
        }
        self.last = Some(point);
        moved
    }
}

/// The displacement at lattice point `at` straight from the octaves, with the last corners in
/// `kept`.
fn warped(warp: &Warp, at: [i32; 3], size: f64, kept: &mut [Option<Corners>; SLOTS]) -> [f64; 3] {
    let mut total = [0.0f64; 3];
    for (k, &(cell, amplitude)) in OCTAVES.iter().enumerate() {
        if Warp::has(cell, size) {
            // The cell, the fraction in it and the fade are the same for the three parts: found
            // once (the same operations as `value_noise`, so the same bits).
            let shift = cell.trailing_zeros();
            let lattice = at.map(|p| p >> shift);
            let inverse = 1.0 / f64::from(cell);
            let fade = at
                .map(|p| f64::from(p & (cell - 1)) * inverse)
                .map(|t| t * t * (3.0 - 2.0 * t));
            for (part, total) in total.iter_mut().enumerate() {
                let slot = &mut kept[part * OCTAVES.len() + k];
                *total += amplitude * crate::lattice_noise(warp.salt(part, k), lattice, fade, slot);
            }
        }
    }
    total.map(|t| t * warp.inv_radius)
}

/// The cell of lattice points that the point `point`, `radius` from the centre, is in, as the
/// noises of a Planet whose sea level is `sea` lattice points out find it: the point brought to
/// sea level along its radius, rounded to a lattice point.
fn lattice_point_with(point: [f64; 3], sea: f64, radius: f64) -> [i32; 3] {
    let scale = sea / radius;
    point.map(|c| (c * scale).round() as i32)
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
    // brick of Voxels 1 wide), so 0.01 covers that and the rounding at a lattice point's edge.
    // (The bend grows with the square of the box's width, which a coarse brick's width does with
    // its Voxels' size.)
    let width = size.max(1.0);
    let margin = 0.01 * (width * width);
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

/// The warp of the map lookups (see the module documentation), for the Planet of one world map.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Warp {
    seed: u64,
    /// The radius of sea level in lattice points.
    sea: f64,
    /// Radians of the unit sphere per metre of displacement: one over the Planet's radius in
    /// metres. The shared warp's amplitudes are in metres, so the same physical displacement is
    /// the same angle on a Planet of any radius.
    inv_radius: f64,
}

impl Warp {
    /// The warp of the map of `seed` of a Planet of `radius` Voxels.
    pub fn new(seed: u64, radius: i32) -> Warp {
        Warp {
            seed: seed ^ 0x0b0d_e362_5eed_0001,
            sea: f64::from(radius) / VOXELS_PER_POINT,
            inv_radius: 1.0 / (f64::from(radius) / VOXELS_PER_METRE),
        }
    }

    /// The salt of octave `k` of part `part` of the displacement.
    fn salt(&self, part: usize, k: usize) -> u64 {
        self.seed
            ^ (part as u64 + 1).wrapping_mul(0xd6e8_feb8_6659_fd93)
            ^ (k as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)
    }

    /// How many octaves a Voxel `size` wide keeps: the longest ones, so the number says which.
    /// Every size with the same number has the same displacement.
    pub fn kept(size: f64) -> usize {
        OCTAVES
            .iter()
            .filter(|&&(cell, _)| Warp::has(cell, size))
            .count()
    }

    /// Whether the octave with `cell` lattice points is kept for Voxels `size` wide.
    fn has(cell: i32, size: f64) -> bool {
        f64::from(cell) * VOXELS_PER_POINT >= 4.0 * size
    }

    /// The most that any part of the displacement can be, in metres, for Voxels `size` wide.
    pub fn most_metres(&self, size: f64) -> f64 {
        OCTAVES
            .iter()
            .filter(|&&(cell, _)| Warp::has(cell, size))
            .map(|&(_, amplitude)| amplitude)
            .sum()
    }

    /// The most that any part of the displacement can be, in radians on the unit sphere, for
    /// Voxels `size` wide.
    pub fn most(&self, size: f64) -> f64 {
        self.most_metres(size) * self.inv_radius
    }

    /// How far to move the point `point` (a Voxel `size` wide, any distance from the centre) in the
    /// unit sphere's own units: the vector to add to its direction. `cache` keeps the lattice
    /// cells and, for a level-0 brick, the displacement at each lattice point (it only saves work;
    /// the result is the same without it). `radius` is the point's distance from the centre.
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn displacement_with_radius(
        &self,
        point: [f64; 3],
        radius: f64,
        size: f64,
        cache: &mut Cache,
    ) -> [f64; 3] {
        cache.moved(self, point, radius, size)
    }

    /// The unit direction that `point` is moved to by the warp for Voxels `size` wide: the
    /// direction itself displaced by the noise and brought back to the unit sphere, so it is a
    /// direction in its own right (the face projection of the map ignores any radial part, so
    /// this is the same place on the map that `direction + displacement` reads). The geometric
    /// queries of the Rivers and lakes assume unit directions, so the warp returns one.
    pub(crate) fn warped_direction(
        &self,
        point: [f64; 3],
        size: f64,
        cache: &mut Cache,
    ) -> [f64; 3] {
        let length = distance(point);
        let moved = cache.moved(self, point, length, size);
        let moved: [f64; 3] = std::array::from_fn(|a| point[a] / length + moved[a]);
        let length = distance(moved);
        moved.map(|c| c / length)
    }

    /// The direction `place` that the warp moves `target` to, for Voxels `size` wide, for tests
    /// and tools that walk a feature of the map on the Planet: `warped_direction(place) ==
    /// target`. Solved by fixed-point iteration on the direction, stepping by the error in the
    /// tangent plane.
    #[cfg(test)]
    pub(crate) fn inverse_direction(&self, target: [f64; 3], size: f64) -> [f64; 3] {
        let mut cache = Cache::default();
        let length = distance(target);
        let target: [f64; 3] = target.map(|c| c / length);
        let mut place = target;
        for _ in 0..32 {
            let current = self.warped_direction(place, size, &mut cache);
            let diff: [f64; 3] = std::array::from_fn(|a| target[a] - current[a]);
            let error = distance(diff);
            let next: [f64; 3] = std::array::from_fn(|a| place[a] + diff[a]);
            let length = distance(next);
            place = next.map(|c| c / length);
            if error < 1e-14 {
                break;
            }
        }
        place
    }

    /// A box of the unit sphere's coordinates that holds the warped direction of every point in
    /// the box `(unit_low, unit_high)` of unit directions (not the eight corners of the box only:
    /// every unit direction in it), for Voxels `size` wide: each part of the direction plus the
    /// displacement at the lattice point it rounds to (#417).
    ///
    /// The displacement is constant on the unit-cell region of each lattice point
    /// (`lattice_point_with`), so for a small box (a brick, up to ten lattice cells along a side)
    /// every lattice point it touches is read, and the bound is exact but for the normalization
    /// to the unit sphere, whose range is bounded from each cell's raw box. For a larger box the
    /// displacement is bounded on a grid of at most five lattice points along each axis plus
    /// the Lipschitz bound between them: a value noise of cell `c` moves by at most `3/c` per
    /// lattice point along any axis, and the sum of the octaves by the sum of their rates.
    pub fn warped_box(
        &self,
        unit_low: [f64; 3],
        unit_high: [f64; 3],
        size: f64,
    ) -> ([f64; 3], [f64; 3]) {
        let key = BoxKey {
            seed: self.seed,
            sea: self.sea.to_bits(),
            size: size.to_bits(),
            low: unit_low.map(f64::to_bits),
            high: unit_high.map(f64::to_bits),
        };
        if let Some((result, hit)) = LAST_BOX.with(|last| {
            let last = last.get();
            last.filter(|l| l.key == key).map(|l| (l.result, true))
        }) && hit
        {
            return result;
        }
        let result = self.warped_box_uncached(unit_low, unit_high, size);
        LAST_BOX.with(|last| last.set(Some(BoxCache { key, result })));
        result
    }

    /// [`Warp::warped_box`] without the thread's last-box cache.
    fn warped_box_uncached(
        &self,
        unit_low: [f64; 3],
        unit_high: [f64; 3],
        size: f64,
    ) -> ([f64; 3], [f64; 3]) {
        self.warped_box_with(unit_low, unit_high, size, BoxMode::Exact)
    }

    /// [`Warp::warped_box`] for a bound that only has to hold (not to find texels with), with a
    /// thread's last-box cache of its own, and without reading the lattice points of a small box:
    /// each octave is bounded by its own range over the box.
    pub(crate) fn warped_box_quick(
        &self,
        unit_low: [f64; 3],
        unit_high: [f64; 3],
        size: f64,
    ) -> ([f64; 3], [f64; 3]) {
        let key = BoxKey {
            seed: self.seed,
            sea: self.sea.to_bits(),
            size: size.to_bits(),
            low: unit_low.map(f64::to_bits),
            high: unit_high.map(f64::to_bits),
        };
        if let Some(hit) = LAST_QUICK.with(|last| last.get().filter(|l| l.key == key)) {
            return hit.result;
        }
        let result = self.warped_box_with(unit_low, unit_high, size, BoxMode::Quick);
        LAST_QUICK.with(|last| last.set(Some(BoxCache { key, result })));
        result
    }

    fn warped_box_with(
        &self,
        unit_low: [f64; 3],
        unit_high: [f64; 3],
        size: f64,
        mode: BoxMode,
    ) -> ([f64; 3], [f64; 3]) {
        let exact = mode == BoxMode::Exact;
        let margin = 0.001;
        let lo = unit_low.map(|v| (v * self.sea - margin).round() as i32);
        let hi = unit_high.map(|v| (v * self.sea + margin).round() as i32);
        let mut active_buf = [(0usize, 0i32, 0.0f64); OCTAVES.len()];
        let mut n_active = 0;
        for (k, &(cell, amplitude)) in OCTAVES.iter().enumerate() {
            if Warp::has(cell, size) {
                active_buf[n_active] = (k, cell, amplitude);
                n_active += 1;
            }
        }
        if n_active == 0 {
            return (unit_low, unit_high);
        }
        let active = &active_buf[..n_active];
        // A pruning bound takes each octave's own range over the box, cells crossed or not: no
        // grid, and no lattice points.
        if !exact {
            let (mut least, mut most) = ([0.0f64; 3], [0.0f64; 3]);
            for &(k, cell, amplitude) in active {
                let (low, high) = self.octave_range(k, cell, amplitude, &lo, &hi);
                for a in 0..3 {
                    least[a] += low[a];
                    most[a] += high[a];
                }
            }
            let raw_low = std::array::from_fn(|a| unit_low[a] + least[a] * self.inv_radius);
            let raw_high = std::array::from_fn(|a| unit_high[a] + most[a] * self.inv_radius);
            return Self::normalized_box(raw_low, raw_high);
        }
        let count = (0..3).fold(1i64, |n, a| {
            n.saturating_mul(i64::from(hi[a]) - i64::from(lo[a]) + 1)
        });
        // A small box reads every lattice point it touches: the tightest bound, which the
        // bricks near the ground rest on.
        if count <= 1024 && (0..3).all(|a| hi[a] - lo[a] <= 11) {
            return self.warped_box_exact(unit_low, unit_high, &lo, &hi, active);
        }
        // The octaves with one cell over the whole box are bounded at its corners, exactly; the
        // rest (a box over a boundary of a cell, or a big one) by the grid below.
        let mut grid_buf = [(0usize, 0i32, 0.0f64); OCTAVES.len()];
        let mut n_grid = 0;
        let mut corner_least = [0.0f64; 3];
        let mut corner_most = [0.0f64; 3];
        for &(k, cell, amplitude) in active {
            let shift = cell.trailing_zeros();
            if (0..3).all(|a| lo[a] >> shift == hi[a] >> shift) {
                let (least, most) = self.octave_range(k, cell, amplitude, &lo, &hi);
                for a in 0..3 {
                    corner_least[a] += least[a];
                    corner_most[a] += most[a];
                }
            } else {
                grid_buf[n_grid] = (k, cell, amplitude);
                n_grid += 1;
            }
        }
        if n_grid == 0 {
            let raw_low = std::array::from_fn(|a| unit_low[a] + corner_least[a] * self.inv_radius);
            let raw_high = std::array::from_fn(|a| unit_high[a] + corner_most[a] * self.inv_radius);
            return Self::normalized_box(raw_low, raw_high);
        }
        let active = &grid_buf[..n_grid];
        // A grid of integer lattice points covering the box: up to five points along each axis.
        let mut grid = [[0i32; 5]; 3];
        let mut lengths = [0usize; 3];
        let mut half_steps = [0.0f64; 3];
        for a in 0..3 {
            let lo_a = i64::from(lo[a]);
            let hi_a = i64::from(hi[a]);
            let span = (hi_a - lo_a).max(0);
            if span == 0 {
                grid[a][0] = lo_a as i32;
                lengths[a] = 1;
                continue;
            }
            let steps = ((span + 7) / 8 + 1).clamp(2, 5);
            for i in 0..steps {
                let at = (lo_a + span * i / (steps - 1)) as i32;
                if lengths[a] == 0 || grid[a][lengths[a] - 1] != at {
                    grid[a][lengths[a]] = at;
                    lengths[a] += 1;
                }
            }
            let gap = (span + steps - 2) / (steps - 1);
            half_steps[a] = gap as f64 / 2.0;
        }
        let (nx, ny, nz) = (lengths[0], lengths[1], lengths[2]);
        let mut sum = [[0.0f64; 3]; 125];
        let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
        for &(k, cell, amplitude) in active {
            let shift = cell.trailing_zeros();
            let inv_cell = 1.0 / f64::from(cell);
            let fade = |p: i32| {
                let t = f64::from(p & (cell - 1)) * inv_cell;
                t * t * (3.0 - 2.0 * t)
            };
            let mut axis_cells = [[0i32; 5]; 3];
            let mut axis_at = [[0usize; 5]; 3];
            let mut axis_fade = [[0.0f64; 5]; 3];
            let mut axis_count = [0usize; 3];
            for a in 0..3 {
                for i in 0..lengths[a] {
                    let p = grid[a][i];
                    let c = p >> shift;
                    let mut index = axis_count[a];
                    #[allow(clippy::needless_range_loop)]
                    for j in 0..axis_count[a] {
                        if axis_cells[a][j] == c {
                            index = j;
                            break;
                        }
                    }
                    if index == axis_count[a] {
                        axis_cells[a][index] = c;
                        axis_count[a] += 1;
                    }
                    axis_at[a][i] = index;
                    axis_fade[a][i] = fade(p);
                }
            }
            let (cx, cy, cz) = (axis_count[0], axis_count[1], axis_count[2]);
            let mut values = [[0.0f64; 8]; 125];
            #[allow(clippy::needless_range_loop)]
            for part in 0..3 {
                let salt = self.salt(part, k);
                let mut slot = 0;
                for ix in 0..cx {
                    for iy in 0..cy {
                        for iz in 0..cz {
                            let x = axis_cells[0][ix];
                            let y = axis_cells[1][iy];
                            let z = axis_cells[2][iz];
                            values[slot] = std::array::from_fn(|i| {
                                let d = [i & 1, i >> 1 & 1, i >> 2 & 1].map(|d| d as i32);
                                crate::corner_value(salt, [x + d[0], y + d[1], z + d[2]])
                            });
                            slot += 1;
                        }
                    }
                }
                for ix in 0..nx {
                    let fx = axis_fade[0][ix];
                    for iy in 0..ny {
                        let fy = axis_fade[1][iy];
                        for iz in 0..nz {
                            let c = &values
                                [(axis_at[0][ix] * cy + axis_at[1][iy]) * cz + axis_at[2][iz]];
                            let x00 = lerp(c[0], c[1], fx);
                            let x10 = lerp(c[2], c[3], fx);
                            let x01 = lerp(c[4], c[5], fx);
                            let x11 = lerp(c[6], c[7], fx);
                            let y0 = lerp(x00, x10, fy);
                            let y1 = lerp(x01, x11, fy);
                            let v = lerp(y0, y1, axis_fade[2][iz]) * 2.0 - 1.0;
                            sum[(ix * ny + iy) * nz + iz][part] += amplitude * v;
                        }
                    }
                }
            }
        }
        let mut least = [f64::INFINITY; 3];
        let mut most = [f64::NEG_INFINITY; 3];
        for point in &sum[..nx * ny * nz] {
            for part in 0..3 {
                let moved = point[part] * self.inv_radius;
                least[part] = least[part].min(moved);
                most[part] = most[part].max(moved);
            }
        }
        let rate: f64 = active
            .iter()
            .map(|&(_, cell, amplitude)| amplitude * 3.0 / f64::from(cell))
            .sum();
        let slack = rate * half_steps.iter().sum::<f64>() * self.inv_radius;
        let raw_low: [f64; 3] = std::array::from_fn(|a| {
            unit_low[a] + least[a] + corner_least[a] * self.inv_radius - slack
        });
        let raw_high: [f64; 3] = std::array::from_fn(|a| {
            unit_high[a] + most[a] + corner_most[a] * self.inv_radius + slack
        });
        Self::normalized_box(raw_low, raw_high)
    }

    /// The box `(raw_low, raw_high)` of raw vectors `point + displacement` held to directions:
    /// each vector's norm lies between the norms of the box's nearest and farthest points from
    /// the centre, and the box of each part divided by those norms bounds the part of its
    /// direction. `None` if the raw box comes near the centre.
    fn normalized_box(raw_low: [f64; 3], raw_high: [f64; 3]) -> ([f64; 3], [f64; 3]) {
        let (least_chord, most_chord) = (0..3).fold((0.0f64, 0.0f64), |(nearest, farthest), a| {
            let near = if raw_low[a] <= 0.0 && raw_high[a] >= 0.0 {
                0.0
            } else if raw_low[a] > 0.0 {
                raw_low[a]
            } else {
                raw_high[a]
            };
            let far = raw_low[a].abs().max(raw_high[a].abs());
            (nearest + near * near, farthest + far * far)
        });
        let least_chord = least_chord.sqrt();
        let most_chord = most_chord.sqrt();
        if least_chord < 0.5 {
            // The box is too near the centre to bound a direction: the whole sphere.
            return ([-1.0; 3], [1.0; 3]);
        }
        let low: [f64; 3] = std::array::from_fn(|a| {
            if raw_low[a] >= 0.0 {
                raw_low[a] / most_chord
            } else {
                raw_low[a] / least_chord
            }
        });
        let high: [f64; 3] = std::array::from_fn(|a| {
            if raw_high[a] >= 0.0 {
                raw_high[a] / least_chord
            } else {
                raw_high[a] / most_chord
            }
        });
        (low, high)
    }

    /// The least and the greatest of octave `k` (a lattice `cell`, `amplitude` metres) of each of
    /// the three parts over the lattice points from `lo` to `hi`: exact. In one lattice cell the
    /// noise is linear in each axis' faded fraction alone, and the fade is monotone, so over a box
    /// cut at the lattice planes it has its extremes at the corners of the pieces; only those are
    /// read. A box over more than [`RANGE_CELLS`] cells along an axis is bounded by the
    /// amplitude.
    fn octave_range(
        &self,
        k: usize,
        cell: i32,
        amplitude: f64,
        lo: &[i32; 3],
        hi: &[i32; 3],
    ) -> ([f64; 3], [f64; 3]) {
        let shift = cell.trailing_zeros();
        let first = lo.map(|p| p >> shift);
        let cells: [usize; 3] = std::array::from_fn(|a| ((hi[a] >> shift) - first[a] + 1) as usize);
        if cells.iter().any(|&n| n > RANGE_CELLS) {
            return ([-amplitude; 3], [amplitude; 3]);
        }
        // Each axis' cuts: the box's ends and the lattice planes between them, each as the lattice
        // step it is past and the faded fraction after that step.
        let inv_cell = 1.0 / f64::from(cell);
        let fade = |p: i32| {
            let t = f64::from(p & (cell - 1)) * inv_cell;
            t * t * (3.0 - 2.0 * t)
        };
        let mut cuts = [[(0usize, 0.0f64); RANGE_CELLS + 1]; 3];
        let mut count = [0usize; 3];
        for a in 0..3 {
            cuts[a][0] = (0, fade(lo[a]));
            for (i, cut) in cuts[a].iter_mut().enumerate().take(cells[a]).skip(1) {
                *cut = (i, 0.0);
            }
            cuts[a][cells[a]] = (cells[a] - 1, fade(hi[a]));
            count[a] = cells[a] + 1;
        }
        let points: [usize; 3] = std::array::from_fn(|a| cells[a] + 1);
        let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let mut least = [0.0f64; 3];
        let mut most = [0.0f64; 3];
        for part in 0..3 {
            let salt = self.salt(part, k);
            // The lattice values over the box, x slowest.
            let mut values = [0.0f64; (RANGE_CELLS + 1) * (RANGE_CELLS + 1) * (RANGE_CELLS + 1)];
            let (ny, nz) = (points[1], points[2]);
            if cells == [1; 3] {
                // The cell of a long octave is the same over thousands of bricks: its eight
                // corners are kept per thread, per octave and part.
                values[..8].copy_from_slice(&cell_corners(part * OCTAVES.len() + k, salt, first));
            } else {
                for x in 0..points[0] {
                    for y in 0..ny {
                        for z in 0..nz {
                            values[(x * ny + y) * nz + z] = crate::corner_value(
                                salt,
                                [
                                    first[0] + x as i32,
                                    first[1] + y as i32,
                                    first[2] + z as i32,
                                ],
                            );
                        }
                    }
                }
            }
            let mut low = f64::INFINITY;
            let mut high = f64::NEG_INFINITY;
            for &(x, tx) in &cuts[0][..count[0]] {
                for &(y, ty) in &cuts[1][..count[1]] {
                    let along_z = |x: usize, y: usize, z: usize, t: f64| {
                        let at = (x * ny + y) * nz + z;
                        lerp(values[at], values[at + 1], t)
                    };
                    for &(z, tz) in &cuts[2][..count[2]] {
                        let value = lerp(
                            lerp(along_z(x, y, z, tz), along_z(x, y + 1, z, tz), ty),
                            lerp(along_z(x + 1, y, z, tz), along_z(x + 1, y + 1, z, tz), ty),
                            tx,
                        );
                        low = low.min(value);
                        high = high.max(value);
                    }
                }
            }
            least[part] = amplitude * (low * 2.0 - 1.0);
            most[part] = amplitude * (high * 2.0 - 1.0);
        }
        (least, most)
    }

    /// The exact [`Warp::warped_box`] for a small box: every lattice point in the box is read,
    /// with each octave's trilinear grid interpolated separably along x, y and z so that
    /// neighbouring lattice points share the work, and each lattice point's unit cell is
    /// normalized on its own so that the bound stays tight for a brick.
    fn warped_box_exact(
        &self,
        unit_low: [f64; 3],
        unit_high: [f64; 3],
        lo: &[i32; 3],
        hi: &[i32; 3],
        active: &[(usize, i32, f64)],
    ) -> ([f64; 3], [f64; 3]) {
        let inv_sea = 1.0 / self.sea;
        let dims: [usize; 3] = std::array::from_fn(|a| (hi[a] - lo[a] + 1) as usize);
        let (nx, ny, nz) = (dims[0], dims[1], dims[2]);
        let total = nx * ny * nz;
        let mut sum = vec![[0.0f64; 3]; total];
        let mut kept = [None; SLOTS];
        let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let mut xv: Vec<[f64; 4]> = vec![[0.0; 4]; nx];
        let mut yv: Vec<[f64; 2]> = vec![[0.0; 2]; nx * ny];
        for &(k, cell, amplitude) in active {
            let shift = cell.trailing_zeros();
            let single = (0..3).all(|a| lo[a] >> shift == hi[a] >> shift);
            if !single {
                for ix in 0..nx {
                    for iy in 0..ny {
                        for iz in 0..nz {
                            let at = [lo[0] + ix as i32, lo[1] + iy as i32, lo[2] + iz as i32];
                            let slot = (ix * ny + iy) * nz + iz;
                            for part in 0..3 {
                                let cache = &mut kept[part * OCTAVES.len() + k];
                                sum[slot][part] +=
                                    amplitude * value_noise(self.salt(part, k), at, cell, cache);
                            }
                        }
                    }
                }
                continue;
            }
            let inv_cell = 1.0 / f64::from(cell);
            let fade = |p: i32| {
                let t = f64::from(p & (cell - 1)) * inv_cell;
                t * t * (3.0 - 2.0 * t)
            };
            let fx: Vec<f64> = (0..nx).map(|ix| fade(lo[0] + ix as i32)).collect();
            let fy: Vec<f64> = (0..ny).map(|iy| fade(lo[1] + iy as i32)).collect();
            let fz: Vec<f64> = (0..nz).map(|iz| fade(lo[2] + iz as i32)).collect();
            let lattice = lo.map(|p| p >> shift);
            #[allow(clippy::needless_range_loop)]
            for part in 0..3 {
                let salt = self.salt(part, k);
                // A single point's box is asked for brick after brick of the same cell.
                let kept = cell_corners(part * OCTAVES.len() + k, salt, lattice);
                // x fastest here: corner `(x, y, z)` at `x + 2y + 4z`.
                let c: [f64; 8] =
                    std::array::from_fn(|i| kept[(i & 1) << 2 | (i & 2) | (i >> 2 & 1)]);
                for ix in 0..nx {
                    let t = fx[ix];
                    xv[ix] = [
                        lerp(c[0], c[1], t),
                        lerp(c[2], c[3], t),
                        lerp(c[4], c[5], t),
                        lerp(c[6], c[7], t),
                    ];
                }
                for ix in 0..nx {
                    let x = xv[ix];
                    for iy in 0..ny {
                        let t = fy[iy];
                        yv[ix * ny + iy] = [lerp(x[0], x[1], t), lerp(x[2], x[3], t)];
                    }
                }
                for ix in 0..nx {
                    for iy in 0..ny {
                        let y = yv[ix * ny + iy];
                        let base = (ix * ny + iy) * nz;
                        for iz in 0..nz {
                            let v = lerp(y[0], y[1], fz[iz]) * 2.0 - 1.0;
                            sum[base + iz][part] += amplitude * v;
                        }
                    }
                }
            }
        }
        let mut least = [f64::INFINITY; 3];
        let mut most = [f64::NEG_INFINITY; 3];
        for ix in 0..nx {
            let x = lo[0] + ix as i32;
            for iy in 0..ny {
                let y = lo[1] + iy as i32;
                for iz in 0..nz {
                    let z = lo[2] + iz as i32;
                    let at = [x, y, z];
                    let cell_low: [f64; 3] = std::array::from_fn(|a| {
                        unit_low[a].max((f64::from(at[a]) - 0.5) * inv_sea)
                    });
                    let cell_high: [f64; 3] = std::array::from_fn(|a| {
                        unit_high[a].min((f64::from(at[a]) + 0.5) * inv_sea)
                    });
                    if (0..3).any(|a| cell_low[a] > cell_high[a]) {
                        continue;
                    }
                    let moved = sum[(ix * ny + iy) * nz + iz].map(|v| v * self.inv_radius);
                    let raw_low: [f64; 3] = std::array::from_fn(|a| cell_low[a] + moved[a]);
                    let raw_high: [f64; 3] = std::array::from_fn(|a| cell_high[a] + moved[a]);
                    let (low, high) = Self::normalized_box(raw_low, raw_high);
                    for a in 0..3 {
                        least[a] = least[a].min(low[a]);
                        most[a] = most[a].max(high[a]);
                    }
                }
            }
        }
        if least[0] == f64::INFINITY {
            return (unit_low, unit_high);
        }
        (least, most)
    }
}

/// A box of the unit sphere's coordinates that holds the directions of every convex combination
/// of `points` (a hull of points that are not at the centre): `None` if any is at the centre or
/// the hull is too wide to bound tightly.
pub(crate) fn direction_box(points: &[[f64; 3]]) -> Option<([f64; 3], [f64; 3])> {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for p in points {
        let length = distance(*p);
        if length <= 0.0 {
            return None;
        }
        for a in 0..3 {
            let d = p[a] / length;
            low[a] = low[a].min(d);
            high[a] = high[a].max(d);
        }
    }
    // A convex combination p of unit corners has |p| >= sqrt(1 - D^2 / 2), where D is the
    // largest chord between any two corners, and D <= sqrt(sum of the coordinate spans squared).
    let span2: f64 = (0..3)
        .map(|a| (high[a] - low[a]) * (high[a] - low[a]))
        .sum();
    if span2 >= 0.5 {
        return None;
    }
    let factor = 1.0 / (1.0 - 0.5 * span2).sqrt();
    let low = std::array::from_fn(|a| {
        if low[a] < 0.0 {
            low[a] * factor
        } else {
            low[a]
        }
    });
    let high = std::array::from_fn(|a| {
        if high[a] > 0.0 {
            high[a] * factor
        } else {
            high[a]
        }
    });
    Some((low, high))
}

/// The eight corners of the box `(low, high)`.
pub(crate) fn box_corners((low, high): ([f64; 3], [f64; 3])) -> [[f64; 3]; 8] {
    std::array::from_fn(|k| std::array::from_fn(|a| if k >> a & 1 == 0 { low[a] } else { high[a] }))
}

impl Warp {
    /// A box of the unit sphere's coordinates that holds the unit direction of the warped place
    /// of every point in the hull of `points`, for Voxels `size` wide: the box of the directions
    /// grown by the range of [`Warp::range`] over the box. `None` if the box holds the centre.
    pub fn warped_unit_box(&self, points: &[[f64; 3]], size: f64) -> Option<([f64; 3], [f64; 3])> {
        let (unit_low, unit_high) = direction_box(points)?;
        Some(self.warped_box(unit_low, unit_high, size))
    }

    /// Expand a face position box `(x, y)` (position coordinates, where texel `i` covers
    /// `[i, i + 1]`) by the warp's range for Voxels `size` wide: the least and greatest face
    /// position that any point of the box can be moved to. See the #362 `WorldMap::warp_box` for
    /// the derivation.
    pub fn warp_box(
        &self,
        size_texels: u32,
        face: usize,
        x: (f64, f64),
        y: (f64, f64),
        size: f64,
    ) -> ((f64, f64), (f64, f64)) {
        let map_size = f64::from(size_texels);
        let [n, u, v] = super::FACES[face].map(|axis| axis.map(f64::from));
        let m = self.most(size);
        let ratio = |coord: f64| super::warp(2.0 * coord / map_size - 1.0);
        let (a0, a1) = (ratio(x.0), ratio(x.1));
        let (b0, b1) = (ratio(y.0), ratio(y.1));
        let a_max = a0.abs().max(a1.abs());
        let b_max = b0.abs().max(b1.abs());
        let l_max = (1.0 + a_max * a_max + b_max * b_max).sqrt();
        let lengths: &[f64] = if l_max > 1.0 { &[1.0, l_max] } else { &[1.0] };
        let dot = |p: [f64; 3], q: [f64; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
        let extent = |lo: f64, hi: f64, axis: [f64; 3]| -> (f64, f64) {
            let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
            for l in lengths {
                for k in 0..8usize {
                    let moved = [
                        if k & 1 == 0 { -m } else { m },
                        if k & 2 == 0 { -m } else { m },
                        if k & 4 == 0 { -m } else { m },
                    ];
                    let den = 1.0 + l * dot(n, moved);
                    let num = l * dot(axis, moved);
                    for a in [lo, hi] {
                        let at = (a + num) / den;
                        least = least.min(at);
                        most = most.max(at);
                    }
                }
            }
            // `unwarp` and what follows only ever rise (rounding does not change that), so the
            // ends of `at` are the ends of the coordinate: two square roots, not one a corner.
            let coord = |at: f64| (super::unwarp(at) + 1.0) / 2.0 * map_size;
            (coord(least), coord(most))
        };
        let (xs, ys) = (extent(a0, a1, u), extent(b0, b1, v));
        (
            (x.0.min(xs.0), x.1.max(xs.1)),
            (y.0.min(ys.0), y.1.max(ys.1)),
        )
    }
}
