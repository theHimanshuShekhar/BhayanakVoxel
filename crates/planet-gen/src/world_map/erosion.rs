//! Stream-power erosion of the world map (#291, `docs/terrain.md` "World-map stages" 7;
//! `docs/research/hydraulic-erosion.md` on the branch `research/hydraulic-erosion`).
//!
//! The stream power law with `n = 1` and `m = 1/2` (rivers cut the land at `K A^(1/2) S`, `A` the
//! area that drains through the texel and `S` the slope), solved by Braun & Willett's implicit
//! scheme on one graph over the whole cube (`grid.rs`, no seams): going from the sea up the river
//! trees, a texel's new height is `(h + F h_receiver) / (1 + F)` with `F = K dt sqrt(A) / dx`, one
//! division and one `sqrt`, with no stability limit. The sea is the base level (a river does not
//! cut below it) and a lake's surface is its basin's base level.
//!
//! **Each step** fills the basins (`routing::fill`, the basin graph), makes the receivers on the
//! filled surface, orders the texels by their distance from the sea along the receivers (breadth
//! first, Barnes 2019), sums the drainage area from the leaves down and solves from the sea up.
//! Every one of those is a pass over *levels*: the texels of a level do not depend on each other,
//! so a level is cut into pieces of a fixed size and run on all the threads, and a result is the
//! same on any of them. It is never one walk of a stack. The heights are integers (sixteenths of a
//! storage unit), the area is an integer, and the one float formula per texel uses `+ - * /` and
//! `sqrt` of values that are the same on every machine.
//!
//! **Uplift** is the plates' collision belts (`docs/terrain.md`, "Decided with the owner" 5): the
//! landform model's `uplift` field, so the ranges stay where the plates put them.
//!
//! **Modes** ([`ErosionMode`]): *amplify* runs the steps on the map's own heights; *coarse to
//! fine* runs many steps on a map a quarter of the size, adds what they changed (smoothly upsampled)
//! to the fine heights, and runs a few steps there. `docs/perf` and the PR say which the build
//! uses and why.

use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

use machine::{par_chunks, par_fill};

use super::grid::{Grid, NONE};
use super::routing::{self, each, expand};
use super::{PIECE, join, step};

/// Heights in the solver are whole numbers of this many to a storage unit.
const FINE: i32 = 16;

/// How the erosion is run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErosionMode {
    /// `steps` steps on the map's own heights.
    Amplify { steps: usize },
    /// `coarse` steps on a map a quarter of the size (an eighth of its texels' count is not
    /// needed: a sixteenth), then `fine` steps at the map's size.
    CoarseToFine { coarse: usize, fine: usize },
}

impl ErosionMode {
    /// What the build uses.
    pub const DEFAULT: ErosionMode = ErosionMode::Amplify { steps: 20 };
}

/// `K dt` of a step: `F = K dt sqrt(texels that drain through)` for a river, whatever the size of
/// the map (the area and the width of a texel cancel).
const KDT: f64 = 0.03;
/// The most that a texel of the strongest collision belt rises in a step, in metres.
const UPLIFT_METRES: f64 = 6.0;

/// The map's heights after `mode`'s erosion. `uplift` is the plates' collision belts, a byte a
/// texel, and `weights` the texels' areas of a face (`area_weights`).
pub(super) fn run(
    base: &[i16],
    uplift: &[u8],
    size: u32,
    weights: &[u32],
    threads: usize,
    mode: ErosionMode,
) -> Vec<i16> {
    let fine = Grid::new(size);
    let count = fine.count();
    let units = routing::area_units(weights);
    let mut h: Vec<i32> = vec![0; count];
    par_fill(&mut h, PIECE, threads, |t| i32::from(base[t]) * FINE);
    match mode {
        ErosionMode::Amplify { steps } => {
            for _ in 0..steps {
                step_once(&mut h, uplift, &units, fine, threads);
            }
        }
        ErosionMode::CoarseToFine {
            coarse,
            fine: fine_steps,
        } => {
            let factor = 4u32;
            if size.is_multiple_of(factor) && size / factor >= 16 {
                let size_c = size / factor;
                let grid_c = Grid::new(size_c);
                let (mut hc, upc, unitc) = downsample(&h, uplift, &units, size, factor, threads);
                let before = hc.clone();
                for _ in 0..coarse {
                    step_once(&mut hc, &upc, &unitc, grid_c, threads);
                }
                let delta: Vec<i32> = hc.iter().zip(&before).map(|(a, b)| a - b).collect();
                let up = upsample(&delta, size_c, size, factor, threads);
                par_chunks(&mut h, PIECE, threads, |from, chunk| {
                    for (k, slot) in chunk.iter_mut().enumerate() {
                        if *slot >= 0 {
                            *slot = (*slot + up[from + k]).max(0);
                        }
                    }
                });
            }
            for _ in 0..fine_steps {
                step_once(&mut h, uplift, &units, fine, threads);
            }
        }
    }
    let mut out = vec![0i16; count];
    par_fill(&mut out, PIECE, threads, |t| {
        if base[t] < 0 {
            base[t]
        } else {
            ((h[t] + FINE / 2).div_euclid(FINE)).clamp(0, i32::from(i16::MAX)) as i16
        }
    });
    out
}

/// One step: the basins filled, the receivers, the levels, the area and the implicit solve.
fn step_once(h: &mut [i32], uplift: &[u8], units: &[u8], grid: Grid, threads: usize) {
    let count = h.len();
    let face = units.len();
    let surface = routing::fill(h, grid, threads, false).surface;
    let receiver = routing::receivers(&surface, grid, threads);
    // The levels: the land texels that drain into the sea (or have nowhere to), then the texels
    // that drain into those, and so on. A texel is the receiver of its donors alone, so no texel
    // is in two levels.
    let first: Vec<u32> = machine::par_pieces(count.div_ceil(PIECE), threads, |piece| {
        (piece * PIECE..((piece + 1) * PIECE).min(count))
            .filter(|&t| {
                surface[t] >= 0 && (receiver[t] == NONE || surface[receiver[t] as usize] < 0)
            })
            .map(|t| t as u32)
            .collect::<Vec<u32>>()
    })
    .into_iter()
    .flatten()
    .collect();
    let mut order = first;
    let mut bounds = vec![0usize, order.len()];
    loop {
        let (a, b) = (bounds[bounds.len() - 2], bounds[bounds.len() - 1]);
        let next = expand(&order[a..b], threads, |t, out| {
            for n in grid.neighbours(t as usize) {
                if n != NONE && receiver[n as usize] == t {
                    out.push(n);
                }
            }
        });
        if next.is_empty() {
            break;
        }
        order.extend(next);
        bounds.push(order.len());
    }
    // The area that drains through each texel, from the last level to the first: each texel
    // adds its donors', which are all final.
    let area: Vec<AtomicU32> = (0..count).map(|_| AtomicU32::new(0)).collect();
    for k in (0..bounds.len() - 1).rev() {
        each(&order[bounds[k]..bounds[k + 1]], threads, |t| {
            let t = t as usize;
            let mut a = u32::from(units[t % face]);
            for n in grid.neighbours(t) {
                if n != NONE && receiver[n as usize] == t as u32 {
                    a += area[n as usize].load(Ordering::Relaxed);
                }
            }
            area[t].store(a, Ordering::Relaxed);
        });
    }
    // The heights the solve starts from: the old ones and the uplift.
    let rise =
        ((UPLIFT_METRES * f64::from(super::ELEVATION_UNITS_PER_METRE)) * f64::from(FINE)) as i32;
    let mut start = vec![0i32; count];
    {
        let h: &[i32] = h;
        par_fill(&mut start, PIECE, threads, |t| {
            if h[t] < 0 {
                h[t]
            } else {
                h[t] + i32::from(uplift[t]) * rise / 255
            }
        });
    }
    let new: Vec<AtomicI32> = start.into_iter().map(AtomicI32::new).collect();
    let c = KDT / 4.0;
    for k in 0..bounds.len() - 1 {
        each(&order[bounds[k]..bounds[k + 1]], threads, |t| {
            let t = t as usize;
            let r = receiver[t];
            if r == NONE {
                return;
            }
            let r = r as usize;
            let up = new[t].load(Ordering::Relaxed);
            let lower = if surface[r] < 0 {
                0
            } else if surface[r] > h[r] {
                // The receiver is under a lake: the water is the base level.
                surface[r]
            } else {
                new[r].load(Ordering::Relaxed)
            };
            if up <= lower {
                return;
            }
            let f = c * f64::from(area[t].load(Ordering::Relaxed)).sqrt();
            let solved = (f64::from(up) + f * f64::from(lower)) / (1.0 + f);
            new[t].store((solved + 0.5) as i32, Ordering::Relaxed);
        });
    }
    par_chunks(h, PIECE, threads, |from, chunk| {
        for (k, slot) in chunk.iter_mut().enumerate() {
            *slot = new[from + k].load(Ordering::Relaxed);
        }
    });
}

/// The map a `factor`th of the size: the mean height of each block of texels, the greatest uplift
/// and the mean area of the blocks (a block is `factor * factor` of the texels).
fn downsample(
    h: &[i32],
    uplift: &[u8],
    units: &[u8],
    size: u32,
    factor: u32,
    threads: usize,
) -> (Vec<i32>, Vec<u8>, Vec<u8>) {
    let size_c = size / factor;
    let count_c = 6 * (size_c as usize).pow(2);
    let (s, f, sc) = (size as usize, factor as usize, size_c as usize);
    let block = |index: usize| -> (usize, usize) {
        let (face, rest) = (index / (sc * sc), index % (sc * sc));
        (face, (rest / sc) * f * s + (rest % sc) * f)
    };
    let mut height = vec![0i32; count_c];
    par_fill(&mut height, PIECE, threads, |index| {
        let (face, corner) = block(index);
        let mut sum = 0i64;
        for dj in 0..f {
            for di in 0..f {
                sum += i64::from(h[face * s * s + corner + dj * s + di]);
            }
        }
        (sum / (f * f) as i64) as i32
    });
    let mut up = vec![0u8; count_c];
    par_fill(&mut up, PIECE, threads, |index| {
        let (face, corner) = block(index);
        (0..f * f)
            .map(|q| uplift[face * s * s + corner + (q / f) * s + q % f])
            .max()
            .unwrap_or(0)
    });
    // A coarse texel is one texel of its own map: the same 16/16 of an average texel, whatever
    // its area (the area is counted in the map's own texels, so a river is as wide to it).
    let _ = units;
    (height, up, vec![16u8; sc * sc])
}

/// `delta` of a map of `size_c` texels a face, smoothly interpolated to `size` texels a face:
/// bilinear between the centres of the coarse texels, over the faces' edges.
fn upsample(delta: &[i32], size_c: u32, size: u32, factor: u32, threads: usize) -> Vec<i32> {
    let count = 6 * (size as usize).pow(2);
    let mut out = vec![0i32; count];
    let width = size as usize;
    let f = i64::from(factor);
    // The coarse coordinate of fine texel `k` is (2k + 1 - factor) / (2 factor): its floor and
    // the remainder, in 1/(2 factor).
    let split = |k: usize| -> (i32, f64) {
        let num = 2 * k as i64 + 1 - f;
        let i0 = num.div_euclid(2 * f);
        (i0 as i32, (num - i0 * 2 * f) as f64 / (2 * f) as f64)
    };
    let last = size_c as i32 - 1;
    let read = |face: usize, i: i32, j: i32| -> f64 {
        let (ci, cj) = (i.clamp(0, last), j.clamp(0, last));
        let at = |(f, a, b): (usize, u32, u32)| f64::from(delta[join(size_c, f, a, b)]);
        let inner = at((face, ci as u32, cj as u32));
        let across_i = || at(step(size_c, face, ci as u32, cj as u32, usize::from(i > 0)));
        let across_j = || {
            at(step(
                size_c,
                face,
                ci as u32,
                cj as u32,
                2 + usize::from(j > 0),
            ))
        };
        match (i != ci, j != cj) {
            (false, false) => inner,
            (true, false) => across_i(),
            (false, true) => across_j(),
            (true, true) => (inner + across_i() + across_j()) / 3.0,
        }
    };
    par_chunks(&mut out, PIECE, threads, |from, chunk| {
        for (k, slot) in chunk.iter_mut().enumerate() {
            let index = from + k;
            let (face, rest) = (index / (width * width), index % (width * width));
            let ((i0, fx), (j0, fy)) = (split(rest % width), split(rest / width));
            let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
            let v = lerp(
                lerp(read(face, i0, j0), read(face, i0 + 1, j0), fx),
                lerp(read(face, i0, j0 + 1), read(face, i0 + 1, j0 + 1), fx),
                fy,
            );
            *slot = (v + 0.5) as i32;
        }
    });
    out
}
