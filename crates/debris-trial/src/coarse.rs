//! A coarser simulation grid: one cell for 2³ or 4³ Voxels.

use crate::grid::*;
use brick_store::VoxelMask;

#[derive(Clone, Copy, PartialEq)]
pub enum Fill {
    /// A cell is solid when any Voxel in it is.
    Any,
    /// A cell is solid when at least half its Voxels are.
    Half,
}

fn cell_of(i: usize, fine: [i32; 3], factor: i32) -> usize {
    let p = [(i & 7) as i32, (i >> 3 & 7) as i32, (i >> 6) as i32];
    let c: [i32; 3] = std::array::from_fn(|a| (fine[a].rem_euclid(factor) * 8 + p[a]) / factor);
    (c[0] + 8 * c[1] + 64 * c[2]) as usize
}

pub fn downsample(masks: &Masks, factor: i32, fill: Fill, threads: usize) -> Masks {
    let mut coarse: Vec<[i32; 3]> = masks
        .0
        .keys()
        .map(|c| c.map(|v| v.div_euclid(factor)))
        .collect();
    coarse.sort_unstable();
    coarse.dedup();
    let need = match fill {
        Fill::Any => 1,
        Fill::Half => (factor * factor * factor / 2) as u8,
    };
    let made = machine::par_map(&coarse, 16, threads, |c| {
        let mut n = [0u8; 512];
        for i in 0..factor * factor * factor {
            let fine = [
                c[0] * factor + i % factor,
                c[1] * factor + i / factor % factor,
                c[2] * factor + i / factor / factor,
            ];
            if let Some(m) = masks.0.get(&fine) {
                for v in bits(m) {
                    n[cell_of(v, fine, factor)] += 1;
                }
            }
        }
        let mut out = EMPTY;
        for (i, &n) in n.iter().enumerate() {
            if n >= need {
                set(&mut out, i);
            }
        }
        out
    });
    Masks(
        coarse
            .into_iter()
            .zip(made)
            .filter(|(_, m)| any(m))
            .collect(),
    )
}

/// The fine Voxels of `fine` that lie in a set cell of `cells` (bricks of the coarse grid).
pub fn write_back(fine: &Masks, cells: &[([i32; 3], VoxelMask)], factor: i32) -> Masks {
    let cells: FastMap<[i32; 3], VoxelMask> = cells.iter().copied().collect();
    let mut out = Masks::default();
    for (c, m) in &fine.0 {
        let Some(cell) = cells.get(&c.map(|v| v.div_euclid(factor))) else {
            continue;
        };
        let mut keep = EMPTY;
        for i in bits(m) {
            if get(cell, cell_of(i, *c, factor)) {
                set(&mut keep, i);
            }
        }
        if any(&keep) {
            out.0.insert(*c, keep);
        }
    }
    out
}
