//! The ridged layer in whole numbers: gradient noise whose corner vectors follow the map's
//! slope, the formulas of `detail::ridged`.

use super::map::Texels;
use super::point::{Tile, point_of};
use super::{Params, RIDGE_CELLS, TILE, warp};
use crate::fixed::{mix, mul_shift, ratio_q30, scale_q16, signed_mul, smooth_q16};

/// One octave's box of cells about a tile, and the corner vector (Q14) at each corner of them.
struct Octave {
    first: [i32; 3],
    dims: [i32; 3],
    corners: Vec<[i16; 3]>,
}

/// Corner vectors that boxes before have made. A point asked alone builds a box of its own, and
/// making its corners again was nearly all of its cost (17 µs of 19). A vector is a pure value
/// of one Planet, its level, octave and corner, so a slot that another corner has taken costs
/// time and nothing else.
#[derive(Default)]
pub(super) struct Corners {
    /// [`SLOTS`] of them, or none before the first corner.
    slots: Vec<Option<(CornerKey, [i16; 3])>>,
    /// How many corner vectors were worked out.
    #[cfg(test)]
    pub(super) made: usize,
}

/// `(level, octave, corner)`.
type CornerKey = (u8, u8, [i32; 3]);

/// A power of 2, several times the corners of the places a thread works at: 96 KiB for each
/// thread that makes points.
const SLOTS: usize = 4096;

impl Corners {
    fn get(&mut self, key: CornerKey, make: impl FnOnce() -> [i16; 3]) -> [i16; 3] {
        if self.slots.is_empty() {
            self.slots = vec![None; SLOTS];
        }
        let (level, octave, [x, y, z]) = key;
        let mixed = (x as u32).wrapping_mul(0x9E37_79B1)
            ^ (y as u32).wrapping_mul(0x85EB_CA77)
            ^ (z as u32).wrapping_mul(0xC2B2_AE3D)
            ^ u32::from(u16::from_le_bytes([level, octave])).wrapping_mul(0x27D4_EB2F);
        // The top bits: a corner's low bits are 0 in the coarse octaves.
        let slot = &mut self.slots[(mixed >> (32 - SLOTS.trailing_zeros())) as usize];
        match slot {
            Some((kept, vector)) if *kept == key => *vector,
            _ => {
                #[cfg(test)]
                {
                    self.made += 1;
                }
                let vector = make();
                *slot = Some((key, vector));
                vector
            }
        }
    }
}

/// The corner vectors that some points of one tile read.
pub(super) struct Ridge {
    level: u32,
    octaves: [Option<Octave>; 5],
}

/// The box of cells about a tile: the first cell, and the corners along each axis.
pub(super) type CellBox = ([i32; 3], [i32; 3]);

/// The box of each octave of `tile` that is on: what [`Ridge::new`] and the GPU pass make corner
/// vectors for.
pub(super) fn boxes(params: &Params, tile: &Tile) -> [Option<CellBox>; 5] {
    let level = tile.level;
    let (mut low, mut high) = ([i32::MAX; 3], [i32::MIN; 3]);
    for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let end = TILE as i32 - 1;
        let at = point_of(params, tile, i * end, j * end).at;
        for a in 0..3 {
            low[a] = low[a].min(at[a]);
            high[a] = high[a].max(at[a]);
        }
    }
    // The tile bulges beyond its corners: by less than (its diagonal)^2 / (4 radius), in
    // lattice points; 2 more for the roundings.
    let diagonal = 45_i64 << level;
    let margin = 2 + (diagonal * diagonal / i64::from(params.sea_128 >> 6)) as i32;
    std::array::from_fn(|k| {
        let cell = RIDGE_CELLS[k];
        if params.ridge_amplitudes[k] == 0 || cell < (2 << tile.level) {
            return None;
        }
        let shift = cell.trailing_zeros();
        let first: [i32; 3] = std::array::from_fn(|a| (low[a] - margin) >> shift);
        let dims: [i32; 3] = std::array::from_fn(|a| ((high[a] + margin) >> shift) - first[a] + 2);
        Some((first, dims))
    })
}

impl Ridge {
    /// The corners for points of `level` within the lattice points from `low` to `high`.
    pub fn new(
        texels: &Texels<'_>,
        params: &Params,
        level: u32,
        low: [i32; 3],
        high: [i32; 3],
        kept: &mut Corners,
    ) -> Ridge {
        let octaves = std::array::from_fn(|k| {
            let cell = RIDGE_CELLS[k];
            if params.ridge_amplitudes[k] == 0 || cell < (2 << level) {
                return None;
            }
            let shift = cell.trailing_zeros();
            let first: [i32; 3] = std::array::from_fn(|a| low[a] >> shift);
            let dims: [i32; 3] = std::array::from_fn(|a| (high[a] >> shift) - first[a] + 2);
            let corners = (0..dims[0] * dims[1] * dims[2])
                .map(|m| {
                    let local = [m % dims[0], m / dims[0] % dims[1], m / (dims[0] * dims[1])];
                    let corner = std::array::from_fn(|a| (first[a] + local[a]) * cell);
                    kept.get((level as u8, k as u8, corner), || {
                        corner_vector(texels, params, level, k, corner)
                    })
                })
                .collect();
            Some(Octave {
                first,
                dims,
                corners,
            })
        });
        Ridge { level, octaves }
    }

    /// Whether these are the corners of `level`, for all points within `low` to `high`.
    pub fn covers(&self, level: u32, low: [i32; 3], high: [i32; 3]) -> bool {
        self.level == level
            && self.octaves.iter().zip(RIDGE_CELLS).all(|(octave, cell)| {
                let shift = cell.trailing_zeros();
                octave.as_ref().is_none_or(|octave| {
                    (0..3).all(|a| {
                        octave.first[a] <= low[a] >> shift
                            && (high[a] >> shift) + 1 < octave.first[a] + octave.dims[a]
                    })
                })
            })
    }

    /// The layer's height at the lattice point `at` of the tile, in 1/256 Voxel.
    pub fn height(&self, params: &Params, at: [i32; 3]) -> i32 {
        let mut total = 0;
        for (k, octave) in self.octaves.iter().enumerate() {
            let Some(octave) = octave else { continue };
            let cell = RIDGE_CELLS[k];
            let shift = cell.trailing_zeros();
            let dims = octave.dims;
            let local: [i32; 3] = std::array::from_fn(|a| (at[a] >> shift) - octave.first[a]);
            assert!(
                (0..3).all(|a| local[a] >= 0 && local[a] + 1 < dims[a]),
                "a point outside its box"
            );
            let base = local[0] + dims[0] * (local[1] + dims[1] * local[2]);
            let t = at.map(|p| (p & (cell - 1)) << (14 - shift));
            let a: [i32; 8] = std::array::from_fn(|i| {
                let bit: [i32; 3] = std::array::from_fn(|a| ((i >> a) & 1) as i32);
                let at = base + bit[0] + dims[0] * (bit[1] + dims[1] * bit[2]);
                let v = octave.corners[at as usize];
                let dot: i32 = (0..3)
                    .map(|a| i32::from(v[a]) * (t[a] - bit[a] * 16384))
                    .sum();
                (dot + 4096) >> 13
            });
            let u = t.map(fade_q14);
            let near = lerp_q14(u[1], lerp_q14(u[0], a[0], a[1]), lerp_q14(u[0], a[2], a[3]));
            let far = lerp_q14(u[1], lerp_q14(u[0], a[4], a[5]), lerp_q14(u[0], a[6], a[7]));
            let n = lerp_q14(u[2], near, far);
            let fold = (3 * n.abs() - 43_691).abs();
            let shape = ((131_072 - 3 * fold + 1) >> 1).max(0);
            total += scale_q16(params.ridge_amplitudes[k], shape as u32);
        }
        total
    }
}

fn fade_q14(t: i32) -> i32 {
    let t = t as u32;
    let t2 = (t * t + 8192) >> 14;
    let t3 = (t2 * t + 8192) >> 14;
    ((t3 * (6 * t2 + 163_840 - 15 * t) + 8192) >> 14) as i32
}

fn lerp_q14(t: i32, a: i32, b: i32) -> i32 {
    a + (((b - a) * t + 8192) >> 14)
}

fn length_of(v: [i32; 3], extra: u32) -> u32 {
    let square = v
        .iter()
        .map(|&c| u64::from(c.unsigned_abs()) * u64::from(c.unsigned_abs()))
        .sum::<u64>();
    (square << extra).isqrt() as u32
}

/// The direction of the lattice point `corner` in Q30.
fn up_q30(corner: [i32; 3]) -> [i32; 3] {
    // Lengths in 1/1024 lattice point.
    let length = length_of(corner, 20);
    std::array::from_fn(|a| {
        let size = ratio_q30(corner[a].unsigned_abs() << 10, length) as i32;
        if corner[a] < 0 { -size } else { size }
    })
}

/// Where the map is read for the direction `up`: warped as a point at sea level, with the warp's
/// octaves that a tile of `level` keeps.
fn warped(params: &Params, up: [i32; 3], level: u32) -> [i32; 3] {
    let sea = up.map(|c| signed_mul(c, params.radius_half, 30));
    let moved = warp::offset(params, sea, level, &mut warp::Cells::default());
    std::array::from_fn(|a| signed_mul(up[a], params.radius_256, 30) + moved[a])
}

/// The ridged corner vector of octave `k` at the lattice point `corner`, in Q14: the
/// formulas of `detail::ridged::corner_vector`.
fn corner_vector(
    texels: &Texels<'_>,
    params: &Params,
    level: u32,
    k: usize,
    corner: [i32; 3],
) -> [i16; 3] {
    if corner == [0; 3] {
        return [0; 3];
    }
    let up = up_q30(corner);
    let w = warped(params, up, level);
    let (elevation, slope) = texels.grain(params, w);
    let steepness = length_of(slope, 0);
    let smooth = |x: i32, from: i32, span: i32| {
        smooth_q16(ratio_q30((x - from).clamp(0, span) as u32, span as u32) >> 14)
    };
    let [low, span, high, high_span] = params.limits;
    let strength = mul_shift(
        smooth(steepness as i32, low, span),
        smooth(elevation, high, high_span),
        16,
    );
    if strength == 0 {
        return [0; 3];
    }
    let hash = |h: usize| {
        let salt = params.ridge_salts[k][h];
        let h = corner
            .into_iter()
            .fold(salt, |h, c| mix(h ^ u64::from(c as u32)));
        (h >> 32) as u32
    };
    let uphill: [i32; 3] = std::array::from_fn(|a| {
        let size = ratio_q30(slope[a].unsigned_abs(), steepness) as i32;
        if slope[a] < 0 { -size } else { size }
    });
    let side: [i32; 3] = std::array::from_fn(|a| {
        let (b, c) = ((a + 1) % 3, (a + 2) % 3);
        signed_mul(up[b], uphill[c], 30) - signed_mul(up[c], uphill[b], 30)
    });
    // (2 h - 1) * 0.84 in Q30.
    let turn = signed_mul((hash(0) ^ 0x8000_0000) as i32, 901_943_132, 31);
    let axis: [i32; 3] = std::array::from_fn(|a| uphill[a] + signed_mul(turn, side[a], 30));
    let along = length_of(axis, 0);
    // 0.4 + 0.6 h, in Q30, times the strength.
    let factor = 429_496_730 + ((u64::from(hash(1)) * 644_245_094) >> 32) as u32;
    let mut size = mul_shift(factor, strength, 16) as i32;
    if hash(2) < 0x8000_0000 {
        size = -size;
    }
    axis.map(|c| {
        let unit = ratio_q30(c.unsigned_abs(), along) as i32;
        let unit = if c < 0 { -unit } else { unit };
        // Q30 times Q30 to Q14.
        signed_mul(unit, size, 46) as i16
    })
}
