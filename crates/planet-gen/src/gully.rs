//! The 8 m gully pass near the player (#419, `docs/terrain.md`, "The gully pass").
//!
//! Stream-power erosion without uplift on an 8 m grid, in tiles of 1 km with 256 m margins. Only
//! the high-pass of the change is kept, so the pass cuts gullies and leaves ribs between them and
//! never moves the map's valleys or rivers. A tile is a pure function of the seed and its place:
//! the same at any thread count and in any build order. The ground adds the tiles' blend to the
//! detail, before the strata's step and the rivers' channels.
//!
//! **The grid.** Each cube face has a lattice of `cells` by `cells` 8 m cells (about: the map's
//! warp keeps them within a sixth of each other), in [`CORE`]-cell tiles that reach [`MARGIN`]
//! cells past their core on every side, and past the face's edge. Tiles of one face share their
//! lattice points, so their inputs are the same where they overlap.
//!
//! **The blend.** A tile's weight is 1 in the middle of its core and falls smoothly to 0 at the
//! outer edge of its margin, so it depends on the place alone. The tiles over a point, of one face
//! or of two or three at the cube's edges and corners, are summed in the order of face, row and
//! column and divided by the weights' sum, so the result is between the least and greatest of them.
//!
//! **The fades.** Away from the player the gullies weaken with the Voxel's size (the mip level) and
//! are gone from 3.2 m Voxels up, about 3 km away. Near the sea they fade with the height, and in a
//! tile they fade near rivers' and lakes' water and Glaciers, so that their levels hold.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use brick_store::VOXELS_PER_METRE;

use crate::detail::{self, Detail};
use crate::rivers::Near;
use crate::world_map::{FACES, WorldMap, unwarp, warp};

/// Cells along a tile's core: 1 km of 8 m cells.
const CORE: i32 = 128;
/// Cells of a tile's margin on each side: 256 m.
const MARGIN: i32 = 32;
/// Cells of the band across a border in which the two tiles' weights cross: the two margins.
const BAND: f64 = (2 * MARGIN) as f64;
/// Lattice points along a side of a tile, margins included.
const SIDE: usize = (CORE + 2 * MARGIN) as usize + 1;
/// The size of the Voxels that the input surface is sampled with: 32 m, so it has the detail's
/// octaves down to 128 m only. With the finer ones the water stopped in their hollows and the pass
/// made short pits, not gullies.
const INPUT_SIZE: f64 = 640.0;
/// Lattice cells between samples of the input surface (16 m), and of the hardness (64 m).
const INPUT_STEP: usize = 2;
const HARD_STEP: usize = 8;
/// Stored values are Voxels times this.
const UNIT: f64 = 32.0;

/// The deepest a gully is cut below the surface it was made on, and the highest a rib stands over
/// it, in Voxels: 7 m and 3 m. A soft clamp keeps every value inside them.
pub(crate) const CUT: f64 = 7.0 * VOXELS_PER_METRE;
pub(crate) const RIB: f64 = 3.0 * VOXELS_PER_METRE;
/// Where the gullies begin and where they are whole, in Voxels above the sea: 1 m and 25 m.
const SEA_FADE: (f64, f64) = (VOXELS_PER_METRE, 25.0 * VOXELS_PER_METRE);
/// How far, in cells, the place the ground reads the tiles at may be from the point it is asked
/// at: the ground reads them at the point's lattice point on the sea sphere, at most 9 cm
/// from it, and a cell is at least 4 m.
const LATTICE_SLACK: f64 = 0.03;
/// The distance from water and ice over which a tile's gullies come in, in cells: 48 m.
const WET_FADE: f64 = 6.0;
/// A box wider than this many times its Voxels takes the global bounds: it is a question about
/// finer ground than its own (is a coarse brick solid at level 0?), and building the tiles that
/// answer it would build them kilometres from the player.
const WIDE: f64 = 128.0;

/// The stream-power pass. A point of a tile depends only on the ground within [`AREA_REACH`] cells
/// upstream and [`STEPS`] downstream of it, and the high-pass on twice [`BLUR`] round it: about the
/// margin, so that two tiles make the same gullies where their weights are alike.
///
/// Its erodibility (`F = K sqrt(A - A_c) / L` of an implicit step, `A` in square metres and `L` in
/// metres), the area under which no channel forms and the area over which it grows no stronger (the
/// map's valleys carry what is more), and the share of each point's distance to its neighbours'
/// mean that the hillslopes' diffusion takes at a step.
const AREA_REACH: usize = 30;
const STEPS: usize = 7;
const ERODIBILITY: f64 = 0.1;
const CHANNEL_AREA: f64 = 400.0;
const MOST_AREA: f64 = 20_000.0;
const DIFFUSION: f64 = 0.05;
/// How much deeper the kept high-pass is made than the erosion left it: as it was left, half of the
/// ground moved by under 0.7 m, which no eye finds among the detail's bumps.
const DEPTH: f64 = 3.0;
/// The half width of the box blur of the high-pass, in cells, run twice.
const BLUR: usize = 6;
/// Sweeps that raise a hollow of the routing surface towards its way out.
const FILLS: usize = 4;
/// The seed noise that decides where the water first gathers on an even slope: (cells, metres).
const NOISE: [(i32, f64); 2] = [(4, 0.25), (2, 0.1)];
const NOISE_SALT: u64 = 0x5b8d_1c73_90ae_f241;

/// The share of the gullies that Voxels `size` wide have: whole up to 40 cm (level 3), then less
/// with each level, and none from 3.2 m (level 6) up. Level L starts 2^L times `d0` from the eye,
/// so at 1080p they are whole to about 600 m and gone from about 2.5 km.
pub(crate) fn size_weight(size: f64) -> f64 {
    if size < 16.0 {
        1.0
    } else if size < 32.0 {
        0.75
    } else if size < 64.0 {
        0.4
    } else {
        0.0
    }
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The share of the gullies at `height` Voxels above the sea.
fn sea_weight(height: f64) -> f64 {
    smooth((height - SEA_FADE.0) / (SEA_FADE.1 - SEA_FADE.0))
}

/// The share of the gullies that the ground has where Voxels are `size` wide and the ground
/// without them is `height` Voxels above the sea: what [`Gullies::blend`] is scaled by.
pub(crate) fn share(size: f64, height: f64) -> f64 {
    size_weight(size) * sea_weight(height)
}

/// A tile by its face, column and row: its place in the sum's order.
type Key = (u8, u16, u16);

/// One tile: the gullies' height over the ground at each lattice point, in Voxels times [`UNIT`].
type Tile = Box<[i16]>;

/// The bytes a tile holds.
pub(crate) const TILE_BYTES: u64 = (SIDE * SIDE * 2) as u64;

type Slot = Arc<OnceLock<Arc<Tile>>>;

#[derive(Default)]
struct Tiles {
    slots: BTreeMap<Key, (u64, Slot)>,
    clock: u64,
}

thread_local! {
    /// The tiles this thread read last, so that a walk over the Voxels of a brick takes no lock.
    static RECENT: RefCell<Vec<(u64, Key, Arc<Tile>)>> = const { RefCell::new(Vec::new()) };
}
const RECENT_TILES: usize = 6;

/// The gully tiles of one Planet, shared by its clones and every thread that reads it.
pub(crate) struct Gullies {
    map: Arc<WorldMap>,
    detail: Detail,
    /// Tiles along a face.
    per_face: i32,
    /// Sets this cache's tiles apart in the threads' [`RECENT`].
    id: u64,
    /// The most tiles held.
    room: usize,
    tiles: Mutex<Tiles>,
    built: AtomicUsize,
}

impl Gullies {
    /// The tiles of the Planet of `map`, none built yet, with room for `budget` bytes of them.
    pub fn new(map: Arc<WorldMap>, detail: Detail, budget: u64) -> Gullies {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let metres = f64::from(map.radius()) / VOXELS_PER_METRE;
        // A face is about 1.5 radii of arc across on the map's warp.
        let per_face = ((metres * 1.5 / f64::from(CORE * 8)) as i32 + 1).max(1);
        Gullies {
            map,
            detail,
            per_face,
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            room: ((budget / TILE_BYTES) as usize).max(1),
            tiles: Mutex::default(),
            built: AtomicUsize::new(0),
        }
    }

    /// Tiles built since the start, tiles held now, and the most held.
    pub fn counts(&self) -> (usize, usize, usize) {
        let held = self.tiles.lock().expect("gully tiles").slots.len();
        (self.built.load(Ordering::Relaxed), held, self.room)
    }

    fn cells(&self) -> f64 {
        f64::from(self.per_face * CORE)
    }

    /// The unit direction of the lattice place `(x, y)`, in cells, on `face`.
    fn direction(&self, face: usize, x: f64, y: f64) -> [f64; 3] {
        let [n, u, v] = FACES[face].map(|axis| axis.map(f64::from));
        let (a, b) = (
            warp(2.0 * x / self.cells() - 1.0),
            warp(2.0 * y / self.cells() - 1.0),
        );
        let cube: [f64; 3] = std::array::from_fn(|k| n[k] + a * u[k] + b * v[k]);
        let length = crate::distance(cube);
        cube.map(|c| c / length)
    }

    /// Where `point` (any length) is on the lattice of `face`, if it is on the face's side of the
    /// Planet.
    fn place(&self, face: usize, point: [f64; 3]) -> Option<(f64, f64)> {
        let [n, u, v] = FACES[face].map(|axis| axis.map(f64::from));
        let dot = |w: [f64; 3]| point[0] * w[0] + point[1] * w[1] + point[2] * w[2];
        let depth = dot(n);
        if depth <= 0.0 {
            return None;
        }
        let along = |axis| (unwarp(dot(axis) / depth) + 1.0) / 2.0 * self.cells();
        Some((along(u), along(v)))
    }

    /// The first and last tiles along an axis that reach the cells from `low` to `high`.
    fn span(&self, low: f64, high: f64) -> (i32, i32) {
        let core = f64::from(CORE);
        let first = ((low - f64::from(MARGIN)) / core).floor() as i32;
        let last = ((high + f64::from(MARGIN)) / core).floor() as i32;
        (first.max(0), last.min(self.per_face - 1))
    }

    /// `read` of the tile at `key`. A tile this thread read lately is read where it is: no
    /// lock, and no count of its holders to share a cache line with the other threads over.
    fn with_tile<R>(&self, key: Key, read: impl Fn(&[i16]) -> R) -> R {
        let recent = RECENT.with_borrow(|recent| {
            recent
                .iter()
                .find(|(id, k, _)| (*id, *k) == (self.id, key))
                .map(|(_, _, tile)| read(tile))
        });
        recent.unwrap_or_else(|| read(&self.tile(key)))
    }

    /// The tile at `key`, built by the first thread that asks and waited for by the others that ask
    /// while it is. No lock is held while it is built.
    fn tile(&self, key: Key) -> Arc<Tile> {
        let slot = {
            let mut tiles = self.tiles.lock().expect("gully tiles");
            tiles.clock += 1;
            let now = tiles.clock;
            match tiles.slots.get_mut(&key) {
                Some((used, slot)) => {
                    *used = now;
                    slot.clone()
                }
                None => {
                    // The least lately asked for goes: the stamps are each its own.
                    while tiles.slots.len() >= self.room {
                        let oldest = tiles.slots.iter().min_by_key(|(_, (used, _))| *used);
                        let Some((&oldest, _)) = oldest else { break };
                        tiles.slots.remove(&oldest);
                    }
                    let slot = Slot::default();
                    tiles.slots.insert(key, (now, slot.clone()));
                    slot
                }
            }
        };
        let tile = slot
            .get_or_init(|| {
                self.built.fetch_add(1, Ordering::Relaxed);
                Arc::new(self.build(key))
            })
            .clone();
        RECENT.with(|r| {
            let mut r = r.borrow_mut();
            r.insert(0, (self.id, key, tile.clone()));
            r.truncate(RECENT_TILES);
        });
        tile
    }

    /// The gullies' height, in Voxels, over the ground on the way up through `point`, for Voxels
    /// `size` wide, where the ground without them is `height` Voxels above the sea.
    #[cfg(test)]
    fn offset(&self, point: [f64; 3], size: f64, height: f64) -> f64 {
        share(size, height) * self.blend(point)
    }

    /// The blend of the tiles on the way up through `point` (any length), in Voxels: the
    /// gullies' height where their [`share`] is whole.
    pub fn blend(&self, point: [f64; 3]) -> f64 {
        let (mut total, mut weights) = (0.0, 0.0);
        for face in 0..6 {
            let Some((x, y)) = self.place(face, point) else {
                continue;
            };
            let (i0, i1) = self.span(x, x);
            let (j0, j1) = self.span(y, y);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let low = [i, j].map(|t| f64::from(t * CORE - MARGIN));
                    let (u, v) = (x - low[0], y - low[1]);
                    let w = tile_weight(u, v);
                    if w <= 0.0 {
                        continue;
                    }
                    let key = (face as u8, i as u16, j as u16);
                    total += w * self.with_tile(key, |tile| spline(tile, u, v));
                    weights += w;
                }
            }
        }
        if weights <= 0.0 {
            return 0.0;
        }
        total / weights / UNIT
    }

    /// The least and greatest of [`Gullies::offset`] over the hull of `corners`, for Voxels `size`
    /// wide, where the ground without the gullies is from `height.0` to `height.1` above the sea.
    pub fn range(&self, corners: &[[f64; 3]], size: f64, height: (f64, f64)) -> (f64, f64) {
        let weight = size_weight(size);
        let sea = (sea_weight(height.0), sea_weight(height.1));
        if weight == 0.0 || sea.1 == 0.0 {
            return (0.0, 0.0);
        }
        let (least, most) = self.tiles_range(corners, size).unwrap_or((-CUT, RIB));
        // The share rises with the height: a cut is deepest and a rib highest at the greatest.
        let low = least.min(0.0) * sea.1 + least.max(0.0) * sea.0;
        let high = most.max(0.0) * sea.1 + most.min(0.0) * sea.0;
        (low * weight, high * weight)
    }

    /// The least and greatest of the tiles' blend over the box, whole; `None` for a box too wide to
    /// ask.
    fn tiles_range(&self, corners: &[[f64; 3]], size: f64) -> Option<(f64, f64)> {
        let mut wide = 0.0f64;
        for axis in 0..3 {
            let (low, high) = corners.iter().fold((f64::MAX, f64::MIN), |(l, h), c| {
                (l.min(c[axis]), h.max(c[axis]))
            });
            wide = wide.max(high - low);
        }
        // Also near the centre, where a box is on no side of the Planet.
        if wide > WIDE * size.max(1.0)
            || corners
                .iter()
                .any(|&c| crate::distance(c) < f64::from(self.map.radius()) / 2.0)
        {
            return None;
        }
        // Every tile that may weigh in the box: the least and greatest of each, its weight at the
        // middle and how far that weight may move across the box.
        let mut seen = Vec::new();
        let (mut least, mut most) = (f64::MAX, f64::MIN);
        let (mut low_sum, mut high_sum, mut weights, mut moves) = (0.0, 0.0, 0.0, 0.0);
        let edge = f64::from(MARGIN);
        let far = (SIDE - 1) as f64;
        for face in 0..6 {
            let places: Vec<_> = corners.iter().map(|&c| self.place(face, c)).collect();
            if places.iter().any(Option::is_none) {
                continue;
            }
            let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
            for (x, y) in places.into_iter().flatten() {
                for (a, p) in [x, y].into_iter().enumerate() {
                    low[a] = low[a].min(p - LATTICE_SLACK);
                    high[a] = high[a].max(p + LATTICE_SLACK);
                }
            }
            if (0..2).any(|a| high[a] <= -edge || low[a] >= self.cells() + edge) {
                continue;
            }
            let (i0, i1) = self.span(low[0], high[0]);
            let (j0, j1) = self.span(low[1], high[1]);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let from = [i, j].map(|t| f64::from(t * CORE - MARGIN));
                    if (0..2).any(|a| high[a] <= from[a] || low[a] >= from[a] + far) {
                        continue;
                    }
                    let along = |a: usize| {
                        let within = |p: f64| (p - from[a]).clamp(0.0, far);
                        (within(low[a]), within(high[a]))
                    };
                    let (u, v) = (along(0), along(1));
                    let middle = |a: usize| (low[a] + high[a]) / 2.0 - from[a];
                    let half = (high[0] - low[0] + high[1] - low[1]) / 2.0;
                    let tile = self.tile((face as u8, i as u16, j as u16));
                    let (l, h) = tile_range(&tile, u, v);
                    let w = tile_weight(middle(0), middle(1));
                    least = least.min(l);
                    most = most.max(h);
                    low_sum += w * l;
                    high_sum += w * h;
                    weights += w;
                    // A weight's slope is at most this steep.
                    let moved = (1.5 / BAND * half).min(1.0);
                    moves += moved;
                    seen.push((l, h, moved));
                }
            }
        }
        if least > most {
            return None;
        }
        // The blend with the weights moved by e from the middle's is the middle's H and
        // sum(e (h - H)) over the weights' sum: a tile far from H moves it, two alike hardly.
        if weights > moves {
            let (low, high) = (low_sum / weights, high_sum / weights);
            let (down, up) = seen.iter().fold((0.0, 0.0), |(down, up), &(l, h, moved)| {
                let (down_by, up_by) = (f64::abs(l - low), f64::abs(h - high));
                (down + moved * down_by, up + moved * up_by)
            });
            least = least.max(low - down / (weights - moves));
            most = most.min(high + up / (weights - moves));
        }
        Some((least / UNIT, most / UNIT))
    }

    /// The tile at `key`: its input surface, the erosion, the high-pass and the fades.
    fn build(&self, key: Key) -> Tile {
        let (face, i, j) = (usize::from(key.0), i32::from(key.1), i32::from(key.2));
        let low = [i * CORE - MARGIN, j * CORE - MARGIN];
        let ground = self.input(face, low);
        let mut z = ground.height;
        for ((cell, amplitude), salt) in NOISE.into_iter().zip(0u64..) {
            let salt =
                (self.map.seed() ^ NOISE_SALT).wrapping_add(salt * 2 + u64::from(key.0) * 16);
            for y in 0..SIDE {
                for x in 0..SIDE {
                    let at = [low[0] + x as i32, low[1] + y as i32];
                    z[y * SIDE + x] += amplitude * value_noise(salt, at, cell);
                }
            }
        }
        // The lattice's spacing at the tile's middle, in metres, along each axis.
        let metres = f64::from(self.map.radius()) / VOXELS_PER_METRE;
        let middle = [low[0], low[1]].map(|l| f64::from(l) + (SIDE / 2) as f64);
        let at = |dx: f64, dy: f64| self.direction(face, middle[0] + dx, middle[1] + dy);
        let step = |a: [f64; 3], b: [f64; 3]| {
            crate::distance(std::array::from_fn(|k| a[k] - b[k])) * metres
        };
        let spacing = [
            step(at(-0.5, 0.0), at(0.5, 0.0)),
            step(at(0.0, -0.5), at(0.0, 0.5)),
        ];
        let before = z.clone();
        erode(&mut z, &ground.erodibility, spacing);
        let change: Vec<f64> = z.iter().zip(&before).map(|(a, b)| a - b).collect();
        let low_pass = blur(&blur(&change));
        let dry = distance_from(&ground.wet);
        (0..SIDE * SIDE)
            .map(|k| {
                let high = (change[k] - low_pass[k]) * DEPTH * VOXELS_PER_METRE;
                let clamp = if high < 0.0 { CUT } else { RIB };
                let kept = high / (1.0 + high.abs() / clamp) * smooth(dry[k] / WET_FADE);
                (kept * UNIT) as i16
            })
            .collect()
    }

    /// The surface that a tile erodes, in metres, how easily each point of it erodes (0 to 1) and
    /// which of its points hold water or ice.
    fn input(&self, face: usize, low: [i32; 2]) -> Input {
        let sea = f64::from(self.map.radius());
        let point = |x: f64, y: f64| {
            self.direction(face, f64::from(low[0]) + x, f64::from(low[1]) + y)
                .map(|c| c * sea)
        };
        let far = (SIDE - 1) as f64;
        let corners = [
            (0.0, 0.0),
            (far, 0.0),
            (0.0, far),
            (far, far),
            (far / 2.0, far / 2.0),
        ]
        .map(|(x, y)| point(x, y));
        let near = Near::build(&self.map, &corners, 1.0);
        // The samples: one each two cells, from one before the tile to one after it.
        const COARSE: usize = (SIDE - 1) / INPUT_STEP + 3;
        let mut cache = detail::Cache::default();
        let mut height = vec![0.0; COARSE * COARSE];
        let mut wet = vec![false; COARSE * COARSE];
        for y in 0..COARSE {
            for x in 0..COARSE {
                let cell = |a: usize| (a * INPUT_STEP) as f64 - INPUT_STEP as f64;
                let at = point(cell(x), cell(y));
                let fields = self.map.fields_at_sized(at, INPUT_SIZE, &mut cache.warp);
                let rise = self.detail.height(
                    &self.map,
                    at,
                    crate::distance(at),
                    fields,
                    INPUT_SIZE,
                    &mut cache,
                );
                let ground = fields.elevation + rise;
                let k = y * COARSE + x;
                height[k] = ground / VOXELS_PER_METRE;
                wet[k] = ground < VOXELS_PER_METRE || fields.ice > ground;
                if let Some(near) = &near {
                    let shaped =
                        near.shape_cached(at, fields.elevation, rise, 1.0, &mut cache.warp);
                    wet[k] |= shaped.water > fields.elevation + shaped.offset;
                }
            }
        }
        const HARD: usize = (SIDE - 1) / HARD_STEP + 1;
        let soft: Vec<f64> = (0..HARD * HARD)
            .map(|k| {
                let (x, y) = ((k % HARD) * HARD_STEP, (k / HARD) * HARD_STEP);
                let up = point(x as f64, y as f64).map(|c| c / sea);
                1.0 - smooth((self.map.hardness_at(up) - 0.25) / 0.65)
            })
            .collect();
        let mut out = Input {
            height: vec![0.0; SIDE * SIDE],
            erodibility: vec![0.0; SIDE * SIDE],
            wet: vec![false; SIDE * SIDE],
        };
        for y in 0..SIDE {
            for x in 0..SIDE {
                let k = y * SIDE + x;
                // In the coarse samples: the first is one step before the tile.
                let at = |a: usize| {
                    (
                        a / INPUT_STEP + 1,
                        (a % INPUT_STEP) as f64 / INPUT_STEP as f64,
                    )
                };
                let ((cx, fx), (cy, fy)) = (at(x), at(y));
                let row = |r: usize| {
                    let s = |c: usize| height[r * COARSE + c.min(COARSE - 1)];
                    catmull([s(cx - 1), s(cx), s(cx + 1), s(cx + 2)], fx)
                };
                let last = COARSE - 1;
                out.height[k] = catmull(
                    [
                        row(cy - 1),
                        row(cy),
                        row((cy + 1).min(last)),
                        row((cy + 2).min(last)),
                    ],
                    fy,
                );
                out.wet[k] = wet[(cy + usize::from(fy >= 0.5)).min(last) * COARSE
                    + (cx + usize::from(fx >= 0.5)).min(last)];
                let h = |a: usize| {
                    let cell = (a / HARD_STEP).min(HARD - 2);
                    (cell, (a - cell * HARD_STEP) as f64 / HARD_STEP as f64)
                };
                let ((hx, tx), (hy, ty)) = (h(x), h(y));
                let s = |dx: usize, dy: usize| soft[(hy + dy) * HARD + hx + dx];
                let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
                let soft = lerp(lerp(s(0, 0), s(1, 0), tx), lerp(s(0, 1), s(1, 1), tx), ty);
                out.erodibility[k] = 0.2 + 0.8 * soft;
            }
        }
        out
    }
}

struct Input {
    height: Vec<f64>,
    erodibility: Vec<f64>,
    wet: Vec<bool>,
}

/// The weight of a tile at `(u, v)` cells from its corner: 1 in the middle of its core, falling
/// smoothly to 0 at the outer edge of its margin.
fn tile_weight(u: f64, v: f64) -> f64 {
    let far = (SIDE - 1) as f64;
    let along = |a: f64| smooth(a / BAND) * smooth((far - a) / BAND);
    along(u) * along(v)
}

/// The point of the Catmull-Rom curve through `p[1]` and `p[2]` at `t` of the way.
fn catmull(p: [f64; 4], t: f64) -> f64 {
    let [a, b, c, d] = p;
    b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
}

/// The cubic B-spline of a tile's values at `(u, v)` cells from its corner: smooth, and within the
/// least and greatest of the points round the place.
fn spline(at: &[i16], u: f64, v: f64) -> f64 {
    let weights = |t: f64| {
        let s = 1.0 - t;
        [
            s * s * s / 6.0,
            (3.0 * t * t * t - 6.0 * t * t + 4.0) / 6.0,
            (3.0 * s * s * s - 6.0 * s * s + 4.0) / 6.0,
            t * t * t / 6.0,
        ]
    };
    let split = |p: f64| {
        let k = (p as usize).min(SIDE - 2);
        (k, weights(p - k as f64))
    };
    let ((x, wx), (y, wy)) = (split(u), split(v));
    let mut total = 0.0;
    for (dy, wy) in wy.into_iter().enumerate() {
        let row = (y + dy).saturating_sub(1).min(SIDE - 1) * SIDE;
        let mut across = 0.0;
        for (dx, wx) in wx.into_iter().enumerate() {
            across += wx * f64::from(at[row + (x + dx).saturating_sub(1).min(SIDE - 1)]);
        }
        total += wy * across;
    }
    total
}

/// The Bezier points of the part from `a` to `b` of the cubic B-spline segment whose control
/// points are `p`: over that part the segment lies between the least and greatest of them.
fn bezier(p: [f64; 4], a: f64, b: f64) -> [f64; 4] {
    let lerp = |from: f64, to: f64, t: f64| from + (to - from) * t;
    // The segment's blossom, by de Boor's steps.
    let blossom = |r: f64, s: f64, t: f64| {
        let [p0, p1, p2, p3] = p;
        let first = lerp(p0, p1, (r + 2.0) / 3.0);
        let second = lerp(p1, p2, (r + 1.0) / 3.0);
        let third = lerp(p2, p3, r / 3.0);
        lerp(
            lerp(first, second, (s + 1.0) / 2.0),
            lerp(second, third, s / 2.0),
            t,
        )
    };
    [
        blossom(a, a, a),
        blossom(a, a, b),
        blossom(a, b, b),
        blossom(b, b, b),
    ]
}

/// The least and greatest of a tile's spline over `u` and `v`, each a range of cells from its
/// corner: those of the Bezier points of the spline's part over the box, which close on the
/// spline's own as the box shrinks. Over more than two cells along an axis, those of the control
/// points.
fn tile_range(at: &[i16], u: (f64, f64), v: (f64, f64)) -> (f64, f64) {
    // The cells that the box is in, and the control points of one, as [`spline`] takes them.
    let cells = |(a, b): (f64, f64)| ((a as usize).min(SIDE - 2), (b as usize).min(SIDE - 2));
    let control = |cell: usize, k: usize| (cell + k).saturating_sub(1).min(SIDE - 1);
    let (across, down) = (cells(u), cells(v));
    let (mut least, mut most) = (f64::MAX, f64::MIN);
    let mut take = |value: f64| {
        least = least.min(value);
        most = most.max(value);
    };
    if across.1 - across.0 > 1 || down.1 - down.0 > 1 {
        for y in control(down.0, 0)..=control(down.1, 3) {
            for x in control(across.0, 0)..=control(across.1, 3) {
                take(f64::from(at[y * SIDE + x]));
            }
        }
    } else {
        let within = |p: f64, cell: usize| (p - cell as f64).clamp(0.0, 1.0);
        for y in down.0..=down.1 {
            for x in across.0..=across.1 {
                let rows: [[f64; 4]; 4] = std::array::from_fn(|dy| {
                    let row = control(y, dy) * SIDE;
                    let points = std::array::from_fn(|dx| f64::from(at[row + control(x, dx)]));
                    bezier(points, within(u.0, x), within(u.1, x))
                });
                for i in 0..4 {
                    let column = std::array::from_fn(|dy| rows[dy][i]);
                    bezier(column, within(v.0, y), within(v.1, y))
                        .into_iter()
                        .for_each(&mut take);
                }
            }
        }
    }
    (least - 1.0e-6, most + 1.0e-6)
}

/// Smooth noise in `[-1, 1)` from a hash of the lattice points `cell` cells apart.
fn value_noise(salt: u64, at: [i32; 2], cell: i32) -> f64 {
    let first = at.map(|c| c.div_euclid(cell));
    let t = at.map(|c| smooth(f64::from(c.rem_euclid(cell)) / f64::from(cell)));
    let corner = |dx: i32, dy: i32| {
        let h = crate::hash(salt, [first[0] + dx, first[1] + dy, 0]);
        (h >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    };
    let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
    lerp(
        lerp(corner(0, 0), corner(1, 0), t[0]),
        lerp(corner(0, 1), corner(1, 1), t[0]),
        t[1],
    )
}

/// The least height a point of a raised hollow stands over its way out, in metres.
const FILL_STEP: f64 = 0.001;

/// The eight neighbours of point `k`, with the slot's distance index: 0 along x, 1 along y, 2 the
/// diagonal.
fn neighbours(k: usize) -> impl Iterator<Item = (usize, usize)> {
    let (x, y) = ((k % SIDE) as isize, (k / SIDE) as isize);
    [
        (-1, 0, 0),
        (1, 0, 0),
        (0, -1, 1),
        (0, 1, 1),
        (-1, -1, 2),
        (1, -1, 2),
        (-1, 1, 2),
        (1, 1, 2),
    ]
    .into_iter()
    .filter_map(move |(dx, dy, way)| {
        let (a, b) = (x + dx, y + dy);
        let inside = |c: isize| c >= 0 && c < SIDE as isize;
        (inside(a) && inside(b)).then(|| (b as usize * SIDE + a as usize, way))
    })
}

/// Raises the small hollows of `z` to their lowest neighbour, for the water to have a way on.
fn routing(z: &[f64]) -> Vec<f64> {
    let mut at = z.to_vec();
    for _ in 0..FILLS {
        let was = at.clone();
        for y in 1..SIDE - 1 {
            for x in 1..SIDE - 1 {
                let k = y * SIDE + x;
                let lowest = neighbours(k).map(|(n, _)| was[n]).fold(f64::MAX, f64::min);
                at[k] = was[k].max(lowest + FILL_STEP);
            }
        }
    }
    at
}

/// The stream-power pass without uplift, with a little hillslope diffusion, on `z` in metres.
fn erode(z: &mut [f64], erodibility: &[f64], spacing: [f64; 2]) {
    let [dx, dy] = spacing;
    let diagonal = (dx * dx + dy * dy).sqrt();
    let away = [dx, dy, diagonal];
    let cell = dx * dy;
    let count = z.len();
    let surface = routing(z);
    // Where each point's water goes: shared among the lower neighbours by the slope squared, for
    // the area, and all of it to the steepest, for the cut.
    let mut shares = vec![[(0u32, 0.0f64); 8]; count];
    let mut receiver = vec![(u32::MAX, 0.0f64); count];
    for k in 0..count {
        let (mut n, mut total, mut steepest) = (0, 0.0, 0.0);
        for (to, way) in neighbours(k) {
            let slope = (surface[k] - surface[to]) / away[way];
            if slope > 0.0 {
                shares[k][n] = (to as u32, slope * slope);
                total += slope * slope;
                n += 1;
                if slope > steepest {
                    steepest = slope;
                    receiver[k] = (to as u32, away[way]);
                }
            }
        }
        for share in &mut shares[k][..n] {
            share.1 /= total;
        }
    }
    // The area that drains through each point from no more than [`AREA_REACH`] steps above it.
    let mut area = vec![cell; count];
    for _ in 0..AREA_REACH {
        let mut next = vec![cell; count];
        for (k, out) in shares.iter().enumerate() {
            for &(to, share) in out.iter().take_while(|s| s.1 > 0.0) {
                next[to as usize] += area[k] * share;
            }
        }
        area = next;
    }
    let f: Vec<f64> = (0..count)
        .map(|k| {
            let flow = (area[k].min(MOST_AREA) - CHANNEL_AREA).max(0.0).sqrt();
            ERODIBILITY * erodibility[k] * flow / receiver[k].1.max(1.0e-9)
        })
        .collect();
    for _ in 0..STEPS {
        // The implicit step towards where the receiver stood.
        let was = z.to_vec();
        for k in 0..count {
            let to = receiver[k].0 as usize;
            if to < count && was[to] < was[k] {
                z[k] = (was[k] + f[k] * was[to]) / (1.0 + f[k]);
            }
        }
        let was = z.to_vec();
        for y in 1..SIDE - 1 {
            for x in 1..SIDE - 1 {
                let k = y * SIDE + x;
                let mean = (was[k - 1] + was[k + 1] + was[k - SIDE] + was[k + SIDE]) / 4.0;
                z[k] += DIFFUSION * (mean - was[k]);
            }
        }
    }
}

/// A box blur of a tile's values, [`BLUR`] points either way along each axis, the edge's values
/// carried on past it.
fn blur(values: &[f64]) -> Vec<f64> {
    let pass = |from: &[f64], stride: usize, line: usize| {
        let mut to = vec![0.0; from.len()];
        for l in 0..SIDE {
            let at = |k: isize| from[l * line + k.clamp(0, SIDE as isize - 1) as usize * stride];
            let reach = BLUR as isize;
            let mut sum: f64 = (-reach..=reach).map(at).sum();
            for k in 0..SIDE as isize {
                to[l * line + k as usize * stride] = sum / (2 * reach + 1) as f64;
                sum += at(k + reach + 1) - at(k - reach);
            }
        }
        to
    };
    pass(&pass(values, 1, SIDE), SIDE, 1)
}

/// The distance, in cells, of each point of a tile from the nearest marked one (by steps of one
/// and of a diagonal's 1.4).
fn distance_from(marked: &[bool]) -> Vec<f64> {
    let mut at: Vec<u32> = marked
        .iter()
        .map(|&m| if m { 0 } else { 1 << 20 })
        .collect();
    let mut sweep = |order: &mut dyn Iterator<Item = usize>, before: bool| {
        for k in order {
            for (n, way) in neighbours(k) {
                if (n < k) == before {
                    at[k] = at[k].min(at[n] + if way == 2 { 7 } else { 5 });
                }
            }
        }
    };
    sweep(&mut (0..SIDE * SIDE), true);
    sweep(&mut (0..SIDE * SIDE).rev(), false);
    at.into_iter().map(|d| f64::from(d) / 5.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detail;
    use crate::planet::{Planet, PlanetSource};
    use crate::world_map::{TEST_MAP_SIZE, TEST_RADIUS};
    use brick_store::{BRICK_SIZE, BrickCoord, BrickSource};

    const M: f64 = VOXELS_PER_METRE;
    /// A height at which the sea takes nothing from the gullies.
    const HIGH: f64 = 100.0 * M;

    fn map() -> Arc<WorldMap> {
        static MAP: OnceLock<Arc<WorldMap>> = OnceLock::new();
        MAP.get_or_init(|| {
            Arc::new(WorldMap::with_radius(
                0xB4A7_A9AC,
                TEST_MAP_SIZE,
                TEST_RADIUS,
            ))
        })
        .clone()
    }

    fn gullies(budget: u64) -> Gullies {
        let map = map();
        let detail = Detail::new(map.seed(), map.radius());
        Gullies::new(map, detail, budget)
    }

    impl Gullies {
        /// The point at the sea's radius at the lattice place `(x, y)` of `face`.
        fn point(&self, face: usize, x: f64, y: f64) -> [f64; 3] {
            self.direction(face, x, y)
                .map(|c| c * f64::from(self.map.radius()))
        }

        fn at(&self, face: usize, x: f64, y: f64) -> f64 {
            self.offset(self.point(face, x, y), 1.0, HIGH)
        }

        /// A face and a corner of four tiles' cores, on high ground that has gullies.
        fn land(&self) -> (usize, f64, f64) {
            let core = f64::from(CORE);
            for face in 0..6 {
                for j in 1..self.per_face {
                    for i in 1..self.per_face {
                        let (x, y) = (f64::from(i) * core, f64::from(j) * core);
                        let dry = [-60.0, 0.0, 60.0].iter().all(|d| {
                            let at = self.point(face, x + d, y + d);
                            let fields =
                                self.map.fields_at_sized(at, 128.0, &mut Default::default());
                            fields.elevation > 150.0 * M && fields.ice < fields.elevation
                        });
                        if dry && self.at(face, x, y).abs() > 2.0 {
                            return (face, x, y);
                        }
                    }
                }
            }
            panic!("no high ground with gullies on the test map");
        }
    }

    #[test]
    fn the_tiles_blend_without_a_step_at_their_borders() {
        let gullies = gullies(machine::GULLY_CEILING);
        let (face, x, y) = gullies.land();
        let mut deepest = 0.0f64;
        // Over a border of the cores, where the next tile's weight begins and ends, and over the
        // face's own edge.
        let edge = gullies.cells();
        for centre in [x - 32.0, x, x + 32.0, edge - 32.0, edge, edge + 32.0] {
            let mut last = gullies.at(face, centre - 0.05, y + 7.3);
            for k in -49..=50 {
                let here = gullies.at(face, centre + f64::from(k) * 0.001, y + 7.3);
                // 8 mm along the ground moves it by less than 3 cm.
                assert!(
                    (here - last).abs() < 0.5 || k == -49,
                    "{centre} {k}: {here} {last}"
                );
                last = here;
                deepest = deepest.max(here.abs());
            }
        }
        for k in 0..2000 {
            deepest = deepest.max(
                gullies
                    .at(face, x - 100.0 + f64::from(k) * 0.1, y + 7.3)
                    .abs(),
            );
        }
        assert!(deepest > 1.0 * M, "gullies of {deepest} voxels at most");
    }

    #[test]
    fn a_tile_is_the_same_at_any_thread_count_and_in_any_order() {
        let (face, x, y) = gullies(machine::GULLY_CEILING).land();
        let (i, j) = ((x / f64::from(CORE)) as u16, (y / f64::from(CORE)) as u16);
        let keys: Vec<Key> = (0..6)
            .map(|k| (face as u8, i - 1 + k % 3, j - 1 + k / 3))
            .collect();
        let mut reversed = keys.clone();
        reversed.reverse();
        let built = |keys: &[Key], threads: usize| {
            let gullies = gullies(machine::GULLY_CEILING);
            let mut tiles = machine::par_map(keys, 1, threads, |&k| (k, gullies.tile(k)));
            tiles.sort_by_key(|(k, _)| *k);
            assert_eq!(gullies.counts().0, keys.len());
            tiles
        };
        let one = built(&keys, 1);
        for threads in [4, machine::threads()] {
            assert!(built(&keys, threads) == one, "{threads} threads");
            assert!(
                built(&reversed, threads) == one,
                "{threads} threads, reversed"
            );
        }
    }

    #[test]
    fn the_bounds_hold_the_ground_of_bricks_near_the_borders() {
        let gullies = gullies(machine::GULLY_CEILING);
        let (face, x, y) = gullies.land();
        let mut deepest = 0.0f64;
        let mut widest_brick = 0.0f64;
        for n in 0..600 {
            let random = |k: i32| {
                (crate::hash(0xB0, [n, k, 0]) >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
            };
            let size = [1.0, 2.0, 4.0, 8.0, 16.0, 32.0][n as usize % 6];
            let edge = if n % 2 == 0 { x } else { x + f64::from(MARGIN) };
            let centre = gullies.point(face, edge + random(0) * 4.0, y + random(1) * 40.0);
            let half = f64::from(BRICK_SIZE) * size / 2.0;
            let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
                std::array::from_fn(|a| centre[a] + if i >> a & 1 == 0 { -half } else { half })
            });
            let (low, high) = gullies.range(&corners, size, (HIGH, HIGH));
            if size == 1.0 {
                widest_brick = widest_brick.max(high - low);
            }
            // As the ground reads them: at the lattice point under each point, through a brick's
            // cache, which keeps what it has read.
            let mut brick = detail::Cache::for_brick(size);
            for k in 0..64 {
                let at: [f64; 3] =
                    std::array::from_fn(|a| centre[a] + random(2 + 3 * k + a as i32) * half);
                let read = |cache: &mut detail::Cache| {
                    let radius = crate::distance(at);
                    gullies
                        .detail
                        .kept_at_lattice(at, radius, cache, |p| gullies.blend(p))
                };
                let here = read(&mut brick);
                assert_eq!(here, read(&mut detail::Cache::default()), "{n}");
                let here = here * share(size, HIGH);
                assert!(
                    here >= low - 1.0e-6 && here <= high + 1.0e-6,
                    "{n}: {here} out of {low} to {high}"
                );
                deepest = deepest.max(here.abs());
            }
        }
        assert!(deepest > 1.0 * M, "gullies of {deepest} voxels at most");
        // A brick of level 0 is bounded to within a few Voxels of its ground.
        assert!(widest_brick < 40.0, "{widest_brick}");
    }

    #[test]
    fn a_tiles_range_holds_its_spline_and_closes_on_it_over_a_small_box() {
        // Rough values, so that the spline moves fast.
        let tile: Vec<i16> = (0..SIDE * SIDE)
            .map(|k| (crate::hash(0xB1, [k as i32, 0, 0]) % 2001) as i16 - 1000)
            .collect();
        for n in 0..2000 {
            let random = |k: i32| (crate::hash(0xB2, [n, k, 0]) >> 11) as f64 / (1u64 << 53) as f64;
            // Boxes from a brick's to some cells wide, up to the tile's far edge.
            let width = [0.05, 0.4, 1.0, 3.5][n as usize % 4];
            let along = |k: i32| {
                let low = random(k) * ((SIDE - 1) as f64 - width);
                let low = if n % 16 < 4 {
                    (SIDE - 1) as f64 - width
                } else {
                    low
                };
                (low, low + width)
            };
            let (u, v) = (along(0), along(1));
            let (low, high) = tile_range(&tile, u, v);
            let (mut least, mut most) = (f64::MAX, f64::MIN);
            for y in 0..=20 {
                for x in 0..=20 {
                    let at = |(a, b): (f64, f64), k: i32| a + (b - a) * f64::from(k) / 20.0;
                    let here = spline(&tile, at(u, x), at(v, y));
                    assert!(
                        low <= here && here <= high,
                        "{n}: {here} not in {low}..{high}"
                    );
                    (least, most) = (least.min(here), most.max(here));
                }
            }
            if width == 0.05 {
                // The points differ by up to 2000 a cell: the range is within a few of those
                // steps' second order of the spline's own.
                let loose = (least - low) + (high - most);
                assert!(loose < 12.0, "{n}: {loose}");
            }
        }
    }

    #[test]
    fn the_tiles_held_have_a_floor_and_a_ceiling() {
        assert!(gullies(machine::GULLY_FLOOR).counts().2 >= 100);
        let most = gullies(machine::GULLY_CEILING).counts().2;
        assert!((800..1000).contains(&most), "{most}");
        // With room for one, tiles go and are made again the same.
        let small = gullies(0);
        let (face, x, y) = small.land();
        let first = small.at(face, x + 3.0, y + 5.0);
        let built = small.counts().0;
        small.at(face, x + 300.0, y + 300.0);
        assert_eq!(small.counts().1, 1);
        assert_eq!(small.at(face, x + 3.0, y + 5.0), first);
        assert!(small.counts().0 > built);
    }

    #[test]
    fn far_bricks_build_no_tile() {
        let planet = Planet::new(WorldMap::with_radius(
            0xB4A7_A9AC,
            TEST_MAP_SIZE,
            TEST_RADIUS,
        ));
        let gullies = gullies(machine::GULLY_CEILING);
        let (face, x, y) = gullies.land();
        let source = PlanetSource::new(planet.clone());
        let spot = gullies.point(face, x, y);
        let ground = planet.clone().without_gullies().ground_height(spot);
        let up = spot.map(|c| c / crate::distance(spot));
        let at = up.map(|u| u * (planet.sea_radius() + ground));
        for level in 6..=10usize {
            let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
            let coord = BrickCoord(at.map(|c| crate::floor_i32(c / width)));
            source.brick(level, coord);
            planet.solid_below(level, coord);
            planet.air_below(level, coord);
            assert_eq!(planet.gully_tiles().0, 0, "level {level}");
        }
        let width = f64::from(BRICK_SIZE);
        let coord = BrickCoord(at.map(|c| crate::floor_i32(c / width)));
        source.brick(0, coord);
        assert!(planet.gully_tiles().0 > 0);
    }
}
