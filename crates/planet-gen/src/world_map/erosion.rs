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
//! **Modes** ([`ErosionMode`]): *coarse to fine* (the build's, the owner's decision of 2026-12-02)
//! runs most steps on a map a quarter of the size, adds what they changed (smoothly upsampled) to
//! the fine heights, and runs a few steps there; *amplify* runs all the steps on the map's own
//! heights. With `F = K dt sqrt(texels)` a step is the same physical `K dt` at any texel size, so
//! the two modes are compared at the same total erosion time (17 + 3 steps against 20): the
//! coarse steps cost a sixteenth of a fine one. `docs/terrain.md` has the measurements.

use std::sync::RwLock;
use std::sync::atomic::{AtomicI64, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use machine::{par_chunks, par_fill, par_pieces};

use super::grid::{Grid, NONE};
use super::routing::{self, Scratch, Share, rounds, rounds_back};
use super::{PIECE, join, step};

/// Heights in the solver are whole numbers of this many to a storage unit.
const FINE: i32 = 16;

/// How long the parts of the steps took, summed over the steps (what the PR measures at 1 and at
/// all threads), and how far each step moved the land.
#[derive(Clone, Debug, Default)]
pub struct StreamParts {
    /// The basin fill.
    pub fill: Duration,
    /// The receivers.
    pub receivers: Duration,
    /// Resetting the area and the heights the solve starts from, counting each texel's donors and
    /// finding the first round (one parallel pass; it was the levels' breadth first walk, which
    /// the rounds of `area` now make).
    pub levels: Duration,
    /// The rounds from the leaves down the river trees, which add the drainage area of each texel
    /// to its receiver's and leave the order that the solve goes back through.
    pub area: Duration,
    /// The implicit solve (the rounds backwards) and the write back.
    pub solve: Duration,
    /// The mean change of a land texel's height in each step, in metres, step by step in the order
    /// they ran (the coarse steps first), each as `(mean, greatest)`: it goes toward 0 as the land
    /// comes to its steady state, where the uplift and the rivers' cutting balance.
    pub change: Vec<Change>,
}

/// How far one step moved the land, over its land texels, in metres.
#[derive(Clone, Copy, Debug, Default)]
pub struct Change {
    /// The mean of the heights' change, signed: what the step took off the land (negative) or put
    /// on it, which is 0 where the uplift and the cutting balance.
    pub net: f64,
    /// The mean of the change's size.
    pub mean: f64,
    /// The greatest change.
    pub greatest: f64,
    /// The mean height of the land after the step.
    pub height: f64,
}

/// How the erosion is run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErosionMode {
    /// `steps` steps on the map's own heights.
    Amplify { steps: usize },
    /// `coarse` steps on a map a quarter of the size, then `fine` steps at the map's size: the
    /// coarse steps' changes (smoothly upsampled) are added to the fine heights.
    CoarseToFine { coarse: usize, fine: usize },
    /// For measuring a candidate steady state (#292), never the build's: [`CoarseToFine`] with a
    /// `KDT` of `kdt_milli` thousandths and a floor of `floor_mm` millimetres a step of uplift on
    /// all land, under the collision belts' own (a belt's texel rises by the greater of the two).
    ///
    /// [`CoarseToFine`]: ErosionMode::CoarseToFine
    Tuned {
        coarse: usize,
        fine: usize,
        kdt_milli: u32,
        floor_mm: u32,
    },
}

impl ErosionMode {
    /// The `K dt` of a step and the floor of uplift on all land in a step, in metres.
    fn tuning(self) -> (f64, f64) {
        match self {
            ErosionMode::Tuned {
                kdt_milli,
                floor_mm,
                ..
            } => (f64::from(kdt_milli) / 1000.0, f64::from(floor_mm) / 1000.0),
            _ => (KDT, 0.0),
        }
    }

    /// What the build uses: 17 steps at a quarter of the size, then 3 at the map's, which is 20
    /// steps of erosion time, as amplify's 20. **The coarse phase is not at a steady state**, and
    /// cannot be at this `KDT` and uplift without the ranges going: the land outside the collision
    /// belts has no uplift and lowers for as long as it runs (`docs/terrain.md`, "Erosion").
    pub const DEFAULT: ErosionMode = ErosionMode::CoarseToFine {
        coarse: 17,
        fine: 3,
    };
}

/// `K dt` of a step: `F = K dt sqrt(texels that drain through)` for a river, whatever the size of
/// the map (the area and the width of a texel cancel).
const KDT: f64 = 0.03;
/// The most that a texel of the strongest collision belt rises in a step, in metres.
const UPLIFT_METRES: f64 = 6.0;
/// The erodibility of the softest ground (hardness 0) and the hardest (hardness 255), as
/// factors of the stream-power coefficient `K dt`: soft rock cuts faster, hard rock slower, so
/// hard rock stands steep (#417).
const ERODIBILITY_SOFT: f64 = 1.75;
const ERODIBILITY_HARD: f64 = 0.35;
/// Implicit hillslope diffusion of a step, as `D dt` in square metres: the softest ground creeps
/// the most, hard ground the least (#417). Restated in metres so the same physical rounding is
/// the same at any map size and Planet radius: the implicit parameter is `D dt / dx^2`, with
/// `dx` the texel's width in metres. At 100 km on the 4096-texel map (38.35 m a texel) the
/// softest ground has `lambda = 0.22` and the hardest `0.02`.
const DIFFUSION_SOFT_M2: f64 = 323.5;
const DIFFUSION_HARD_M2: f64 = 29.5;
/// The scale of the integer `lambda` of a step's diffusion pass (a millionth).
const DIFFUSION_SCALE: i64 = 1_000_000;
/// Jacobi iterations of the implicit diffusion solve in a step.
const DIFFUSION_ITERATIONS: usize = 8;

/// What the cache's key knows of the erosion (`cache::params_hash`): the mode the build uses and
/// the two constants of a step. The key's probe is a map of 16 texels, which every mode runs at
/// full size (`erosion::run`), so the probe cannot tell amplify's 20 steps from the 17 and 3 of
/// coarse to fine, and a cache of the one would have been read as the other's.
/// How many texels a side of the full map make one of the coarse map's.
const COARSE_FACTOR: u32 = 4;

pub(super) fn key() -> u64 {
    key_of(ErosionMode::DEFAULT)
}

/// [`key`] of `mode`.
pub(super) fn key_of(mode: ErosionMode) -> u64 {
    let (kind, a, b) = match mode {
        ErosionMode::Amplify { steps } => (1, steps as u64, 0),
        ErosionMode::CoarseToFine { coarse, fine } => (2, coarse as u64, fine as u64),
        ErosionMode::Tuned { coarse, fine, .. } => (3, coarse as u64, fine as u64),
    };
    // What a tuned mode changes is in its key (the default's key is as it was).
    let tuned = match mode {
        ErosionMode::Tuned {
            kdt_milli,
            floor_mm,
            ..
        } => vec![u64::from(kdt_milli), u64::from(floor_mm)],
        _ => Vec::new(),
    };
    // The probe of the cache's key is too small to take the coarse path, so a change to it
    // (`downsample`, `upsample`, the coarse texels' area) needs `GENERATOR_VERSION` raised; the
    // factor is in the key.
    [
        kind,
        a,
        b,
        KDT.to_bits(),
        UPLIFT_METRES.to_bits(),
        u64::from(COARSE_FACTOR),
        u64::from(routing::SCATTER_POWER),
        RECEIVER_SALT,
        UPSAMPLE_SPLINE,
        ERODIBILITY_SOFT.to_bits(),
        ERODIBILITY_HARD.to_bits(),
        DIFFUSION_SOFT_M2.to_bits(),
        DIFFUSION_HARD_M2.to_bits(),
        DIFFUSION_SCALE as u64,
        DIFFUSION_ITERATIONS as u64,
    ]
    .into_iter()
    .chain(tuned)
    .fold(0xcbf2_9ce4_8422_2325u64, |h, w| {
        (h ^ w).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The salt of the receivers' draw in the solve (see `routing::receivers_scattered`): a
/// constant, so that the map is the same whatever the seed's other hashes.
const RECEIVER_SALT: u64 = 0x0E20_51D0_7E0A_CE1E;

/// How the coarse steps' changes are spread onto the map ([`upsample`]): which spline. The
/// cache's probe is too small to take the coarse path, so it is in the key.
const UPSAMPLE_SPLINE: u64 = 4;

/// The arrays of a step, allocated once for the run: the receivers, the surface, the donors a
/// texel waits for, the order of the texels, and the fill's two arrays, which the step uses again
/// as the drainage area (`scratch.roots`) and the heights it is solving for (`scratch.levels`)
/// once the fill is done with them.
struct Work {
    surface: Vec<i32>,
    receiver: Vec<u32>,
    scratch: Scratch,
    waiting: Vec<AtomicU8>,
    order: RwLock<Vec<u32>>,
    /// The second buffer of the implicit hillslope diffusion (the solved heights are the first
    /// when it starts, then `surface`, which the step is done with, is reused for it).
    diffused: Vec<i32>,
}

impl Work {
    fn new(count: usize) -> Work {
        Work {
            surface: vec![0; count],
            receiver: vec![0; count],
            scratch: Scratch::new(count),
            waiting: (0..count).map(|_| AtomicU8::new(0)).collect(),
            order: RwLock::new(Vec::new()),
            diffused: vec![0; count],
        }
    }
}

/// The map's heights after `mode`'s erosion. `uplift` is the plates' collision belts, a byte a
/// texel, and `weights` the texels' areas of a face (`area_weights`).
#[cfg_attr(not(test), allow(dead_code))]
#[allow(clippy::too_many_arguments)] // the stages and what they read, one flat list
pub(super) fn run(
    base: &[i16],
    uplift: &[u8],
    hardness: &[u8],
    size: u32,
    radius: i32,
    weights: &[u32],
    threads: usize,
    mode: ErosionMode,
) -> (Vec<i16>, StreamParts) {
    run_with_progress(
        base,
        uplift,
        hardness,
        size,
        radius,
        weights,
        threads,
        mode,
        Share::DEFAULT,
        None,
    )
}

/// [`run`], calling `progress` with the fraction of the erosion's steps done after each step
/// (#417): the client's progress screen while a new map builds.
#[allow(clippy::too_many_arguments)] // the stages and what they read, one flat list
pub(super) fn run_with_progress(
    base: &[i16],
    uplift: &[u8],
    hardness: &[u8],
    size: u32,
    radius: i32,
    weights: &[u32],
    threads: usize,
    mode: ErosionMode,
    share: Share,
    progress: Option<&(dyn Fn(f64) + Send + Sync)>,
) -> (Vec<i16>, StreamParts) {
    run_inner(
        base, uplift, hardness, size, radius, weights, threads, mode, share, progress,
    )
}

/// [`run`] with the rounds of the river trees shared as `share` says (the tests make it small, so
/// that a small map takes the shared path).
#[cfg_attr(not(test), allow(dead_code))]
#[allow(clippy::too_many_arguments)] // the stages and what they read, one flat list
pub(super) fn run_with(
    base: &[i16],
    uplift: &[u8],
    hardness: &[u8],
    size: u32,
    radius: i32,
    weights: &[u32],
    threads: usize,
    mode: ErosionMode,
    share: Share,
) -> (Vec<i16>, StreamParts) {
    run_inner(
        base, uplift, hardness, size, radius, weights, threads, mode, share, None,
    )
}

#[allow(clippy::too_many_arguments)] // the stages and what they read, one flat list
fn run_inner(
    base: &[i16],
    uplift: &[u8],
    hardness: &[u8],
    size: u32,
    radius: i32,
    weights: &[u32],
    threads: usize,
    mode: ErosionMode,
    share: Share,
    progress: Option<&(dyn Fn(f64) + Send + Sync)>,
) -> (Vec<i16>, StreamParts) {
    let mut parts = StreamParts::default();
    let fine = Grid::new(size);
    let count = fine.count();
    let units = routing::area_units(weights);
    let mut h: Vec<i32> = vec![0; count];
    par_fill(&mut h, PIECE, threads, |t| i32::from(base[t]) * FINE);
    let (mut coarse, mut fine_steps) = match mode {
        ErosionMode::Amplify { steps } => (0, steps),
        ErosionMode::CoarseToFine { coarse, fine } | ErosionMode::Tuned { coarse, fine, .. } => {
            (coarse, fine)
        }
    };
    let (kdt, floor) = mode.tuning();
    let factor = COARSE_FACTOR;
    if !(size.is_multiple_of(factor) && size / factor >= 16) {
        // A map too small to have a coarse one (the tests') takes the coarse steps at its own
        // size: the same erosion time.
        (coarse, fine_steps) = (0, coarse + fine_steps);
    }
    let total_steps = (coarse + fine_steps).max(1);
    let mut done_steps = 0usize;
    let report = |done: usize| {
        if let Some(progress) = progress {
            progress(done as f64 / total_steps as f64);
        }
    };
    report(0);
    if coarse > 0 {
        let size_c = size / factor;
        let grid_c = Grid::new(size_c);
        let (mut hc, upc, hardc, unitc) = downsample(&h, uplift, hardness, size, factor, threads);
        let before = hc.clone();
        let mut work = Work::new(hc.len());
        for _ in 0..coarse {
            let setup = Setup {
                grid: grid_c,
                threads,
                share,
                kdt,
                floor,
                diffusion: diffusion_lambda(radius, size_c),
            };
            step_once(&mut hc, &upc, &hardc, &unitc, setup, &mut work, &mut parts);
            done_steps += 1;
            report(done_steps);
        }
        drop(work);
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
    if fine_steps > 0 {
        let mut work = Work::new(count);
        for _ in 0..fine_steps {
            let setup = Setup {
                grid: fine,
                threads,
                share,
                kdt,
                floor,
                diffusion: diffusion_lambda(radius, size),
            };
            step_once(
                &mut h, uplift, hardness, &units, setup, &mut work, &mut parts,
            );
            done_steps += 1;
            report(done_steps);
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
    (out, parts)
}

/// What a step runs on: the grid of the map it steps, the threads, and how its rounds are shared.
#[derive(Clone, Copy)]
struct Setup {
    grid: Grid,
    threads: usize,
    share: Share,
    /// The step's `K dt`, and the floor of uplift on all land in metres ([`ErosionMode::Tuned`]).
    kdt: f64,
    floor: f64,
    /// The `lambda` of the implicit diffusion, in [`DIFFUSION_SCALE`]ths, for the softest
    /// ground and the hardest.
    diffusion: (i64, i64),
}

/// The implicit diffusion's `lambda`, in [`DIFFUSION_SCALE`]ths, for the softest ground and the
/// hardest, for a map of `size` texels a face of a Planet of `radius` Voxels: `D dt / dx^2`,
/// with `dx` the texel's width in metres.
fn diffusion_lambda(radius: i32, size: u32) -> (i64, i64) {
    let chord = f64::from(radius) / brick_store::VOXELS_PER_METRE * std::f64::consts::FRAC_PI_2
        / f64::from(size);
    let lambda = |d: f64| (d * DIFFUSION_SCALE as f64 / (chord * chord) + 0.5) as i64;
    (lambda(DIFFUSION_SOFT_M2), lambda(DIFFUSION_HARD_M2))
}

/// One step: the basins filled, the receivers, the area that drains through each texel, and the
/// implicit solve. The area is summed in rounds from the leaves of the river trees (a texel is in
/// the round after the last of its donors), and the solve goes back through the same rounds, so a
/// texel's receiver is always done before it.
fn step_once(
    h: &mut [i32],
    uplift: &[u8],
    hardness: &[u8],
    units: &[u8],
    setup: Setup,
    work: &mut Work,
    parts: &mut StreamParts,
) {
    let Setup {
        grid,
        threads,
        share,
        kdt,
        floor,
        diffusion: (lambda_soft, lambda_hard),
    } = setup;
    let mut lap = {
        let mut last = Instant::now();
        move || {
            let now = Instant::now();
            let took = now - last;
            last = now;
            took
        }
    };
    let count = h.len();
    let face = units.len();
    routing::fill(h, grid, threads, &work.scratch, &mut work.surface, false);
    parts.fill += lap();
    routing::receivers_scattered(
        &work.surface,
        grid,
        threads,
        &mut work.receiver,
        RECEIVER_SALT,
    );
    parts.receivers += lap();
    let (surface, receiver) = (&work.surface[..], &work.receiver[..]);
    let (area, new, waiting) = (&work.scratch.roots, &work.scratch.levels, &work.waiting);
    let old: &[i32] = h;
    // Each texel's area and the height the solve starts from (the old one and the uplift), the
    // donors it waits for (the neighbours whose receiver it is), and the first round: the land
    // texels that nothing drains into.
    let rise =
        ((UPLIFT_METRES * f64::from(super::ELEVATION_UNITS_PER_METRE)) * f64::from(FINE)) as i32;
    let least = ((floor * f64::from(super::ELEVATION_UNITS_PER_METRE)) * f64::from(FINE)) as i32;
    let firsts: Vec<Vec<u32>> = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        let mut leaves = Vec::new();
        for t in piece * PIECE..((piece + 1) * PIECE).min(count) {
            let here = old[t];
            let start = if here < 0 {
                here
            } else {
                here + (i32::from(uplift[t]) * rise / 255).max(least)
            };
            new[t].store(start, Ordering::Relaxed);
            area[t].store(u32::from(units[t % face]), Ordering::Relaxed);
            if surface[t] < 0 {
                continue;
            }
            let donors = grid
                .neighbours(t)
                .iter()
                .filter(|&&n| n != NONE && receiver[n as usize] == t as u32)
                .count() as u8;
            waiting[t].store(donors, Ordering::Relaxed);
            if donors == 0 {
                leaves.push(t as u32);
            }
        }
        leaves
    });
    {
        let mut order = work.order.write().unwrap_or_else(|e| e.into_inner());
        order.clear();
        for leaves in &firsts {
            order.extend_from_slice(leaves);
        }
    }
    drop(firsts);
    parts.levels += lap();
    // The rounds: each texel adds the area that drains through it to its receiver's, and the
    // texel whose last donor it was is in the next round. The areas are integers, so the sums are
    // the same in any order.
    let bounds = rounds(&work.order, true, count, threads, share, |t, next| {
        let t = t as usize;
        let r = receiver[t];
        if r == NONE || surface[r as usize] < 0 {
            return;
        }
        let mine = area[t].load(Ordering::Relaxed);
        area[r as usize].fetch_add(mine, Ordering::Relaxed);
        if waiting[r as usize].fetch_sub(1, Ordering::AcqRel) == 1 {
            next.push(r);
        }
    });
    parts.area += lap();
    let c = kdt / 4.0;
    rounds_back(&work.order, &bounds, threads, share, |t| {
        let t = t as usize;
        let r = receiver[t];
        if r == NONE {
            return;
        }
        let r = r as usize;
        let up = new[t].load(Ordering::Relaxed);
        let lower = if surface[r] < 0 {
            0
        } else if surface[r] > old[r] {
            // The receiver is under a lake: the water is the base level.
            surface[r]
        } else {
            new[r].load(Ordering::Relaxed)
        };
        if up <= lower {
            return;
        }
        let hard = f64::from(hardness[t]) / 255.0;
        let erodibility = ERODIBILITY_SOFT + (ERODIBILITY_HARD - ERODIBILITY_SOFT) * hard;
        let f = c * erodibility * f64::from(area[t].load(Ordering::Relaxed)).sqrt();
        let solved = (f64::from(up) + f * f64::from(lower)) / (1.0 + f);
        new[t].store((solved + 0.5) as i32, Ordering::Relaxed);
    });
    // Implicit hillslope diffusion joins the stream-power pass: `(I + lambda L) x = b` solved
    // by a fixed number of Jacobi rounds (integer arithmetic, so the same on every thread), the
    // softest ground rounding most and the hard ground staying steep (#417). Sea texels are the
    // base level and stay fixed; the surface buffer is done with, so it is the first diffusion
    // buffer. The solved heights are in `new`.
    let Work {
        surface: diff_a,
        diffused: diff_b,
        ..
    } = work;
    par_chunks(diff_a, PIECE, threads, |from, chunk| {
        for (k, slot) in chunk.iter_mut().enumerate() {
            *slot = new[from + k].load(Ordering::Relaxed);
        }
    });
    for pass in 0..DIFFUSION_ITERATIONS {
        if pass % 2 == 0 {
            diffuse_pass(
                diff_a,
                diff_b,
                new,
                hardness,
                grid,
                threads,
                (lambda_soft, lambda_hard),
            );
        } else {
            diffuse_pass(
                diff_b,
                diff_a,
                new,
                hardness,
                grid,
                threads,
                (lambda_soft, lambda_hard),
            );
        }
    }
    let diffused = if DIFFUSION_ITERATIONS % 2 == 1 {
        &*diff_b
    } else {
        &*diff_a
    };
    par_pieces(count.div_ceil(PIECE), threads, |piece| {
        for t in piece * PIECE..((piece + 1) * PIECE).min(count) {
            new[t].store(diffused[t], Ordering::Relaxed);
        }
    });
    // The heights are the solved ones; how far the land moved is summed in whole numbers.
    let (moved, net, greatest, land, total) = (
        AtomicU64::new(0),
        AtomicI64::new(0),
        AtomicU32::new(0),
        AtomicU64::new(0),
        AtomicU64::new(0),
    );
    par_chunks(h, PIECE, threads, |from, chunk| {
        let (mut sum, mut signed, mut most, mut lands, mut height) = (0u64, 0i64, 0u32, 0u64, 0u64);
        for (k, slot) in chunk.iter_mut().enumerate() {
            let now = new[from + k].load(Ordering::Relaxed);
            if *slot >= 0 {
                let d = now.abs_diff(*slot);
                sum += u64::from(d);
                signed += i64::from(now) - i64::from(*slot);
                most = most.max(d);
                lands += 1;
                height += now.max(0) as u64;
            }
            *slot = now;
        }
        moved.fetch_add(sum, Ordering::Relaxed);
        net.fetch_add(signed, Ordering::Relaxed);
        greatest.fetch_max(most, Ordering::Relaxed);
        land.fetch_add(lands, Ordering::Relaxed);
        total.fetch_add(height, Ordering::Relaxed);
    });
    let metre = f64::from(super::ELEVATION_UNITS_PER_METRE) * f64::from(FINE);
    let lands = land.load(Ordering::Relaxed).max(1) as f64;
    parts.change.push(Change {
        net: net.load(Ordering::Relaxed) as f64 / lands / metre,
        mean: moved.load(Ordering::Relaxed) as f64 / lands / metre,
        greatest: f64::from(greatest.load(Ordering::Relaxed)) / metre,
        height: total.load(Ordering::Relaxed) as f64 / lands / metre,
    });
    parts.solve += lap();
}

/// One Jacobi pass of the implicit hillslope diffusion: `dst[t] = (b[t] + lambda * sum of
/// neighbours of src[t]) / (1 + lambda * n)` in thousandths, with `lambda` from the hardness and
/// sea texels (negative heights) fixed.
fn diffuse_pass(
    src: &[i32],
    dst: &mut [i32],
    solved: &[std::sync::atomic::AtomicI32],
    hardness: &[u8],
    grid: Grid,
    threads: usize,
    (lambda_soft, lambda_hard): (i64, i64),
) {
    par_chunks(dst, PIECE, threads, |from, chunk| {
        for (k, slot) in chunk.iter_mut().enumerate() {
            let t = from + k;
            let here = src[t];
            let base = i64::from(solved[t].load(Ordering::Relaxed));
            // The sea is the solve's sea (the base below zero), not whatever a pass has made of
            // a shore texel: a land texel that a pass averages under zero stays land.
            if base < 0 {
                *slot = here;
                continue;
            }
            let lambda = lambda_hard
                + (lambda_soft - lambda_hard) * i64::from(255 - i32::from(hardness[t])) / 255;
            let mut sum = 0i64;
            let mut n = 0i64;
            for neighbour in grid.neighbours(t) {
                if neighbour != NONE {
                    sum += i64::from(src[neighbour as usize]);
                    n += 1;
                }
            }
            let value =
                (DIFFUSION_SCALE * base + lambda * sum) / (DIFFUSION_SCALE + lambda * n.max(1));
            *slot = value as i32;
        }
    });
}

/// The map a `factor`th of the size: the mean height of each block of texels, the greatest uplift,
/// the mean hardness and the area of the blocks (a block is `factor * factor` of the texels).
fn downsample(
    h: &[i32],
    uplift: &[u8],
    hardness: &[u8],
    size: u32,
    factor: u32,
    threads: usize,
) -> (Vec<i32>, Vec<u8>, Vec<u8>, Vec<u8>) {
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
    let mut hard = vec![0u8; count_c];
    par_fill(&mut hard, PIECE, threads, |index| {
        let (face, corner) = block(index);
        let sum: u32 = (0..f * f)
            .map(|q| u32::from(hardness[face * s * s + corner + (q / f) * s + q % f]))
            .sum();
        ((sum + (f * f / 2) as u32) / (f * f) as u32).min(255) as u8
    });
    // A coarse texel is one texel of its own map: the same 16/16 of an average texel, whatever
    // its area on the cube (the area is counted in the map's own texels, so a river is as wide to
    // it). The coarse steps leave out the cube's texel-area variation that the fine steps keep: a
    // texel of the coarse map near a face's corner drains as much as one at its middle.
    (height, up, hard, vec![16u8; sc * sc])
}

/// `delta` of a map of `size_c` texels a face, smoothly interpolated to `size` texels a face: a
/// Mitchell-Netravali cubic (B = C = 1/3) over the coarse texels' centres, over the faces' edges.
/// Not bilinear (#419): that draws a coarse channel that runs diagonally as a string of pits with
/// a ridge between each two, and the fine steps then cut every ridge on the same diagonal, a
/// straight ruled gully. Nor the two ends of the cubics' family: a B-spline smooths the small
/// lakes' basins away (a quadratic one lost a sixth of the lakes), and Catmull-Rom overshoots and
/// makes a seventh more of them than there were.
fn upsample(delta: &[i32], size_c: u32, size: u32, factor: u32, threads: usize) -> Vec<i32> {
    let count = 6 * (size as usize).pow(2);
    let mut out = vec![0i32; count];
    let width = size as usize;
    let f = i64::from(factor);
    // The coarse coordinate of fine texel `k` is (2k + 1 - factor) / (2 factor): its floor and,
    // from the remainder, the weights of the texel before that one, itself and the two after it.
    let split = |k: usize| -> (i32, [f64; 4]) {
        let num = 2 * k as i64 + 1 - f;
        let i0 = num.div_euclid(2 * f);
        let t = (num - i0 * 2 * f) as f64 / (2 * f) as f64;
        // The kernel at `x` coarse texels, under 1 and from 1 to 2.
        let near = |x: f64| (x * x * (7.0 * x - 12.0) + 16.0 / 3.0) / 6.0;
        let far = |x: f64| (x * (x * (12.0 - 7.0 / 3.0 * x) - 20.0) + 32.0 / 3.0) / 6.0;
        (
            i0 as i32,
            [far(1.0 + t), near(t), near(1.0 - t), far(2.0 - t)],
        )
    };
    let last = size_c as i32 - 1;
    let read = |face: usize, i: i32, j: i32| -> f64 {
        // Two texels past an edge reads as one: its weight is under a tenth.
        let (i, j) = (i.clamp(-1, last + 1), j.clamp(-1, last + 1));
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
            let ((ci, wi), (cj, wj)) = (split(rest % width), split(rest / width));
            let mut v = 0.0;
            for (dj, wj) in (-1..=2).zip(wj) {
                for (di, wi) in (-1..=2).zip(wi) {
                    v += wi * wj * read(face, ci + di, cj + dj);
                }
            }
            *slot = v.round() as i32;
        }
    });
    out
}

#[cfg(test)]
mod key_tests {
    use super::*;

    /// A tuned mode's key tells its values apart, a zero among them (`{kdt 15, floor 0}` and
    /// `{kdt 0, floor 15}` are two maps), and the default's key is the one it always was.
    #[test]
    fn a_tuned_mode_has_a_key_for_each_of_its_values_zero_or_not() {
        let tuned = |kdt_milli, floor_mm| ErosionMode::Tuned {
            coarse: 17,
            fine: 3,
            kdt_milli,
            floor_mm,
        };
        let keys = [
            key_of(tuned(15, 0)),
            key_of(tuned(0, 15)),
            key_of(tuned(0, 0)),
            key_of(tuned(15, 15)),
            key_of(tuned(30, 0)),
            key_of(ErosionMode::DEFAULT),
        ];
        for (i, a) in keys.iter().enumerate() {
            for b in &keys[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_eq!(key_of(ErosionMode::DEFAULT), key());
    }
}
