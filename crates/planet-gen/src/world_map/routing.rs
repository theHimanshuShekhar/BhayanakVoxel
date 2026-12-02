//! Lakes and routing on the world map (#291, `docs/terrain.md` "World-map stages" 7 and 8).
//!
//! **The fill.** Every closed basin fills to its spill height. The land is cut into basins by the
//! steepest way down of each texel (a texel's order among equal heights is its index, so every
//! texel has a way down but the lowest of its basin: the pit). The pits are found per piece of
//! texels, and what joins them is a *graph of basins* (Cordonnier, Bovy & Braun 2019): the lowest
//! pass between each two adjacent basins is an edge, the sea is a basin, and a minimum spanning
//! tree of the graph rooted at the sea says where each basin spills. A basin's water level is the
//! highest pass on its way to the sea, so a lake that another lake spills into rises with it. The
//! tree has a node a pit, a few hundred thousand at the full size, and it is built by one thread
//! (the heights are integers and the ties are broken by texel index, so it is the same tree on
//! any number of threads); everything that visits a texel runs on all of them. It is not one
//! priority flood over the cube (`docs/terrain.md`, "Decided with the owner" 6).
//!
//! **The receivers.** Each texel drains to its steepest lower neighbour of the filled surface. The
//! texels of a lake have none, and drain across it toward the texels that do, breadth first, so a
//! lake's flow reaches its outlet.
//!
//! **MFD** (Holmgren). The area that drains through a texel is split among *all* its lower
//! neighbours, by their slope to the fourth power (two products), in whole numbers so that the sum
//! is exact in any order. The rounds go from the texels nothing drains into, as `world_map`'s
//! drainage did (#264), and a texel is worked out from donors that have all finished.

use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

use machine::{par_fill, par_fold, par_pieces};

use super::PIECE;
use super::grid::{Grid, NONE, SLOPE_WEIGHT, SLOT_OFFSET};

/// The texel that is the sea, as the root of a basin.
const SEA: u32 = u32::MAX;
/// The way down of a texel that has none (a pit) or is sea.
const NO_WAY: u8 = 255;
/// A land texel that has no lower neighbour yet, while the receivers are made.
const FLAT: u32 = u32::MAX - 1;

/// Texels of a piece of a round: the round is cut in pieces of this many, a fixed size, and the
/// next free thread takes the next piece. Small, since a round of the levels of a river system is
/// a few thousand texels, and thousands of them are in the build.
const ROUND_PIECE: usize = 2048;

/// Texels of a round below which the round is not shared among threads.
pub(super) const SHARED_FROM: usize = 4 * ROUND_PIECE;

/// A `Receiver` of 255 is no receiver: the texel is the sea, or a sink with no way out.
pub const NO_RECEIVER: u8 = 255;
/// A texel's [`lake`](super::Texel::lake) that is no lake.
pub const NO_LAKE: i16 = i16::MIN;

/// The filled surface, and the basins that made it.
pub(super) struct Filled {
    /// The height of the water or the ground, whichever is higher, of every texel.
    pub surface: Vec<i32>,
    /// What the basin graph found, if it was asked for.
    pub basins: Option<Basins>,
}

/// The basins of a fill.
pub(super) struct Basins {
    /// The basin of each texel, 0 for the sea (and the texels that drain into it).
    pub id: Vec<u32>,
    /// The height of the pit of each basin; the sea's is the lowest height of all.
    pub pit_height: Vec<i32>,
    /// The height the water of each basin rises to.
    pub level: Vec<i32>,
    /// Where each basin spills into (0 is the sea; a root has itself).
    pub parent: Vec<u32>,
}

/// Runs `f` on every texel of `nodes`, in pieces on all the threads when there are many of them
/// and on this one when there are few (the last stretch of a river is a round of a texel for
/// thousands of rounds, and a thread is not spawned for it).
pub(super) fn each(nodes: &[u32], threads: usize, f: impl Fn(u32) + Sync) {
    if nodes.len() < SHARED_FROM || threads == 1 {
        nodes.iter().for_each(|&t| f(t));
    } else {
        par_pieces(nodes.len().div_ceil(ROUND_PIECE), threads, |n| {
            nodes[n * ROUND_PIECE..((n + 1) * ROUND_PIECE).min(nodes.len())]
                .iter()
                .for_each(|&t| f(t));
        });
    }
}

/// The nodes that `f` makes of each of `nodes`, in the order of `nodes` and of what `f` pushes.
pub(super) fn expand(
    nodes: &[u32],
    threads: usize,
    f: impl Fn(u32, &mut Vec<u32>) + Sync,
) -> Vec<u32> {
    if nodes.len() < SHARED_FROM || threads == 1 {
        let mut next = Vec::new();
        nodes.iter().for_each(|&t| f(t, &mut next));
        next
    } else {
        par_pieces(nodes.len().div_ceil(ROUND_PIECE), threads, |n| {
            let mut next = Vec::new();
            for &t in &nodes[n * ROUND_PIECE..((n + 1) * ROUND_PIECE).min(nodes.len())] {
                f(t, &mut next);
            }
            next
        })
        .into_iter()
        .flatten()
        .collect()
    }
}

/// The steepest way down from `index` among the neighbours that are lower in the order of
/// (height, index), as a slot, or [`NO_WAY`].
#[inline]
fn way_down(h: &[i32], around: &[u32; 8], index: usize) -> u8 {
    let here = h[index];
    let mut best = (-1i64, NO_WAY);
    for (slot, &n) in around.iter().enumerate() {
        if n == NONE {
            continue;
        }
        let there = h[n as usize];
        if there < here || (there == here && (n as usize) < index) {
            let score = i64::from(here - there) * SLOPE_WEIGHT[slot];
            if score > best.0 {
                best = (score, slot as u8);
            }
        }
    }
    best.1
}

/// One pass between two basins: the keys are the pits' texels (`SEA` for the sea), lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Pass {
    height: i32,
    lo: u32,
    hi: u32,
    a: u32,
    b: u32,
}

/// Fills the basins of heights `h` (the sea is below 0) and returns the filled surface.
/// `want_basins` also keeps the basin of every texel and what the graph found of each.
pub(super) fn fill(h: &[i32], grid: Grid, threads: usize, want_basins: bool) -> Filled {
    let count = h.len();
    // 1. The way down of each texel, and its basin by following the ways to a pit.
    let root: Vec<AtomicU32> = {
        let mut root = vec![0u32; count];
        par_fill(&mut root, PIECE, threads, |index| {
            if h[index] < 0 {
                return SEA;
            }
            let around = grid.neighbours(index);
            match way_down(h, &around, index) {
                NO_WAY => index as u32,
                slot => {
                    let n = around[slot as usize];
                    if h[n as usize] < 0 { SEA } else { n }
                }
            }
        });
        root.into_iter().map(AtomicU32::new).collect()
    };
    // Pointer jumping: a texel's root becomes its root's root until nothing changes. The roots
    // are the same whatever the order, so is the result.
    loop {
        let changed: Vec<bool> = par_pieces(count.div_ceil(PIECE), threads, |piece| {
            let mut changed = false;
            for index in piece * PIECE..((piece + 1) * PIECE).min(count) {
                let r = root[index].load(Ordering::Relaxed);
                if r == SEA || r as usize == index {
                    continue;
                }
                let rr = root[r as usize].load(Ordering::Relaxed);
                if rr != r {
                    root[index].store(rr, Ordering::Relaxed);
                    changed = true;
                }
            }
            changed
        });
        if !changed.contains(&true) {
            break;
        }
    }
    // 2. The pits (in order of their texels), per piece.
    let pits: Vec<u32> = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        (piece * PIECE..((piece + 1) * PIECE).min(count))
            .filter(|&index| root[index].load(Ordering::Relaxed) as usize == index)
            .map(|index| index as u32)
            .collect::<Vec<u32>>()
    })
    .into_iter()
    .flatten()
    .collect();
    let id_of = |key: u32| -> u32 {
        if key == SEA {
            0
        } else {
            1 + pits.binary_search(&key).expect("a root is a pit") as u32
        }
    };
    let basins = pits.len() + 1;
    // 3. The passes between adjacent basins: the lowest of each pair, found per piece.
    let mut passes: Vec<Pass> = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        let mut found = Vec::new();
        for index in piece * PIECE..((piece + 1) * PIECE).min(count) {
            let mine = root[index].load(Ordering::Relaxed);
            let around = grid.neighbours(index);
            for &n in &around {
                if n == NONE || (n as usize) < index {
                    continue;
                }
                let theirs = root[n as usize].load(Ordering::Relaxed);
                if theirs == mine {
                    continue;
                }
                let (lo, hi) = if mine < theirs {
                    (mine, theirs)
                } else {
                    (theirs, mine)
                };
                let height = h[index].max(h[n as usize]);
                found.push(Pass {
                    height,
                    lo,
                    hi,
                    a: index as u32,
                    b: n,
                });
            }
        }
        // The lowest pass of each pair in this piece.
        found.sort_unstable_by_key(|p| (p.lo, p.hi, p.height, p.a, p.b));
        found.dedup_by_key(|p| (p.lo, p.hi));
        found
    })
    .into_iter()
    .flatten()
    .collect();
    passes.sort_unstable_by_key(|p| (p.lo, p.hi, p.height, p.a, p.b));
    passes.dedup_by_key(|p| (p.lo, p.hi));
    passes.sort_unstable();
    // 4. The minimum spanning tree (Kruskal; ties by the pits' texels), then the tree from the sea.
    let mut union: Vec<u32> = (0..basins as u32).collect();
    fn find(union: &mut [u32], mut x: u32) -> u32 {
        while union[x as usize] != x {
            union[x as usize] = union[union[x as usize] as usize];
            x = union[x as usize];
        }
        x
    }
    let mut tree: Vec<(u32, u32, i32)> = Vec::new();
    for p in &passes {
        let (a, b) = (id_of(p.lo), id_of(p.hi));
        let (ra, rb) = (find(&mut union, a), find(&mut union, b));
        if ra != rb {
            union[ra as usize] = rb;
            tree.push((a, b, p.height));
        }
    }
    drop(passes);
    let pit_height: Vec<i32> = std::iter::once(i32::MIN)
        .chain(pits.iter().map(|&t| h[t as usize]))
        .collect();
    let mut degree = vec![0usize; basins + 1];
    for &(a, b, _) in &tree {
        degree[a as usize + 1] += 1;
        degree[b as usize + 1] += 1;
    }
    for k in 0..basins {
        degree[k + 1] += degree[k];
    }
    let mut at = degree.clone();
    let mut adjacent = vec![(0u32, 0i32); 2 * tree.len()];
    for &(a, b, w) in &tree {
        adjacent[at[a as usize]] = (b, w);
        at[a as usize] += 1;
        adjacent[at[b as usize]] = (a, w);
        at[b as usize] += 1;
    }
    let mut parent: Vec<u32> = (0..basins as u32).collect();
    let mut level = vec![i32::MIN; basins];
    let mut seen = vec![false; basins];
    // The roots: the sea, then the lowest pit of each part that the sea does not reach (a map with
    // no sea, or an island of land that is closed: it keeps its pit's height).
    let mut order: Vec<u32> = Vec::with_capacity(basins);
    let mut visit = |root: u32, order: &mut Vec<u32>, seen: &mut [bool], level: &mut [i32]| {
        if seen[root as usize] {
            return;
        }
        seen[root as usize] = true;
        level[root as usize] = if root == 0 {
            i32::MIN
        } else {
            pit_height[root as usize]
        };
        let start = order.len();
        order.push(root);
        let mut k = start;
        while k < order.len() {
            let b = order[k] as usize;
            k += 1;
            for &(c, w) in &adjacent[degree[b]..degree[b + 1]] {
                if !seen[c as usize] {
                    seen[c as usize] = true;
                    parent[c as usize] = b as u32;
                    level[c as usize] = w.max(level[b]);
                    order.push(c);
                }
            }
        }
    };
    visit(0, &mut order, &mut seen, &mut level);
    for b in 1..basins as u32 {
        visit(b, &mut order, &mut seen, &mut level);
    }
    // 5. The surface: the ground, or the water of its basin if that is higher.
    let mut at_root = vec![i32::MIN; count];
    for (b, &pit) in pits.iter().enumerate() {
        at_root[pit as usize] = level[b + 1];
    }
    let mut surface = vec![0i32; count];
    par_fill(&mut surface, PIECE, threads, |index| {
        let r = root[index].load(Ordering::Relaxed);
        if r == SEA {
            h[index]
        } else {
            h[index].max(at_root[r as usize])
        }
    });
    let basins = want_basins.then(|| {
        for (b, &pit) in pits.iter().enumerate() {
            at_root[pit as usize] = (b + 1) as u32 as i32;
        }
        let mut id = vec![0u32; count];
        par_fill(&mut id, PIECE, threads, |index| {
            let r = root[index].load(Ordering::Relaxed);
            if r == SEA {
                0
            } else {
                at_root[r as usize] as u32
            }
        });
        Basins {
            id,
            pit_height,
            level,
            parent,
        }
    });
    Filled { surface, basins }
}

/// The receiver of every land texel on the filled `surface`: its steepest lower neighbour, or the
/// way across the lake it is in; [`NONE`] on the sea and for a sink with no way out.
pub(super) fn receivers(surface: &[i32], grid: Grid, threads: usize) -> Vec<u32> {
    let count = surface.len();
    let mut receiver = vec![NONE; count];
    par_fill(&mut receiver, PIECE, threads, |index| {
        let here = surface[index];
        if here < 0 {
            return NONE;
        }
        let around = grid.neighbours(index);
        let mut best = (0i64, NONE);
        for (slot, &n) in around.iter().enumerate() {
            if n == NONE {
                continue;
            }
            let drop = i64::from(here - surface[n as usize]);
            if drop > 0 && drop * SLOPE_WEIGHT[slot] > best.0 {
                best = (drop * SLOPE_WEIGHT[slot], n);
            }
        }
        if best.1 == NONE { FLAT } else { best.1 }
    });
    // The flat texels (a lake's, or a plateau's) drain toward the texels of their flat that have a
    // way down, breadth first: a round is the texels one step further from them.
    let flat: Vec<u32> = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        (piece * PIECE..((piece + 1) * PIECE).min(count))
            .filter(|&index| receiver[index] == FLAT)
            .map(|index| index as u32)
            .collect::<Vec<u32>>()
    })
    .into_iter()
    .flatten()
    .collect();
    if flat.is_empty() {
        return receiver;
    }
    // The next round of flat texels from `done`: those beside a texel of it at the same height,
    // each with the first of them (in slot order) as its receiver.
    let mut round: Vec<(u32, u32)> = Vec::new();
    for &t in &flat {
        let around = grid.neighbours(t as usize);
        let first = around.iter().find(|&&n| {
            n != NONE
                && surface[n as usize] == surface[t as usize]
                && receiver[n as usize] != FLAT
                && receiver[n as usize] != NONE
        });
        if let Some(&n) = first {
            round.push((t, n));
        }
    }
    let mut unresolved = flat.len();
    while !round.is_empty() {
        for &(t, n) in &round {
            receiver[t as usize] = n;
        }
        unresolved -= round.len();
        let mut next: Vec<u32> = Vec::new();
        for &(t, _) in &round {
            for &n in &grid.neighbours(t as usize) {
                if n != NONE
                    && receiver[n as usize] == FLAT
                    && surface[n as usize] == surface[t as usize]
                {
                    next.push(n);
                }
            }
        }
        next.sort_unstable();
        next.dedup();
        // Each takes its first neighbour that was resolved in the round before (all of them are
        // resolved, and those of this round are not yet written).
        round = next
            .into_iter()
            .map(|t| {
                let n = grid
                    .neighbours(t as usize)
                    .into_iter()
                    .find(|&n| {
                        n != NONE
                            && surface[n as usize] == surface[t as usize]
                            && receiver[n as usize] != FLAT
                            && receiver[n as usize] != NONE
                    })
                    .expect("a texel of the next round is beside one of this");
                (t, n)
            })
            .collect();
    }
    if unresolved > 0 {
        // A flat with no way out of it (a land that no sea reaches): its texels are sinks.
        for r in receiver.iter_mut().filter(|r| **r == FLAT) {
            *r = NONE;
        }
    }
    receiver
}

/// The quantised direction of `(x, y)`: its pseudo-angle (no trigonometry, so the same on every
/// machine) in 256 steps, `0` when there is no flow.
pub(super) fn quantise_direction(x: f64, y: f64) -> u8 {
    let (ax, ay) = (x.abs(), y.abs());
    let total = ax + ay;
    if total <= 0.0 {
        return 0;
    }
    // 0 to 4 round the circle, from +i through +j, -i and -j.
    let p = if y >= 0.0 {
        if x >= 0.0 {
            ay / total
        } else {
            1.0 + ax / total
        }
    } else if x < 0.0 {
        2.0 + ay / total
    } else {
        3.0 + ax / total
    };
    ((p * 64.0 + 0.5) as u32 & 255).max(1) as u8
}

/// What the routing makes of the map's heights, per texel.
pub struct Routed {
    /// The slot (0 to 7, see `grid::Grid::neighbours`) of the dominant receiver, or
    /// [`NO_RECEIVER`].
    pub receiver: Vec<u8>,
    /// The mean direction the water leaves in, quantised (see [`quantise_direction`]).
    pub flow: Vec<u8>,
    /// 16 times the log base 2 of the texels that drain through the texel, 0 where fewer than 2
    /// and on the sea.
    pub drainage: Vec<u8>,
    /// The level of the lake the texel is under, or [`NO_LAKE`].
    pub lake: Vec<i16>,
    pub stats: Stats,
    /// How long the lakes (the basin graph and the fill) took, and the receivers and area.
    pub lakes: std::time::Duration,
    pub drainage_took: std::time::Duration,
}

/// Counts of what the routing found, for the PR and the tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Basins with a pit, the sea's not counted.
    pub basins: usize,
    /// Lakes: bodies of water (a lake that another spills into and rises with is one body).
    pub lakes: usize,
    /// Texels under a lake.
    pub lake_texels: usize,
    /// Land texels with no way out (zero when a sea is reached).
    pub sinks: usize,
    /// A hash of the drainage area of every texel, in 1/16 of a texel and not the log byte of
    /// [`Routed::drainage`]: the integers the areas add up to, which the threads must agree on
    /// to the unit.
    pub area_hash: u64,
}

/// The lake depth, in storage units, below which a basin is a puddle: 1 m.
pub(super) const LAKE_DEPTH: i32 = super::units(1.0);
/// The texels that a basin's water covers, more than which it is a lake.
pub(super) const LAKE_TEXELS: u32 = 6;

/// How much area (in 1/16 of an average texel) a texel has, from the weights of `area_weights`.
pub(super) fn area_units(weights: &[u32]) -> Vec<u8> {
    let sum: u64 = weights.iter().map(|&w| u64::from(w)).sum();
    let mean = (sum / weights.len() as u64).max(1);
    weights
        .iter()
        .map(|&w| ((u64::from(w) * 16 + mean / 2) / mean).clamp(1, 255) as u8)
        .collect()
}

/// The shares of 65536 that a texel's drainage splits into among its lower neighbours: by slope to
/// the fourth power (Holmgren), the rest of the rounding to the steepest. `None` if it has none.
#[inline]
fn shares(surface: &[i32], around: &[u32; 8], here: i32) -> Option<[u32; 8]> {
    let mut weight = [0.0f64; 8];
    let (mut total, mut best) = (0.0f64, (0.0f64, 8usize));
    for (slot, &n) in around.iter().enumerate() {
        if n == NONE {
            continue;
        }
        let drop = here - surface[n as usize];
        if drop <= 0 {
            continue;
        }
        let s = f64::from(drop) * (SLOPE_WEIGHT[slot] as f64 / 1000.0);
        let s2 = s * s;
        let w = s2 * s2;
        weight[slot] = w;
        total += w;
        if w > best.0 {
            best = (w, slot);
        }
    }
    if best.1 == 8 {
        return None;
    }
    let mut out = [0u32; 8];
    let mut given = 0u32;
    for slot in 0..8 {
        if weight[slot] > 0.0 {
            out[slot] = (weight[slot] / total * 65536.0) as u32;
            given += out[slot];
        }
    }
    out[best.1] += 65536 - given;
    Some(out)
}

/// The routing of the final heights `elevation` (storage units): the lakes, the receivers and the
/// MFD drainage.
pub fn route(elevation: &[i16], size: u32, weights: &[u32], threads: usize) -> Routed {
    let started = std::time::Instant::now();
    let grid = Grid::new(size);
    let count = grid.count();
    let h: Vec<i32> = elevation.iter().map(|&e| i32::from(e)).collect();
    let Filled { surface, basins } = fill(&h, grid, threads, true);
    let basins = basins.expect("asked for");
    let lakes_took = started.elapsed();
    let started = std::time::Instant::now();
    let face = weights.len();
    let units = area_units(weights);
    let forest = receivers(&surface, grid, threads);

    // The drainage, in 1/16 texel units, by rounds from the texels nothing drains into.
    // Donors of `t` are the neighbours higher than it (they split their water among all lower
    // neighbours) and the flat texels whose way across their flat is `t`.
    let drains_into = |n: usize, t: usize| -> bool {
        surface[n] > surface[t] || (forest[n] == t as u32 && surface[n] == surface[t])
    };
    let mut waiting = vec![0u8; count];
    par_fill(&mut waiting, PIECE, threads, |index| {
        if surface[index] < 0 {
            return 0;
        }
        grid.neighbours(index)
            .iter()
            .filter(|&&n| n != NONE && surface[n as usize] >= 0 && drains_into(n as usize, index))
            .count() as u8
    });
    let waiting: Vec<AtomicU8> = waiting.into_iter().map(AtomicU8::new).collect();
    let area: Vec<AtomicU32> = (0..count)
        .map(|index| AtomicU32::new(u32::from(units[index % face])))
        .collect();
    let mut round: Vec<u32> = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        (piece * PIECE..((piece + 1) * PIECE).min(count))
            .filter(|&index| surface[index] >= 0 && waiting[index].load(Ordering::Relaxed) == 0)
            .map(|index| index as u32)
            .collect::<Vec<u32>>()
    })
    .into_iter()
    .flatten()
    .collect();
    let push = |t: u32, next: &mut Vec<u32>| {
        let t = t as usize;
        let mine = area[t].load(Ordering::Relaxed);
        let around = grid.neighbours(t);
        let mut give = |n: u32, share: u32| {
            if surface[n as usize] < 0 {
                return;
            }
            let part = ((u64::from(mine) * u64::from(share)) >> 16) as u32;
            area[n as usize].fetch_add(part, Ordering::Relaxed);
            if waiting[n as usize].fetch_sub(1, Ordering::AcqRel) == 1 {
                next.push(n);
            }
        };
        match shares(&surface, &around, surface[t]) {
            Some(parts) => {
                // Every lower neighbour is waiting for this texel, even if its share rounds to
                // nothing; the ones in the sea give nothing and are not waited for.
                for (slot, &n) in around.iter().enumerate() {
                    if n != NONE && surface[n as usize] < surface[t] {
                        give(n, parts[slot]);
                    }
                }
            }
            None => {
                let r = forest[t];
                if r != NONE {
                    give(r, 65536);
                }
            }
        }
    };
    while !round.is_empty() {
        round = expand(&round, threads, |t, next| push(t, next));
    }

    let mut drainage = vec![0u8; count];
    par_fill(&mut drainage, PIECE, threads, |index| {
        if surface[index] < 0 {
            return 0;
        }
        let a = area[index].load(Ordering::Relaxed);
        // `a` is in 1/16 of a texel: 16 log2(texels) = 16 log2(a) - 64.
        if a < 32 {
            return 0;
        }
        let shift = a.leading_zeros();
        let whole = 31 - shift;
        let part = ((a << shift) >> 27) & 15;
        ((whole * 16 + part).saturating_sub(64)).min(255) as u8
    });

    // The dominant receiver and the mean direction.
    let mut receiver = vec![NO_RECEIVER; count];
    let mut flow = vec![0u8; count];
    {
        let mut both = vec![(NO_RECEIVER, 0u8); count];
        par_fill(&mut both, PIECE, threads, |index| {
            if surface[index] < 0 {
                return (NO_RECEIVER, 0);
            }
            let around = grid.neighbours(index);
            let slot_of = |r: u32| {
                around
                    .iter()
                    .position(|&n| n == r)
                    .map_or(NO_RECEIVER, |s| s as u8)
            };
            let (mut x, mut y) = (0.0f64, 0.0f64);
            match shares(&surface, &around, surface[index]) {
                Some(parts) => {
                    for (slot, &part) in parts.iter().enumerate() {
                        if part > 0 {
                            let w = f64::from(part) / 65536.0;
                            x += w * SLOT_OFFSET[slot].0;
                            y += w * SLOT_OFFSET[slot].1;
                        }
                    }
                }
                None => {
                    let slot = slot_of(forest[index]);
                    if slot != NO_RECEIVER {
                        x = SLOT_OFFSET[slot as usize].0;
                        y = SLOT_OFFSET[slot as usize].1;
                    }
                }
            }
            let dominant = if forest[index] == NONE {
                NO_RECEIVER
            } else {
                slot_of(forest[index])
            };
            (dominant, quantise_direction(x, y))
        });
        for (index, (r, f)) in both.into_iter().enumerate() {
            receiver[index] = r;
            flow[index] = f;
        }
    }

    // The lakes: the basins deep enough and covering enough texels.
    let n_basins = basins.pit_height.len();
    let covered = par_fold(
        count.div_ceil(PIECE),
        threads,
        || vec![0u32; n_basins],
        |acc, piece| {
            for index in piece * PIECE..((piece + 1) * PIECE).min(count) {
                if surface[index] > h[index] {
                    acc[basins.id[index] as usize] += 1;
                }
            }
        },
    );
    let mut cover = vec![0u32; n_basins];
    for part in &covered {
        for (c, p) in cover.iter_mut().zip(part) {
            *c += p;
        }
    }
    // A body of water is the basins that rise to one level together (a basin whose water is as
    // high as the one it spills into is flooded by it): it is a lake if it covers more than a few
    // texels and is deep somewhere, whichever of its basins the texel is in.
    let mut body = vec![u32::MAX; n_basins];
    for b in 0..n_basins {
        let mut path = Vec::new();
        let mut c = b;
        let root = loop {
            if body[c] != u32::MAX {
                break body[c];
            }
            let p = basins.parent[c] as usize;
            if p == c || basins.level[c] != basins.level[p] {
                body[c] = c as u32;
                break c as u32;
            }
            path.push(c);
            c = p;
        };
        for q in path {
            body[q] = root;
        }
    }
    let mut body_cover = vec![0u64; n_basins];
    let mut body_depth = vec![i32::MIN; n_basins];
    for b in 1..n_basins {
        let r = body[b] as usize;
        body_cover[r] += u64::from(cover[b]);
        body_depth[r] = body_depth[r].max(basins.level[b].saturating_sub(basins.pit_height[b]));
    }
    let body_is_lake: Vec<bool> = (0..n_basins)
        .map(|b| {
            b > 0
                && body[b] as usize == b
                && body_cover[b] > u64::from(LAKE_TEXELS)
                && basins.level[b] != i32::MIN
                && body_depth[b] >= LAKE_DEPTH
        })
        .collect();
    let is_lake: Vec<bool> = (0..n_basins)
        .map(|b| b > 0 && body_is_lake[body[b] as usize])
        .collect();
    let mut lake = vec![NO_LAKE; count];
    par_fill(&mut lake, PIECE, threads, |index| {
        let b = basins.id[index] as usize;
        if is_lake[b] && surface[index] > h[index] {
            surface[index] as i16
        } else {
            NO_LAKE
        }
    });
    let bodies = body_is_lake.iter().filter(|&&l| l).count();
    let lake_texels = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        lake[piece * PIECE..((piece + 1) * PIECE).min(count)]
            .iter()
            .filter(|&&l| l != NO_LAKE)
            .count()
    })
    .into_iter()
    .sum();
    let sinks = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        (piece * PIECE..((piece + 1) * PIECE).min(count))
            .filter(|&i| surface[i] >= 0 && forest[i] == NONE)
            .count()
    })
    .into_iter()
    .sum();
    // The hash of the areas: a hash of each piece, combined in the order of the pieces.
    let area_hash = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for a in &area[piece * PIECE..((piece + 1) * PIECE).min(count)] {
            hash =
                (hash ^ u64::from(a.load(Ordering::Relaxed))).wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    })
    .into_iter()
    .fold(0x6a09_e667_f3bc_c908u64, |all, piece| {
        (all ^ piece)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .rotate_left(29)
    });
    Routed {
        receiver,
        flow,
        drainage,
        lake,
        stats: Stats {
            basins: n_basins - 1,
            lakes: bodies,
            lake_texels,
            sinks,
            area_hash,
        },
        lakes: lakes_took,
        drainage_took: started.elapsed(),
    }
}
