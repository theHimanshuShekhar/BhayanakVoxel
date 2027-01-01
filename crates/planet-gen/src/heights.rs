//! Tile heights (#562): the ground, the strata step and the Glaciers' surface at every point of a
//! tile, in whole numbers only.
//!
//! This is the definition of tile heights. A GPU pass that makes them must give the same bytes.
//! Trees, rivers, lakes, Formations and Caves are not in them.
//!
//! A tile is [`TILE`] by [`TILE`] points of one cube face, evenly spaced by angle: the points of a
//! level `L` tile are `2^L` Voxels apart at sea level. Heights are in 1/256 Voxel over the sea.
//!
//! The brick maker reads them: [`crate::planet::Planet`] blends the ground between tile points,
//! with the rivers and lakes cut through them.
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

use std::borrow::Cow;
use std::sync::Arc;

use crate::fixed::{mix, scale_q16, signed_mul, smooth_q16};
use crate::strata::{Strata, whole};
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

/// One point of a tile, with what the brick maker needs besides [`TileHeights`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct Raw {
    /// The point on the sea sphere, in 1/256 lattice point (1/128 Voxel).
    pub fine: [i32; 3],
    /// The map's elevation there, in 1/256 Voxel over the sea.
    pub elevation: i32,
    /// The ground, as [`TileHeights::ground`].
    pub ground: i32,
    /// The Glaciers' surface, as [`TileHeights::ice`].
    pub ice: i32,
}

/// What a [`HeightMaker`] works out once for a Planet, owned, so that it can be kept beside the
/// map and used again.
pub(crate) struct Prepared {
    params: Params,
    salts: [u64; 7],
    /// The Relief's stretch of heights over and under the sea, Q16.
    stretch: [i32; 2],
    strata: Strata,
    beds: Vec<i32>,
}

impl Prepared {
    /// `None` for a Planet too small for tile heights (see [`MIN_RADIUS`]).
    pub(crate) fn new(map: &WorldMap) -> Option<Prepared> {
        Prepared::with(map, Strata::new(map))
    }

    /// [`Prepared::new`] with the Planet's own `strata`, whose steps the heights have.
    pub(crate) fn with(map: &WorldMap, strata: Strata) -> Option<Prepared> {
        (map.radius() >= MIN_RADIUS).then(|| {
            let beds = whole::Tables::view(map, &strata).beds();
            let (over, under) = map.stretch();
            Prepared {
                params: Params::new(map),
                salts: noise::detail_salts(map.seed()),
                stretch: [over, under].map(|s| (s * 65536.0).round() as i32),
                strata,
                beds,
            }
        })
    }
}

/// The least sea radius in Voxels that tile heights are made for.
pub(crate) const MIN_RADIUS: i32 = 1 << 18;

impl Prepared {
    /// The strata the heights step by.
    pub(crate) fn strata(&self) -> &Strata {
        &self.strata
    }
}

/// What [`HeightMaker`] keeps from one call to the next, for one Planet: pure values, which
/// change no result, so that a point asked alone does not pay for all of them again.
#[derive(Default)]
pub(crate) struct Scratch {
    warp: warp::Cells,
    noise: noise::NoiseCells,
    block: ice::IceBlock,
    quad: map::Quad,
    ridge: Option<ridge::Ridge>,
    corners: ridge::Corners,
}

#[cfg(test)]
impl Scratch {
    /// How many ridge corner vectors this one has worked out.
    pub(crate) fn corners_made(&self) -> usize {
        self.corners.made
    }
}

/// Makes the tile heights of one Planet.
pub struct HeightMaker<'a> {
    map: &'a WorldMap,
    texels: map::Texels<'a>,
    prepared: Cow<'a, Arc<Prepared>>,
}

impl<'a> HeightMaker<'a> {
    /// # Panics
    ///
    /// If the Planet's sea radius is under 2^18 Voxels.
    pub fn new(map: &'a WorldMap) -> HeightMaker<'a> {
        assert!(
            map.radius() <= MAX_SEA_RADIUS,
            "sea radius {} Voxels is too big for tile heights",
            map.radius()
        );
        let prepared = Prepared::new(map).expect("a sea radius of at least 2^18 Voxels");
        HeightMaker {
            map,
            texels: map::Texels::new(map),
            prepared: Cow::Owned(Arc::new(prepared)),
        }
    }

    /// A maker that reads what was prepared before. Costs next to nothing.
    pub(crate) fn with(map: &'a WorldMap, prepared: &'a Arc<Prepared>) -> HeightMaker<'a> {
        HeightMaker {
            map,
            texels: map::Texels::new(map),
            prepared: Cow::Borrowed(prepared),
        }
    }

    fn strata(&self) -> whole::Tables<'_> {
        whole::Tables::view(self.map, &self.prepared.strata)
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
            let mut out = TileHeights {
                ground: Vec::with_capacity(POINTS),
                ice: Vec::with_capacity(POINTS),
            };
            let shift = self.strata().cell_shift();
            let level = tiles[n].level;
            let step = |fine, height, rough| {
                let beds = &self.prepared.beds;
                whole::step(beds, &cells.words, shift, n, fine, height, rough, level)
            };
            self.make(
                &tiles[n],
                all_steps(),
                step,
                &mut Scratch::default(),
                |raw| {
                    out.ground.push(raw.ground);
                    out.ice.push(raw.ice);
                },
            );
            out
        })
    }

    /// The points `steps` (each `[along the first axis, along the second]`, under [`TILE`]) of
    /// the tile `key`, on this thread: the same numbers as the whole tile has. Only what these
    /// points need is worked out. `record` gives the [`HeightMaker::record`] of a cell, which
    /// the caller may keep from one call to the next.
    pub(crate) fn points(
        &self,
        key: TileKey,
        steps: impl Iterator<Item = [usize; 2]>,
        mut record: impl FnMut([i32; 3]) -> Arc<[i32]>,
        scratch: &mut Scratch,
    ) -> Vec<Raw> {
        let tile = self.checked(key);
        let strata = self.strata();
        let (stepped, shift) = (strata.stepped_at(tile.level), strata.cell_shift());
        // Nearly every point is in the cell of the one before it.
        let mut last: Option<([i32; 3], Arc<[i32]>)> = None;
        let step = |fine, height, rough| {
            if !stepped {
                return whole::Step::NONE;
            }
            let beds = &self.prepared.beds;
            whole::step_in(
                beds,
                shift,
                fine,
                height,
                rough,
                tile.level,
                |index| match &last {
                    Some((at, words)) if *at == index => words.clone(),
                    _ => {
                        let words = record(index);
                        last = Some((index, words.clone()));
                        words
                    }
                },
            )
        };
        let mut out = Vec::with_capacity(steps.size_hint().0);
        self.make(&tile, steps, step, scratch, |raw| out.push(raw));
        out
    }

    /// The strata step's record of the Province cell `index`: a function of the index alone.
    pub(crate) fn record(&self, index: [i32; 3]) -> Vec<i32> {
        self.strata().record(index)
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
                self.strata().stepped_at(tile.level).then(|| {
                    // Each component of a point's place is monotone between the tile's edges and
                    // the face's middle lines, so those nine points bound it.
                    let steps = |a: usize| {
                        let middle = (-tile.origin[a]).clamp(0, TILE as i32 - 1);
                        [0, TILE as i32 - 1, middle]
                    };
                    let (mut low, mut high) = ([i32::MAX; 3], [i32::MIN; 3]);
                    for i in steps(0) {
                        for j in steps(1) {
                            let fine = point::point_of(&self.prepared.params, tile, i, j).fine;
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
        self.strata().cells_on(&boxes, threads)
    }

    /// The points `steps` of `tile`, in order; `step` is the strata step of a point from its
    /// `fine` place, its height and the map's roughness there.
    fn make(
        &self,
        tile: &point::Tile,
        steps: impl Iterator<Item = [usize; 2]>,
        mut step: impl FnMut([i32; 3], i32, i32) -> whole::Step,
        scratch: &mut Scratch,
        mut put: impl FnMut(Raw),
    ) {
        let prepared = &**self.prepared;
        let params = &prepared.params;
        let glaciers = self.map.glaciers();
        let Scratch {
            warp,
            noise,
            block,
            quad,
            ridge,
            corners,
        } = scratch;
        let mut angles: [[Option<(bool, u32, u32)>; TILE]; 2] = [[None; TILE]; 2];
        let points: Vec<point::Point> = steps
            .map(|[i, j]| {
                let mut angle = |a: usize, step: usize| {
                    *angles[a][step]
                        .get_or_insert_with(|| point::angle_of(params, tile, a, step as i32))
                };
                let (a, b) = (angle(0, i), angle(1, j));
                point::point_at(params, tile, a, b)
            })
            .collect();
        // The lattice points the ridged layer's corners are wanted about.
        let (mut low, mut high) = ([i32::MAX; 3], [i32::MIN; 3]);
        for p in &points {
            for a in 0..3 {
                low[a] = low[a].min(p.at[a]);
                high[a] = high[a].max(p.at[a]);
            }
        }
        // A box kept from a call before serves only the points it holds.
        if ridge
            .as_ref()
            .is_some_and(|kept| !kept.covers(tile.level, low, high))
        {
            *ridge = None;
        }
        for p in points {
            let moved = warp::offset(params, p.at, p.level, warp);
            let place = self
                .texels
                .place(std::array::from_fn(|a| p.fine[a] + moved[a]));
            let [elevation, rough] = self.texels.lookup_at(place, quad);
            let [detail_share, ridge_share, rs] = shares(elevation, rough);
            let ridged = if ridge_share > 0 {
                ridge
                    .get_or_insert_with(|| {
                        ridge::Ridge::new(&self.texels, params, tile.level, low, high, corners)
                    })
                    .height(params, p.at)
            } else {
                0
            };
            let detail = noise::height(&prepared.salts, p.at, p.level, noise);
            let height = elevation
                + scale_q16(detail, detail_share)
                + scale_q16(scale_q16(ridged, ridge_share), rs);
            let step = step(p.fine, height, rough);
            let (face, x, y) = place;
            let top = ice::sample(glaciers, face, x, y, block);
            put(Raw {
                fine: p.fine,
                elevation,
                ground: height + step.shift,
                ice: if top == NO_ICE {
                    NO_ICE
                } else {
                    signed_mul(top, prepared.stretch[usize::from(top < 0)], 16)
                },
            });
        }
    }
}

/// Every point of a tile, row by row.
fn all_steps() -> impl Iterator<Item = [usize; 2]> {
    (0..POINTS).map(|n| [n % TILE, n / TILE])
}
