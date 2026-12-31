//! Tile heights (#562): the ground, the strata step and the Glaciers' surface at every point of a
//! tile, in whole numbers only.
//!
//! This is the definition of tile heights. A GPU pass that makes them must give the same bytes.
//! Trees, rivers, lakes, Formations and Caves are not in them.
//!
//! A tile is [`TILE`] by [`TILE`] points of one cube face, evenly spaced by angle: the points of a
//! level `L` tile are `2^L` Voxels apart at sea level. Heights are in 1/256 Voxel over the sea.
//!
//! The brick maker does not read these heights yet: it asks [`crate::planet::Planet`] for the
//! ground of one point at a time, in `f64`, and the two differ by up to some Voxels of rounding.
//!
//! The only `f64` here is in the tables made once per Planet, with IEEE basic operations only
//! (ADR 0003).

pub mod gpu;
mod ice;
mod map;
mod noise;
mod point;
mod ridge;
#[cfg(test)]
mod tests;
mod warp;

use crate::fixed::{mix, scale_q16, signed_mul, smooth_q16};
use crate::strata::whole;
use crate::world_map::scaling::radius_voxels;
use crate::world_map::{MAX_RADIUS_KM, WorldMap};

/// Points along a tile's side.
pub const TILE: usize = 64;
/// Points in a tile.
pub const POINTS: usize = TILE * TILE;
/// Steps of a height in one Voxel.
pub const STEPS_PER_VOXEL: i32 = 256;
/// In [`TileHeights::ice`]: no Glacier here.
pub const NO_ICE: i32 = i32::MIN;

/// Which tile: a cube face (0 to 5: +x, -x, +y, -y, +z, -z), a level, and the place of the tile
/// among its level's tiles along the face's two axes, counted from the face's middle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileKey {
    pub face: u8,
    pub level: u8,
    pub at: [i32; 2],
}

/// The heights of one tile, row by row, in 1/256 Voxel over the sea.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TileHeights {
    /// The ground, with the strata step.
    pub ground: Vec<i32>,
    /// The Glaciers' surface, or [`NO_ICE`].
    pub ice: Vec<i32>,
}

impl TileHeights {
    /// What is on top at point `n`: the ice where it covers the ground, else the ground.
    pub fn surface(&self, n: usize) -> i32 {
        let (ground, top) = (self.ground[n], self.ice[n]);
        if ice::covers(top, ground) {
            top
        } else {
            ground
        }
    }
}

/// The cells of the ridged octaves, in lattice points (10 cm).
const RIDGE_CELLS: [i32; 5] = [4096, 1024, 256, 64, 16];
/// The reach of the warp's octaves, in metres.
const WARP_METRES: [i32; 5] = [192, 92, 61, 46, 12];

/// The numbers of one Planet that the maths reads besides the map.
struct Params {
    /// 2^50 over the sea radius in Voxels.
    arc: u32,
    /// The sea radius in 1/128 Voxel: 1/256 lattice point.
    sea_128: u32,
    /// The sea radius in 1/256 lattice point, and in lattice points.
    radius_256: i32,
    radius_half: i32,
    /// The slope's factor 3 size 2^36 / (128 radius).
    slope_factor: u32,
    /// Salt of octave `k` of part `p` of the warp at `[p][k]`.
    warp_salts: [[u64; 5]; 3],
    /// The warp octaves' amplitudes in lattice points.
    warp_amplitudes: [i32; 5],
    /// The ridged octaves' amplitudes in 1/256 Voxel.
    ridge_amplitudes: [i32; 5],
    /// Salt of hash `h` of ridged octave `k` at `[k][h]`.
    ridge_salts: [[u64; 3]; 5],
    /// The ridged strength: (steepness from, over) in Q22, (height from, over) in 1/256 Voxel.
    limits: [i32; 4],
}

/// The greatest sea radius of tile heights, in Voxels: about 209 km. A lattice corner near the
/// ground, up to 8192 lattice points over it, is under 2^21 lattice points from the centre.
const MAX_SEA_RADIUS: i32 = (1 << 22) - (1 << 14);
const _: () = assert!(radius_voxels(MAX_RADIUS_KM) <= MAX_SEA_RADIUS);

const WARP_SEED: u64 = 0x0b0d_e362_5eed_0001;
const RIDGE_SEED: u64 = 0x51ed_270b_4e5c_9a3d;
const GOLDEN: u64 = 0x9e37_79b9_7f4a_7c15;

impl Params {
    fn new(map: &WorldMap) -> Params {
        let radius = map.radius();
        // `arc` must fit 32 bits.
        assert!(radius >= 1 << 18, "sea radius {radius} Voxels is too small");
        let radius = radius as u64;
        let look = map.drama().look();
        let q22 = |x: f64| (x * f64::from(1 << 22)).round() as i32;
        // 20 Voxels a metre, 256 steps a Voxel.
        let q8 = |m: f64| (m * 20.0 * 256.0).round() as i32;
        let (slope, height_m) = (look.ridged_slope, look.ridged_height_m);
        let warp_seed = map.seed() ^ WARP_SEED;
        Params {
            arc: (((1_u64 << 50) + radius / 2) / radius) as u32,
            sea_128: (radius * 128) as u32,
            radius_256: (radius * 128) as i32,
            radius_half: (radius / 2) as i32,
            slope_factor: ((3_u64 << (map.size().trailing_zeros() + 36)) / (128 * radius)) as u32,
            warp_salts: std::array::from_fn(|part| {
                std::array::from_fn(|k| {
                    mix(warp_seed
                        ^ (part as u64 + 1).wrapping_mul(0xd6e8_feb8_6659_fd93)
                        ^ (k as u64 + 1).wrapping_mul(GOLDEN))
                })
            }),
            // A lattice point is 10 cm.
            warp_amplitudes: WARP_METRES.map(|m| m * 10),
            ridge_amplitudes: std::array::from_fn(|k| {
                // A lattice point is 2 Voxels.
                let amplitude = look.ridged_share[k] * f64::from(RIDGE_CELLS[k]) * 2.0 * 256.0;
                amplitude.round() as i32
            }),
            ridge_salts: std::array::from_fn(|k| {
                let seed = (map.seed() ^ RIDGE_SEED) ^ (k as u64 + 1);
                std::array::from_fn(|h| mix(seed ^ (h as u64 + 1).wrapping_mul(GOLDEN)))
            }),
            limits: [
                q22(slope.0),
                q22(slope.1) - q22(slope.0),
                q8(height_m.0),
                q8(height_m.1) - q8(height_m.0),
            ],
        }
    }
}

/// The octaves' share and the ridged layer's two shares, all Q16.
fn shares(elevation: i32, rough: i32) -> [u32; 3] {
    let calm = elevation.clamp(0, 3_072_000) as u32 * 8 / 375;
    let factor = 22_938 + ((42_598 * calm) >> 16);
    let rs = 22_938 + ((rough as u32 * 42_765 + 0x8000) >> 16);
    let detail = (factor * ((rs + 1) >> 1) + 0x4000) >> 15;
    let high = (elevation - 768_000).clamp(0, 1_280_000) as u32 * 32 / 625;
    [detail, smooth_q16(high), rs]
}

/// Makes the tile heights of one Planet.
pub struct HeightMaker<'a> {
    map: &'a WorldMap,
    texels: map::Texels<'a>,
    params: Params,
    salts: [u64; 7],
    /// The Relief's stretch of heights over and under the sea, Q16.
    stretch: [i32; 2],
    strata: whole::Tables<'a>,
    beds: Vec<i32>,
}

impl<'a> HeightMaker<'a> {
    pub fn new(map: &'a WorldMap) -> HeightMaker<'a> {
        assert!(
            map.radius() <= MAX_SEA_RADIUS,
            "sea radius {} Voxels is too big for tile heights",
            map.radius()
        );
        let strata = whole::Tables::new(map);
        let beds = strata.beds();
        let (over, under) = map.stretch();
        HeightMaker {
            map,
            texels: map::Texels::new(map),
            params: Params::new(map),
            salts: noise::detail_salts(map.seed()),
            stretch: [over, under].map(|s| (s * 65536.0).round() as i32),
            strata,
            beds,
        }
    }

    /// The heights of the tile `key`, on this thread.
    pub fn tile(&self, key: TileKey) -> TileHeights {
        self.tiles(&[key], 1).swap_remove(0)
    }

    /// The heights of `keys`, in their order, a tile at a time on `threads` threads (from the
    /// `machine` crate). The thread count changes no byte.
    ///
    /// # Panics
    ///
    /// If a tile reaches more than a radian from its face's middle.
    pub fn tiles(&self, keys: &[TileKey], threads: usize) -> Vec<TileHeights> {
        let tiles: Vec<point::Tile> = keys.iter().map(|&k| self.checked(k)).collect();
        let cells = self.cells(&tiles, threads);
        let numbered: Vec<usize> = (0..tiles.len()).collect();
        machine::par_map(&numbered, 1, threads, |&n| {
            self.make(&tiles[n], n, &cells.words)
        })
    }

    fn checked(&self, key: TileKey) -> point::Tile {
        assert!(key.face < 6 && key.level < 20, "no such tile: {key:?}");
        for at in key.at {
            let first = i64::from(at) * TILE as i64;
            let far = first.abs().max((first + TILE as i64 - 1).abs()) << key.level;
            assert!(
                far <= i64::from(self.map.radius()),
                "a tile off its face: {key:?}"
            );
        }
        point::Tile::new(key)
    }

    /// The strata step's Province cells near each tile.
    fn cells(&self, tiles: &[point::Tile], threads: usize) -> whole::Cells {
        let boxes: Vec<_> = tiles
            .iter()
            .map(|tile| {
                self.strata.stepped_at(tile.level).then(|| {
                    // Each component of a point's place is monotone between the tile's edges and
                    // the face's middle lines, so those nine points bound it.
                    let steps = |a: usize| {
                        let middle = (-tile.origin[a]).clamp(0, TILE as i32 - 1);
                        [0, TILE as i32 - 1, middle]
                    };
                    let (mut low, mut high) = ([i32::MAX; 3], [i32::MIN; 3]);
                    for i in steps(0) {
                        for j in steps(1) {
                            let fine = point::point_of(&self.params, tile, i, j).fine;
                            for a in 0..3 {
                                // Room for the rounding of the projection.
                                low[a] = low[a].min(fine[a] - 16);
                                high[a] = high[a].max(fine[a] + 16);
                            }
                        }
                    }
                    (low, high)
                })
            })
            .collect();
        self.strata.cells_on(&boxes, threads)
    }

    /// Tile `n` of a batch; `cells` is the batch's strata cell table.
    fn make(&self, tile: &point::Tile, n: usize, cells: &[i32]) -> TileHeights {
        let params = &self.params;
        let glaciers = self.map.glaciers();
        let mut out = TileHeights {
            ground: Vec::with_capacity(POINTS),
            ice: Vec::with_capacity(POINTS),
        };
        // Caches of pure values: they change no result.
        let mut warp = warp::Cells::default();
        let mut noise = noise::NoiseCells::default();
        let mut block = ice::IceBlock::default();
        let mut quad = map::Quad::default();
        let mut ridge = None;
        let angles: [[(bool, u32, u32); TILE]; 2] = std::array::from_fn(|a| {
            std::array::from_fn(|step| point::angle_of(params, tile, a, step as i32))
        });
        for index in 0..POINTS {
            let (i, j) = (index % TILE, index / TILE);
            let p = point::point_at(params, tile, angles[0][i], angles[1][j]);
            let moved = warp::offset(params, p.at, p.level, &mut warp);
            let place = self
                .texels
                .place(std::array::from_fn(|a| p.fine[a] + moved[a]));
            let [elevation, rough] = self.texels.lookup_at(place, &mut quad);
            let [detail_share, ridge_share, rs] = shares(elevation, rough);
            let ridged = if ridge_share > 0 {
                ridge
                    .get_or_insert_with(|| ridge::Ridge::new(&self.texels, params, tile))
                    .height(params, p.at)
            } else {
                0
            };
            let detail = noise::height(&self.salts, p.at, p.level, &mut noise);
            let height = elevation
                + scale_q16(detail, detail_share)
                + scale_q16(scale_q16(ridged, ridge_share), rs);
            let step = whole::step(
                &self.beds,
                cells,
                self.strata.cell_shift(),
                n,
                p.fine,
                height,
                rough,
                p.level,
            );
            out.ground.push(height + step.shift);
            let (face, x, y) = place;
            let top = ice::sample(glaciers, face, x, y, &mut block);
            out.ice.push(if top == NO_ICE {
                NO_ICE
            } else {
                signed_mul(top, self.stretch[usize::from(top < 0)], 16)
            });
        }
        out
    }
}
