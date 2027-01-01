//! What a GPU pass needs to make the tile heights of [`HeightMaker`] (#562): the Planet's numbers,
//! the map's texels in pages, the Glaciers, the strata tables and, for each batch of tiles, their
//! ridged corner boxes and the pages they read. Only data: the GPU code is in the `render` crate.
//!
//! Nothing here changes a byte of a height. The `f64` in [`HeightMaker::pages_of`] only chooses
//! which pages to send, with room to spare; a pass that reads a page it was not given says so.

use super::{HeightMaker, RIDGE_CELLS, TILE, TileKey, map, point, ridge};
use crate::world_map::{FACES, WorldMap};

/// Texels along a page's side.
pub const PAGE: usize = 64;
/// Texels in a page.
pub const PAGE_TEXELS: usize = PAGE * PAGE;
/// Octaves of the ridged layer.
pub const RIDGE_OCTAVES: usize = 5;

/// The numbers of one Planet that the pass reads besides its tables.
#[derive(Clone, Copy, Debug)]
pub struct Numbers {
    /// The World map's texels along a face's side, as a power of two.
    pub log2_size: u32,
    pub arc: u32,
    pub sea_128: u32,
    pub cell_shift: u32,
    pub detail_salts: [u64; 7],
    pub warp_salts: [[u64; 5]; 3],
    pub warp_amplitudes: [i32; 5],
    pub ridge_amplitudes: [i32; 5],
    pub ridge_salts: [[u64; 3]; 5],
    pub slope_factor: u32,
    pub radius_256: i32,
    pub radius_half: i32,
    pub limits: [i32; 4],
    pub stretch: [i32; 2],
}

/// The Glaciers as the pass reads them.
pub struct Glaciers {
    /// Tiles of 32 by 32 texels along a face's side; 0 if there is no ice.
    pub tiles_along: u32,
    /// A place (or `u32::MAX`) for every tile, then the tiles with ice, two `i16` tops a word.
    pub words: Vec<u32>,
}

/// What one batch of tiles needs.
pub struct Batch {
    /// Each tile: the place of its first point along the two face axes (in points of its level),
    /// the face and the level.
    pub tiles: Vec<[i32; 4]>,
    /// [`RIDGE_OCTAVES`] for each tile: the first cell and where its corners start, then the
    /// corners along each axis (all 0 for an octave that is off) and the level.
    pub boxes: Vec<[[i32; 4]; 2]>,
    /// Corner vectors of the whole batch.
    pub corners: u32,
    /// The strata's Province cells near each tile.
    pub cells: Vec<i32>,
}

/// Whether a Planet of `radius` Voxels has the tile `key`, as [`HeightMaker::holds`] says it,
/// for a caller without a maker.
pub fn holds(radius: i32, key: TileKey) -> bool {
    key.face < 6
        && key.level < 20
        && key.at.iter().all(|&at| {
            let first = i64::from(at) * TILE as i64;
            let far = first.abs().max((first + TILE as i64 - 1).abs()) << key.level;
            far <= i64::from(radius)
        })
}

impl HeightMaker<'_> {
    /// The map this maker reads.
    pub fn map(&self) -> &WorldMap {
        self.map
    }

    /// Whether [`HeightMaker::tiles`] can make `key`.
    pub fn holds(&self, key: TileKey) -> bool {
        holds(self.map.radius(), key)
    }

    /// The ridged corner vectors the pass makes for the tile `key`, which this maker holds.
    pub fn corners_of(&self, key: TileKey) -> u32 {
        (ridge::boxes(&self.prepared.params, &self.checked(key))
            .into_iter()
            .flatten())
        .map(|(_, [x, y, z])| (x * y * z) as u32)
        .sum()
    }

    pub fn numbers(&self) -> Numbers {
        let params = &self.prepared.params;
        Numbers {
            log2_size: self.map.size().trailing_zeros(),
            arc: params.arc,
            sea_128: params.sea_128,
            cell_shift: self.strata().cell_shift(),
            detail_salts: self.prepared.salts,
            warp_salts: params.warp_salts,
            warp_amplitudes: params.warp_amplitudes,
            ridge_amplitudes: params.ridge_amplitudes,
            ridge_salts: params.ridge_salts,
            slope_factor: params.slope_factor,
            radius_256: params.radius_256,
            radius_half: params.radius_half,
            limits: params.limits,
            stretch: self.prepared.stretch,
        }
    }

    /// The strata's beds, the same for every batch.
    pub fn beds(&self) -> &[i32] {
        &self.prepared.beds
    }

    pub fn glaciers(&self) -> Glaciers {
        let (tiles_along, words) = self.map.glaciers().words();
        Glaciers { tiles_along, words }
    }

    /// Pages along a face's side: a face's texels and one more about them.
    pub fn pages_along(&self) -> u32 {
        (self.map.size() + 2).div_ceil(PAGE as u32)
    }

    /// The texels of page `page` (`face * n * n + j * n + i`, `n` of
    /// [`HeightMaker::pages_along`]): its texel `(x, y)` is the map's texel `(64 i + x - 1,
    /// 64 j + y - 1)`, elevation in 1/16 Voxel in the high 24 bits and roughness in the low 8.
    pub fn page(&self, page: u32, out: &mut [i32]) {
        let n = self.pages_along();
        let (face, rest) = ((page / (n * n)) as usize, page % (n * n));
        let first = [rest % n, rest / n].map(|p| (p * PAGE as u32) as i32 - 1);
        let last = self.map.size() as i32;
        for (at, word) in out.iter_mut().enumerate() {
            let i = first[0] + (at % PAGE) as i32;
            let j = first[1] + (at / PAGE) as i32;
            *word = if i > last || j > last {
                0
            } else {
                map::pack_texel(self.map.fields_beyond(face, i, j))
            };
        }
    }

    /// The pages that the points of the tile `key` may read, in order.
    pub fn pages_of(&self, key: TileKey) -> Vec<u32> {
        let (low, high) = self.reach(key);
        let size = f64::from(self.map.size());
        let pages = self.pages_along();
        let mut out = Vec::new();
        for (face, [normal, u, v]) in (0..).zip(FACES) {
            // The box along one of the face's axes, as (least, most).
            let along = |axis: [i8; 3]| {
                let a = (0..3).find(|&a| axis[a] != 0).expect("an axis");
                let (low, high) = (f64::from(low[a]), f64::from(high[a]));
                if axis[a] > 0 {
                    (low, high)
                } else {
                    (-high, -low)
                }
            };
            let depth = along(normal);
            let sides = [along(u), along(v)];
            // A point is on this face where its depth is at least its size along both sides.
            let floor = sides.iter().fold(depth.0.max(1.0), |floor, &(low, high)| {
                floor.max(low.max(-high))
            });
            if floor > depth.1 {
                continue;
            }
            let [across, down] = sides.map(|(low, high)| {
                let least = low / if low >= 0.0 { depth.1 } else { floor };
                let most = high / if high >= 0.0 { floor } else { depth.1 };
                [least, most].map(|a| {
                    let q = a.clamp(-1.0, 1.0);
                    let unwarped = ((1.0 + 3.0 * q.abs()).sqrt() - 1.0).copysign(q);
                    (unwarped + 1.0) * size / 2.0 - 0.5
                })
            });
            // A slope reads a texel to each side, a lookup one more.
            let page_of = |texel: f64| {
                let in_range = (texel as i64).clamp(-1, size as i64);
                ((in_range + 1) / PAGE as i64) as u32
            };
            for j in page_of(down[0] - 3.0)..=page_of(down[1] + 4.0) {
                for i in page_of(across[0] - 3.0)..=page_of(across[1] + 4.0) {
                    out.push(face * pages * pages + j * pages + i);
                }
            }
        }
        out
    }

    /// The least and the most, in 1/256 lattice point on each axis, of the places whose texels
    /// the tile `key` reads: its points, warped, and its ridged corners, warped.
    fn reach(&self, key: TileKey) -> ([i32; 3], [i32; 3]) {
        let tile = point::Tile::new(key);
        // Each component of a point's place is monotone between the tile's edges and the face's
        // middle lines, so those nine points bound it.
        let steps = |a: usize| {
            let middle = (-tile.origin[a]).clamp(0, TILE as i32 - 1);
            [0, TILE as i32 - 1, middle]
        };
        let (mut low, mut high) = ([i32::MAX; 3], [i32::MIN; 3]);
        for i in steps(0) {
            for j in steps(1) {
                let fine = point::point_of(&self.prepared.params, &tile, i, j).fine;
                for a in 0..3 {
                    low[a] = low[a].min(fine[a]);
                    high[a] = high[a].max(fine[a]);
                }
            }
        }
        let params = &self.prepared.params;
        // Octaves of cells finer than two points are off.
        let finest = 2_i64 << key.level;
        let warp: i64 = [65_536, 16_384, 8192, 4096, 1024]
            .iter()
            .zip(params.warp_amplitudes)
            .filter(|&(&cell, _)| cell >= finest)
            .map(|(_, amplitude)| i64::from(amplitude))
            .sum();
        // A corner is within a cell, on each axis, and the tile's bulge of its points; twice
        // that covers its way down to the sea sphere.
        let corner: i64 = (RIDGE_CELLS.iter().zip(params.ridge_amplitudes))
            .filter(|&(&cell, amplitude)| amplitude != 0 && i64::from(cell) >= finest)
            .map(|(&cell, _)| i64::from(cell))
            .max()
            .map_or(0, |cell| {
                let diagonal = 45_i64 << key.level;
                let bulge = 2 + diagonal * diagonal / i64::from(params.sea_128 >> 6);
                2 * (cell + bulge)
            });
        // Six texels more, so that a point near a face's edge brings the next face's pages.
        let edge = 12 * i64::from(params.radius_256) / i64::from(self.map.size());
        let margin = i32::try_from((warp + corner) * 256 + edge + 16).unwrap_or(i32::MAX);
        (
            low.map(|c| c.saturating_sub(margin)),
            high.map(|c| c.saturating_add(margin)),
        )
    }

    /// What the pass needs for `keys`, on `threads` threads (from the `machine` crate).
    ///
    /// # Panics
    ///
    /// If a tile is one [`HeightMaker::holds`] not.
    pub fn batch(&self, keys: &[TileKey], threads: usize) -> Batch {
        let tiles: Vec<point::Tile> = keys.iter().map(|&k| self.checked(k)).collect();
        let cells = self.cells(&tiles, threads).words;
        let found = machine::par_map(&tiles, 16, threads, |tile| {
            ridge::boxes(&self.prepared.params, tile)
        });
        let mut corners = 0_u32;
        let mut boxes = Vec::with_capacity(tiles.len() * RIDGE_OCTAVES);
        for (tile, octaves) in tiles.iter().zip(found) {
            for octave in octaves {
                let (first, dims) = octave.unwrap_or_default();
                boxes.push([
                    [first[0], first[1], first[2], corners as i32],
                    [dims[0], dims[1], dims[2], tile.level as i32],
                ]);
                corners += (dims[0] * dims[1] * dims[2]) as u32;
            }
        }
        Batch {
            tiles: tiles
                .iter()
                .map(|t| [t.origin[0], t.origin[1], t.face as i32, t.level as i32])
                .collect(),
            boxes,
            corners,
            cells,
        }
    }
}
