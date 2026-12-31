//! The points of a tile: a cube face laid on the sea sphere by equal angles, in whole numbers.

use super::{Params, TILE, TileKey};
use crate::fixed::mul_shift;

/// A tile, as the maths reads it: the place of its first point, in points of the tile's level
/// along the two face axes, then the face and the level.
#[derive(Clone, Copy, Debug)]
pub(super) struct Tile {
    pub origin: [i32; 2],
    pub face: u32,
    pub level: u32,
}

impl Tile {
    pub fn new(key: TileKey) -> Tile {
        Tile {
            origin: key.at.map(|a| a * TILE as i32),
            face: u32::from(key.face),
            level: u32::from(key.level),
        }
    }
}

/// A point of a tile.
#[derive(Clone, Copy)]
pub(super) struct Point {
    /// The direction in 1/256 lattice point, at sea level.
    pub fine: [i32; 3],
    /// The nearest lattice point (2 Voxels).
    pub at: [i32; 3],
    pub level: u32,
}

/// (sine, cosine) in Q31 of the angle `x` in Q31 radians, `x` at most 1: Taylor series.
fn sin_cos(x: u32) -> (u32, u32) {
    let x2 = mul_shift(x, x, 31);
    let step = |c: u32, rest: u32| c - mul_shift(x2, rest, 31);
    let sine = step(
        357_913_941,
        step(17_895_697, step(426_088, step(5_918, 54))),
    );
    let cosine = step(
        1_073_741_824,
        step(89_478_485, step(2_982_616, step(53_261, 592))),
    );
    (mul_shift(x, step(1 << 31, sine), 31), step(1 << 31, cosine))
}

/// 1 / sqrt(s) in Q30 for `s` in Q31 within [0.75, 1]: three Newton steps.
fn inverse_sqrt(s: u32) -> u32 {
    let mut r = (3_u32 << 29) - (s >> 2);
    for _ in 0..3 {
        let sr2 = mul_shift(s, mul_shift(r, r, 30), 31);
        r = mul_shift(r, (3_u32 << 30) - sr2, 31);
    }
    r
}

/// (negative, sine, cosine) of the angle at point `step` along axis `a` of `tile`.
pub(super) fn angle_of(params: &Params, tile: &Tile, a: usize, step: i32) -> (bool, u32, u32) {
    let n = (tile.origin[a] + step) << tile.level;
    // Voxels along the arc times 2^50 / radius, to Q31 radians.
    let x = mul_shift(n.unsigned_abs(), params.arc, 19);
    let (sine, cosine) = sin_cos(x);
    (n < 0, sine, cosine)
}

/// Point `(i, j)` of `tile`: the cube face projection of `tile_directions`, in whole numbers.
pub(super) fn point_of(params: &Params, tile: &Tile, i: i32, j: i32) -> Point {
    point_at(
        params,
        tile,
        angle_of(params, tile, 0, i),
        angle_of(params, tile, 1, j),
    )
}

/// [`point_of`] with the two angles made: a tile has only 64 of each.
pub(super) fn point_at(
    params: &Params,
    tile: &Tile,
    (neg1, s1, c1): (bool, u32, u32),
    (neg2, s2, c2): (bool, u32, u32),
) -> Point {
    // (1, tan a, tan b) times cos a * cos b.
    let v = [
        mul_shift(c1, c2, 31),
        mul_shift(s1, c2, 31),
        mul_shift(c1, s2, 31),
    ];
    let square = v.iter().map(|&c| u64::from(c) * u64::from(c)).sum::<u64>();
    let r = inverse_sqrt(((square + (1 << 30)) >> 31) as u32);
    let major = (tile.face / 2) as usize;
    let mut fine = [0; 3];
    for (k, negative) in [!tile.face.is_multiple_of(2), neg1, neg2]
        .into_iter()
        .enumerate()
    {
        let size = mul_shift(mul_shift(v[k], r, 30), params.sea_128, 31) as i32;
        fine[(major + k) % 3] = if negative { -size } else { size };
    }
    Point {
        fine,
        at: fine.map(|c| (c + 128) >> 8),
        level: tile.level,
    }
}
