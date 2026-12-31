//! The domain warp in whole numbers: how far the map is read from each point.

use super::Params;
use crate::fixed::{blend, mix, smooth_q16};

/// The cells of the warp's octaves, in lattice points.
const CELLS: [i32; 5] = [65536, 16384, 8192, 4096, 1024];

/// A lattice cell and the three parts' values at its eight corners.
type Cell = ([i32; 3], [[i32; 8]; 3]);

/// The cell each octave was last read in: a cache, so it changes no result.
#[derive(Default)]
pub(super) struct Cells([Option<Cell>; 5]);

/// The warp's displacement at lattice point `at` in 1/256 lattice point.
pub(super) fn offset(params: &Params, at: [i32; 3], level: u32, cells: &mut Cells) -> [i32; 3] {
    let mut total = [0_i32; 3];
    for (k, cell) in CELLS.into_iter().enumerate() {
        if cell < (2 << level) {
            continue;
        }
        let shift = cell.trailing_zeros();
        let lattice = at.map(|p| p >> shift);
        let fade = at.map(|p| smooth_q16(((p & (cell - 1)) as u32) << (16 - shift)));
        if !matches!(&cells.0[k], Some((kept, _)) if *kept == lattice) {
            let values: [[i32; 8]; 3] = std::array::from_fn(|part| {
                let salt = params.warp_salts[part][k];
                std::array::from_fn(|i| {
                    let h = (0..3).fold(salt, |h, a| {
                        let c = lattice[a] + ((i >> a) & 1) as i32;
                        mix(h ^ u64::from(c as u32))
                    });
                    (h >> 40) as i32
                })
            });
            cells.0[k] = Some((lattice, values));
        }
        let Some((_, values)) = &cells.0[k] else {
            unreachable!("just made")
        };
        for (v, total) in values.iter().zip(&mut total) {
            let x = |i: usize| blend(v[i], v[i + 1], fade[0]);
            let y = |i: usize| blend(x(i), x(i + 2), fade[1]);
            let noise = 2 * blend(y(0), y(4), fade[2]) - (1 << 24);
            *total += params.warp_amplitudes[k] * ((noise + 32) >> 6);
        }
    }
    total.map(|t| (t + 512) >> 10)
}
