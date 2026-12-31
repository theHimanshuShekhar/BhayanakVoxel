//! The Glaciers' surface in whole numbers: the same spline and curve as the World map reads the
//! ice with.

use super::NO_ICE;
use crate::fixed::{mul_shift, ratio_q30, signed_mul};
use crate::world_map::glacier::Glaciers;

const BARE: i32 = i16::MIN as i32;

/// The last 4 by 4 texels read: a cache, so it changes no result.
#[derive(Default)]
pub(super) struct IceBlock(Option<((usize, i32, i32), [i32; 16])>);

/// The ice's surface in 1/256 Voxel over the sea, before the Relief stretch, at `(x, y)` of
/// `face` (texels, Q16); [`NO_ICE`] where there is none.
pub(super) fn sample(glaciers: &Glaciers, face: usize, x: i32, y: i32, kept: &mut IceBlock) -> i32 {
    let (x, y) = (x - 0x8000, y - 0x8000);
    let cell = (face, x >> 16, y >> 16);
    let (fx, fy) = ((x & 0xffff) as u32, (y & 0xffff) as u32);
    let block = match kept.0 {
        Some((at, block)) if at == cell => block,
        _ => {
            let block = glaciers
                .block(face, cell.1 - 1, cell.2 - 1)
                .map_or([BARE; 16], |b| b.map(i32::from));
            kept.0 = Some((cell, block));
            block
        }
    };
    let mut fill = 0;
    if block.contains(&BARE) {
        if block == [BARE; 16] {
            return NO_ICE;
        }
        let (across_x, across_y) = (spline_q15(fx), spline_q15(fy));
        let weights: [u32; 16] = std::array::from_fn(|n| {
            if block[n] == BARE {
                0
            } else {
                across_x[n % 4] * across_y[n / 4]
            }
        });
        let weight: u32 = weights.iter().sum();
        if weight <= 1 << 29 {
            return NO_ICE;
        }
        // The mean in Q12 units.
        for (&top, w) in block.iter().zip(weights) {
            if w != 0 {
                let part = mul_shift(top.unsigned_abs(), ratio_q30(w, weight), 18) as i32;
                fill += if top < 0 { -part } else { part };
            }
        }
    }
    let height = |top: i32| if top == BARE { fill } else { top << 12 };
    let rows: [[i32; 4]; 4] =
        std::array::from_fn(|y| std::array::from_fn(|x| height(block[y * 4 + x])));
    // The mean of both ways round, as the World map reads the ice.
    let rows_first = curve(rows.map(|row| curve(row, fx)), fy);
    let columns_first = curve(
        std::array::from_fn(|x| curve(rows.map(|row| row[x]), fy)),
        fx,
    );
    // Q12 units of 5 Voxels to 1/256 Voxel.
    let top = (rows_first + columns_first) >> 1;
    let size = mul_shift(top.unsigned_abs(), 5, 4) as i32;
    if top < 0 { -size } else { size }
}

/// The weights of the uniform cubic B-spline at `t` (Q16) in Q15.
fn spline_q15(t: u32) -> [u32; 4] {
    let s = 65536 - t;
    let square = |t| mul_shift(t, t, 4);
    let (t2, s2) = (square(t), square(s));
    let (t3, s3) = (mul_shift(t2, t, 16), mul_shift(s2, s, 16));
    let middle = |t3: u32, t2: u32| ((1 << 30) + 3 * t3 - 6 * t2) / 6;
    [s3 / 6, middle(t3, t2), middle(s3, s2), t3 / 6].map(|w| w >> 13)
}

/// The monotone cubic (Fritsch and Butland) from `p[1]` to `p[2]` at `t` (Q16).
fn curve(p: [i32; 4], t: u32) -> i32 {
    let [before, rise, after] = [p[1] - p[0], p[2] - p[1], p[3] - p[2]];
    // The harmonic mean 2 u v / (u + v), where both have one sign.
    let slope = |u: i32, v: i32| {
        if !((u > 0 && v > 0) || (u < 0 && v < 0)) {
            return 0;
        }
        let (a, b) = (u.unsigned_abs(), v.unsigned_abs());
        let size = mul_shift(a.min(b), ratio_q30(a.max(b), a + b), 29) as i32;
        if u < 0 { -size } else { size }
    };
    let (from, to) = (slope(before, rise), slope(rise, after));
    let t = t as i32;
    let third = from + to - 2 * rise;
    let second = 3 * rise - 2 * from - to + signed_mul(third, t, 16);
    let first = from + signed_mul(second, t, 16);
    p[1] + signed_mul(first, t, 16)
}

/// Whether the ice top `ice` covers ground `height` (both 1/256 Voxel), with no water.
pub(super) fn covers(ice: i32, height: i32) -> bool {
    ice > height && (height >= 0 || ice > 0)
}
