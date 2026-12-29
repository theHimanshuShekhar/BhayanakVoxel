//! Tall falls (#370): where the ground drops steeply from a river's texel to its receiver, the
//! drainage routing gives one river for each line of texels down the face, side by side a texel
//! apart and joining on the diagonal, a net of threads. Here each of them goes sideways into the
//! lowest of those beside it, so one stream runs down the fall; and a steep stretch that nothing
//! runs into (a river's head on a cliff) is not drawn. The routes are derived from the map, not
//! stored and not hashed.

use std::collections::{BTreeMap, BTreeSet};

use brick_store::{FallFoot, MIST_FALL_DROP_M, great_fall_foot};

use super::{Edge, JITTER, Near, PARTS, chord, jitter_of, norm};

use brick_store::VOXELS_PER_METRE as VPM;

use crate::world_map::{NO_LAKE, NO_RECEIVER, WarpCache, WorldMap};

/// The fall of the ground from a river's texel to its receiver, in metres a metre between their
/// middles, above which the reach is steep: two or more steep reaches one after another are a
/// tall fall. (A single one is a ledge's fall, as it was.)
const FALL_SLOPE: f64 = 0.6;
/// The same for a cliff, where a river that nothing runs into is not drawn.
const CLIFF_SLOPE: f64 = 0.9;
/// A river one reach long that nothing runs into is not drawn where the ground falls faster than
/// this along it, in metres a metre: a strip of water from nothing on a hillside.
pub(super) const LONE_SLOPE: f64 = 0.15;
/// How many texels sideways a river on a fall goes to reach a lower one.
const JOIN_STEPS: usize = 4;
/// No texel: the river of this texel is not drawn.
const UNDRAWN: u32 = u32::MAX;
/// The words of the river bits that a thread takes at a time.
const PIECE: usize = 1024;
/// The offsets of the eight neighbours, in the order of [`WorldMap::neighbour8`].
const OFFSETS: [(i32, i32); 8] = [
    (-1, 0),
    (1, 0),
    (0, -1),
    (0, 1),
    (-1, -1),
    (1, -1),
    (-1, 1),
    (1, 1),
];

/// Every river's texel in piece `piece` of the river bits, in order.
fn each(river: &[u64], piece: usize, f: &mut dyn FnMut(u32)) {
    let words = river.iter().enumerate().skip(piece * PIECE).take(PIECE);
    for (word, &bits) in words {
        let mut bits = bits;
        while bits != 0 {
            f((word * 64) as u32 + bits.trailing_zeros());
            bits &= bits - 1;
        }
    }
}

/// Where the rivers go that do not go to their texel's receiver. Looked up by texel only: the
/// maps' own order reaches no output.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FallRoutes {
    /// Texel to texel ([`WorldMap::index_of`]), or [`UNDRAWN`].
    to: BTreeMap<u32, u32>,
    /// For each texel that a rerouted river passes on its way sideways, the texels whose rivers
    /// do: what a scan of the texels near a brick could otherwise miss, as they start farther off.
    through: BTreeMap<u32, Vec<u32>>,
    /// The texels of the rivers that come down a tall fall: their water falls evenly.
    tall: BTreeSet<u32>,
}

impl FallRoutes {
    /// The texel that the river of texel `at` runs to, or `None` where it has none or is not
    /// drawn.
    pub(crate) fn receiver(
        &self,
        map: &WorldMap,
        (f, i, j): (usize, u32, u32),
    ) -> Option<(usize, u32, u32)> {
        let at = map.index_of(f, i, j);
        match self.to.get(&at) {
            Some(&UNDRAWN) => None,
            Some(&to) => Some(map.texel_of(to)),
            None => {
                let code = map.texel(f, i, j).receiver;
                (code != NO_RECEIVER)
                    .then(|| map.neighbour8(f, i, j, usize::from(code)))
                    .flatten()
            }
        }
    }

    /// Whether the river of texel `(f, i, j)` comes down a tall fall.
    pub(crate) fn tall(&self, map: &WorldMap, (f, i, j): (usize, u32, u32)) -> bool {
        self.tall.contains(&map.index_of(f, i, j))
    }

    /// The texels whose rerouted rivers pass texel `(f, i, j)`.
    pub(crate) fn through(&self, map: &WorldMap, (f, i, j): (usize, u32, u32)) -> &[u32] {
        if self.through.is_empty() {
            return &[];
        }
        self.through
            .get(&map.index_of(f, i, j))
            .map_or(&[], Vec::as_slice)
    }

    /// The counts of texels rerouted sideways and of texels not drawn.
    #[cfg(test)]
    pub(crate) fn counts(&self) -> (usize, usize) {
        let undrawn = self.to.values().filter(|&&to| to == UNDRAWN).count();
        (self.to.len() - undrawn, undrawn)
    }

    /// The routes of `map`, the same at any thread count.
    pub(crate) fn build(map: &WorldMap, threads: usize) -> FallRoutes {
        let river = map.river_bits();
        let pieces = river.len().div_ceil(PIECE);
        // The river texels on a steep reach, in order of their index, and how steep.
        let steep: Vec<(u32, f64)> = machine::par_pieces(pieces, threads, |piece| {
            let mut found = Vec::new();
            each(river, piece, &mut |at| {
                if let Some(slope) = slope(map, at).filter(|&s| s > FALL_SLOPE) {
                    found.push((at, slope));
                }
            });
            found
        })
        .concat();
        let is_steep = |at: u32| steep.binary_search_by_key(&at, |&(a, _)| a).is_ok();
        // Those of a tall fall: a steep reach with a steep one before or after it.
        let mut falling: Vec<u32> = Vec::new();
        for &(at, _) in &steep {
            if let Some(next) = receiver_of(map, at).filter(|&n| is_steep(n)) {
                falling.extend([at, next]);
            }
        }
        falling.sort_unstable();
        falling.dedup();
        let on_fall = |at: u32| falling.binary_search(&at).is_ok();
        let elevation = |at: u32| {
            let (f, i, j) = map.texel_of(at);
            map.elevation_of(&map.texel(f, i, j))
        };
        // The next river beside this one, across its flow, that is on the fall too and lower. A
        // diagonal flow's next line is half a texel up or down it, so its height across the flow
        // is that of the two texels either side, and the river goes to the lower of them.
        let beside = |at: u32| -> Option<u32> {
            let (f, i, j) = map.texel_of(at);
            let (di, dj) = OFFSETS[usize::from(map.texel(f, i, j).receiver)];
            let here = elevation(at);
            let neighbour = |offset: (i32, i32)| -> Option<u32> {
                let slot = OFFSETS.iter().position(|&o| o == offset)?;
                let (nf, ni, nj) = map.neighbour8(f, i, j, slot)?;
                Some(map.index_of(nf, ni, nj))
            };
            let sides = if di != 0 && dj != 0 {
                [((di, 0), (0, -dj)), ((0, dj), (-di, 0))]
            } else {
                [((-dj, di), (-dj, di)), ((dj, -di), (dj, -di))]
            };
            let mut best: Option<(f64, u32)> = None;
            for (ahead, behind) in sides {
                let (Some(other), Some(back)) = (neighbour(ahead), neighbour(behind)) else {
                    continue;
                };
                if !on_fall(other) || elevation(other) >= here {
                    continue;
                }
                let there = 0.5 * (elevation(other) + elevation(back));
                if there < here && best.is_none_or(|b| (there, other) < b) {
                    best = Some((there, other));
                }
            }
            best.map(|(_, other)| other)
        };
        // Where the river of a texel on a fall goes down: the last of those beside it, or itself
        // where it is the lowest, or where the lowest is farther than a fall is wide.
        let trunk = |at: u32| -> u32 {
            let mut here = at;
            for _ in 0..JOIN_STEPS {
                match beside(here) {
                    Some(next) => here = next,
                    None => return here,
                }
            }
            if beside(here).is_some() { at } else { here }
        };
        let moved: BTreeMap<u32, u32> =
            machine::par_map(&falling, 256, threads, |&at| (at, trunk(at)))
                .into_iter()
                .filter(|&(at, to)| at != to)
                .collect();
        // The rivers on a cliff that do not move.
        let cliffs: Vec<u32> = steep
            .iter()
            .filter(|&&(at, slope)| slope > CLIFF_SLOPE && !moved.contains_key(&at))
            .map(|&(at, _)| at)
            .collect();
        // The rivers that ran into one that moved, to where they run now.
        let found = machine::par_pieces(pieces, threads, |piece| {
            let mut rerouted: Vec<(u32, u32, u32)> = Vec::new();
            each(river, piece, &mut |at| {
                if moved.contains_key(&at) {
                    return;
                }
                let Some(next) = receiver_of(map, at) else {
                    return;
                };
                if let Some(&to) = moved.get(&next) {
                    rerouted.push((at, next, to));
                }
            });
            rerouted
        });
        let mut to: BTreeMap<u32, u32> = moved.keys().map(|&at| (at, UNDRAWN)).collect();
        // How many rerouted rivers run into each texel.
        let mut into: BTreeMap<u32, u32> = BTreeMap::new();
        for &(at, _, trunk) in found.iter().flatten() {
            to.insert(at, trunk);
            *into.entry(trunk).or_default() += 1;
        }
        // A river that nothing runs into any more is not drawn, where its water went sideways
        // into the trunk (and on down, to the next river that joins it) or where it is on a
        // cliff. What is left below such a cliff goes too if the sea or a lake is a few texels
        // on; a longer river starts there. Each is decided again when one that runs into it
        // goes, so the order does not change the answer.
        let is_river = |at: u32| river[at as usize / 64] >> (at % 64) & 1 != 0;
        let target = |to: &BTreeMap<u32, u32>, at: u32| {
            to.get(&at)
                .copied()
                .or_else(|| receiver_of(map, at))
                .filter(|&next| next != UNDRAWN)
        };
        let ends_soon = |to: &BTreeMap<u32, u32>, mut at: u32| {
            (0..=JOIN_STEPS).any(|_| match target(to, at) {
                Some(next) if is_river(at) => {
                    at = next;
                    false
                }
                _ => true,
            })
        };
        let mut lost: BTreeSet<u32> = moved
            .keys()
            .filter_map(|&at| receiver_of(map, at))
            .filter(|next| !moved.contains_key(next))
            .collect();
        let mut work: Vec<u32> = lost.iter().copied().chain(cliffs.iter().copied()).collect();
        work.sort_unstable();
        // Whether a river runs into the river of texel `at`.
        let is_fed = |to: &BTreeMap<u32, u32>, into: &BTreeMap<u32, u32>, at: u32| {
            let (f, i, j) = map.texel_of(at);
            into.get(&at).is_some_and(|&n| n > 0)
                || (0..8).any(|slot| {
                    map.neighbour8(f, i, j, slot).is_some_and(|(nf, ni, nj)| {
                        let n = map.index_of(nf, ni, nj);
                        is_river(n) && !to.contains_key(&n) && receiver_of(map, n) == Some(at)
                    })
                })
        };
        while let Some(at) = work.pop() {
            let cliff = cliffs.binary_search(&at).is_ok();
            if !is_river(at) || to.get(&at) == Some(&UNDRAWN) || !(cliff || lost.contains(&at)) {
                continue;
            }
            if is_fed(&to, &into, at) {
                continue;
            }
            let next = target(&to, at);
            if to.insert(at, UNDRAWN).is_some()
                && let Some(n) = next.and_then(|next| into.get_mut(&next))
            {
                *n -= 1;
            }
            if let Some(next) = next {
                if lost.contains(&at) || (cliff && ends_soon(&to, next)) {
                    lost.insert(next);
                }
                work.push(next);
            }
        }
        // A lone reach down a hillside: nothing runs into it and it runs into no river, so it is
        // the tip of a catchment that only just makes a river, a strip of water from nothing.
        // Nothing hangs on it, so it changes no other river.
        let lone: Vec<u32> = machine::par_pieces(pieces, threads, |piece| {
            let mut found = Vec::new();
            each(river, piece, &mut |at| {
                if target(&to, at).is_some_and(|next| !is_river(next))
                    && slope(map, at).is_some_and(|s| s > LONE_SLOPE)
                    && !is_fed(&to, &into, at)
                {
                    found.push(at);
                }
            });
            found
        })
        .concat();
        to.extend(lone.iter().map(|&at| (at, UNDRAWN)));
        let mut through: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for rerouted in &found {
            for &(at, first, trunk) in rerouted {
                if to.get(&at) == Some(&UNDRAWN) {
                    continue;
                }
                let mut here = first;
                loop {
                    through.entry(here).or_default().push(at);
                    match beside(here) {
                        Some(next) if here != trunk => here = next,
                        _ => break,
                    }
                }
            }
        }
        // A river that goes sideways down the face falls evenly too.
        let mut tall: BTreeSet<u32> = falling.iter().copied().collect();
        for rerouted in &found {
            tall.extend(
                rerouted
                    .iter()
                    .filter(|&&(at, _, trunk)| {
                        drop_between(map, at, trunk).is_some_and(|s| s > FALL_SLOPE)
                    })
                    .map(|&(at, ..)| at),
            );
        }
        FallRoutes { to, through, tall }
    }
}

/// The receiver of the river texel `at`.
fn receiver_of(map: &WorldMap, at: u32) -> Option<u32> {
    let (f, i, j) = map.texel_of(at);
    let code = map.texel(f, i, j).receiver;
    if code == NO_RECEIVER {
        return None;
    }
    let (rf, ri, rj) = map.neighbour8(f, i, j, usize::from(code))?;
    Some(map.index_of(rf, ri, rj))
}

/// How steeply the river texel `at` falls to its receiver: dry land or the sea, not a lake.
pub(super) fn slope(map: &WorldMap, at: u32) -> Option<f64> {
    let next = receiver_of(map, at)?;
    drop_between(map, at, next)
}

/// The fall of the ground from the middle of texel `from` to that of `to` (the sea's surface where
/// it is the sea) in metres a metre, or `None` where either is a lake's.
fn drop_between(map: &WorldMap, from: u32, to: u32) -> Option<f64> {
    let (f, i, j) = map.texel_of(from);
    let (rf, ri, rj) = map.texel_of(to);
    let (a, b) = (map.texel(f, i, j), map.texel(rf, ri, rj));
    if a.lake != NO_LAKE || b.lake != NO_LAKE {
        return None;
    }
    let below = if b.is_ocean() {
        0.0
    } else {
        map.elevation_of(&b)
    };
    let (p, q) = (
        map.texel_direction(f, i, j),
        map.texel_direction(rf, ri, rj),
    );
    let d = [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
    let apart = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() * f64::from(map.radius()) / VPM;
    Some((map.elevation_of(&a) - below) / VPM / apart)
}

/// The water is at the foot of a fall where it falls no faster than this, in metres a metre.
const FOOT_SLOPE: f64 = 0.25;

/// Where the fall that ends at the node of the texel `to` comes to rest, and the surface's level
/// there in Voxels. A run of steep reaches ends at a node, but the next reach, eased as it is
/// (see [`Edge::level_at`]), can still fall fast from there: its spray is where it eases out, not
/// part way down it. `None` where no reach goes on from `to`.
fn pool_below(map: &WorldMap, to: (usize, u32, u32), from: [f64; 3]) -> Option<([f64; 3], f64)> {
    let edge = Edge::make(map, to, 0.0, from, f64::INFINITY)?;
    let slope = edge.slope_at(0.0, f64::from(map.radius()));
    if slope <= FOOT_SLOPE {
        return None;
    }
    // An eased reach's slope falls evenly from `slope` to 0; a straight one's does not ease.
    let t = if edge.straight {
        1.0
    } else {
        1.0 - FOOT_SLOPE / slope
    };
    let k = (t * PARTS as f64).min(PARTS as f64 - 1e-9);
    let (i, share) = (k as usize, k.fract());
    let (a, b) = (edge.pts[i], edge.pts[i + 1]);
    let point = norm(std::array::from_fn(|c| a[c] + (b[c] - a[c]) * share));
    Some((point, edge.level_at(t)))
}

/// The step of the walk down a junction drop's face, and the farthest it goes, in metres.
const JUNCTION_STEP_M: f64 = 0.5;
const JUNCTION_WALK_M: f64 = 60.0;
/// A junction drop's foot stands this far out in the pool from the first column of open water in
/// front of its face, in metres: in front of the curtain and not in it.
const JUNCTION_OUT_M: f64 = 1.5;
/// Two feet nearer than this, in metres, are one fall's.
const ONE_FALL_M: f64 = 20.0;

/// One end of a river's reach at a node.
#[derive(Clone, Copy)]
struct End {
    node: u32,
    /// The texel whose river the reach is.
    source: u32,
    /// The water's surface there, in Voxels above sea level, and the river's half-width in metres.
    level: f64,
    half_width: f64,
}

/// A node where reaches meet at levels [`MIST_FALL_DROP_M`] or more apart: the lowest of them
/// there, and the highest level and its widest half-width.
struct Junction {
    low: End,
    top: f64,
    half_width: f64,
}

/// The nodes where rivers meet at different heights, in the order of the node.
fn junctions(map: &WorldMap, threads: usize) -> Vec<Junction> {
    let routes = map.falls();
    let river = map.river_bits();
    let pieces = river.len().div_ceil(PIECE);
    let mut ends: Vec<End> = machine::par_pieces(pieces, threads, |piece| {
        let mut found = Vec::new();
        each(river, piece, &mut |at| {
            let from = map.texel_of(at);
            let Some(to) = routes.receiver(map, from) else {
                return;
            };
            let Some((hw, level, _)) = Edge::ends(map, from, to) else {
                return;
            };
            for (k, node) in [at, map.index_of(to.0, to.1, to.2)].into_iter().enumerate() {
                found.push(End {
                    node,
                    source: at,
                    level: level[k],
                    half_width: hw[k],
                });
            }
        });
        found
    })
    .concat();
    // By node; at a node the lowest first, the widest of equal ones first.
    ends.sort_unstable_by(|a, b| {
        a.node
            .cmp(&b.node)
            .then_with(|| a.level.total_cmp(&b.level))
            .then_with(|| b.half_width.total_cmp(&a.half_width))
            .then_with(|| a.source.cmp(&b.source))
    });
    ends.chunk_by(|a, b| a.node == b.node)
        .filter_map(|at_node| {
            let (low, top) = (at_node[0], at_node[at_node.len() - 1].level);
            let half_width = at_node
                .iter()
                .filter(|end| top - end.level < VPM)
                .fold(0.0_f64, |widest, end| widest.max(end.half_width));
            (top - low.level >= MIST_FALL_DROP_M * VPM).then_some(Junction {
                low,
                top,
                half_width,
            })
        })
        .collect()
}

/// The foot of the fall at a junction drop, where the higher river's water is held over the
/// lower one's bed and runs down the face as a curtain (`Near::shape`): the walk goes from the
/// node along the lower reach, over the ground and water as they are shaped, to the first open
/// water at the lower river's level, and [`JUNCTION_OUT_M`] on. `None` where the walk finds no
/// such water, or the water that stands over it is less than [`MIST_FALL_DROP_M`] higher.
fn junction_foot(map: &WorldMap, junction: &Junction) -> Option<FallFoot> {
    let planet = f64::from(map.radius());
    let node = node_at(map, map.texel_of(junction.low.node));
    let near = Near::scan(map, &[node], 1.0, true)?;
    let edge = Edge::make(
        map,
        map.texel_of(junction.low.source),
        0.0,
        node,
        f64::INFINITY,
    )?;
    let mut pts = edge.pts;
    if chord(pts[PARTS], node) < chord(pts[0], node) {
        pts.reverse();
    }
    let mut cache = WarpCache::default();
    // The highest water seen, and the first open water at the lower level: how far along it is.
    let mut highest = f64::NEG_INFINITY;
    let mut pooled: Option<(f64, [f64; 3], f64)> = None;
    let mut walked = 0.0;
    'walk: for seg in pts.windows(2) {
        let long = chord(seg[0], seg[1]) * planet / VPM;
        let steps = (long / JUNCTION_STEP_M).ceil().max(1.0) as u32;
        for k in 1..=steps {
            walked += long / f64::from(steps);
            if walked > JUNCTION_WALK_M {
                break 'walk;
            }
            let t = f64::from(k) / f64::from(steps);
            let dir = norm(std::array::from_fn(|c| {
                seg[0][c] + (seg[1][c] - seg[0][c]) * t
            }));
            let low = edge.level_at(edge.nearest(dir, planet).1);
            let elevation = map.fields_at_map(dir).elevation;
            let shaped = near.shape_cached(dir, elevation, 0.0, 1.0, &mut cache);
            let ground = elevation + shaped.offset;
            let open =
                shaped.water.is_finite() && shaped.water <= low + 0.5 * VPM && ground < low;
            match pooled {
                None if open => pooled = Some((walked, dir, shaped.water)),
                None => highest = highest.max(shaped.water),
                Some((first, ..)) if open => {
                    pooled = Some((first, dir, shaped.water));
                    if walked - first >= JUNCTION_OUT_M {
                        break 'walk;
                    }
                }
                Some(_) => break 'walk,
            }
        }
    }
    let (_, point, level) = pooled?;
    let drop = (highest.min(junction.top) - level) / VPM;
    (drop >= MIST_FALL_DROP_M)
        .then(|| foot_at(map, point, level, drop, junction.half_width))
        .flatten()
}

/// The node of the texel `(f, i, j)`: where its river's reach starts.
fn node_at(map: &WorldMap, (f, i, j): (usize, u32, u32)) -> [f64; 3] {
    let (jx, jy) = jitter_of(map.seed(), f, i, j, 0);
    map.node_of(f, f64::from(i) + jx * JITTER, f64::from(j) + jy * JITTER)
}

/// The foot at the map's direction `point`, its water `level` Voxels above sea level, of a fall
/// that drops `drop` metres from a river `half_width` metres to each side. `None` under a
/// Glacier, where the fall is inside the ice: no spray to see.
fn foot_at(
    map: &WorldMap,
    point: [f64; 3],
    level: f64,
    drop: f64,
    half_width: f64,
) -> Option<FallFoot> {
    let up = map.warp().inverse_direction(point, 1.0);
    if map.fields_at(up).ice > level {
        return None;
    }
    let planet = f64::from(map.radius());
    Some(great_fall_foot(
        up.map(|c| c * (planet + level)),
        drop,
        2.0 * half_width,
    ))
}

/// `feet` with those of `more` that are a fall of their own: the biggest drops first (ties by
/// their brick), each kept if no foot kept so far is within [`ONE_FALL_M`], in the order of
/// `more`.
fn with_other_falls(mut feet: Vec<FallFoot>, more: Vec<FallFoot>) -> Vec<FallFoot> {
    let apart = ONE_FALL_M * VPM;
    let cell = |at: [f64; 3]| at.map(|v| (v / apart).floor() as i64);
    let mut held: BTreeMap<[i64; 3], Vec<[f64; 3]>> = BTreeMap::new();
    for foot in &feet {
        held.entry(cell(foot.at)).or_default().push(foot.at);
    }
    let mut order: Vec<usize> = (0..more.len()).collect();
    order.sort_by(|&a, &b| {
        more[b]
            .drop_m
            .total_cmp(&more[a].drop_m)
            .then_with(|| more[a].coord.0.cmp(&more[b].coord.0))
    });
    let mut kept = vec![false; more.len()];
    for i in order {
        let at = more[i].at;
        let c = cell(at);
        let taken = (0..27).any(|n| {
            let key = [c[0] + n % 3 - 1, c[1] + n / 3 % 3 - 1, c[2] + n / 9 - 1];
            held.get(&key).is_some_and(|others| {
                others.iter().any(|o| {
                    (0..3).map(|k| (o[k] - at[k]) * (o[k] - at[k])).sum::<f64>() < apart * apart
                })
            })
        });
        if !taken {
            held.entry(c).or_default().push(at);
            kept[i] = true;
        }
    }
    feet.extend(
        more.into_iter()
            .zip(kept)
            .filter_map(|(foot, keep)| keep.then_some(foot)),
    );
    feet
}

/// The feet of the Planet's falls, for their spray (#370, #371), of two kinds. First each run of
/// steep reaches (and each tall fall) that drops [`MIST_FALL_DROP_M`] or more, where its water
/// comes to rest ([`pool_below`]), in the order of the node the run ends at, one to a node. Then
/// each drop as big where two rivers meet ([`junction_foot`]), in the order of its node, unless
/// a foot is there already ([`ONE_FALL_M`]). None under a Glacier's ice. The same at any thread
/// count.
pub(crate) fn mist_falls(map: &WorldMap, threads: usize) -> Vec<FallFoot> {
    let runs = run_feet(map, threads);
    let junctions = junctions(map, threads);
    let others = machine::par_map(&junctions, 4, threads, |j| junction_foot(map, j))
        .into_iter()
        .flatten()
        .collect();
    with_other_falls(runs, others)
}

/// The feet of the runs of steep reaches.
pub(super) fn run_feet(map: &WorldMap, threads: usize) -> Vec<FallFoot> {
    let routes = map.falls();
    let river = map.river_bits();
    let planet = f64::from(map.radius());
    let node = |at| node_at(map, at);
    // A falling reach: the texel it runs to, the surface's level at its top and at its foot in
    // Voxels, and the half-width at its foot in metres.
    let reach = |at: u32| -> Option<(u32, f64, f64, f64)> {
        let from = map.texel_of(at);
        let to = routes.receiver(map, from)?;
        let ([_, hw], [top, foot], _) = Edge::ends(map, from, to)?;
        let long = (chord(node(from), node(to)) * planet).max(1.0);
        let falling = routes.tall(map, from) || (top - foot) / long > FALL_SLOPE;
        falling.then(|| (map.index_of(to.0, to.1, to.2), top, foot, hw))
    };
    let pieces = river.len().div_ceil(PIECE);
    let falling: BTreeMap<u32, (u32, f64, f64, f64)> = machine::par_pieces(pieces, threads, |p| {
        let mut found = Vec::new();
        each(river, p, &mut |at| {
            if let Some(r) = reach(at) {
                found.push((at, r));
            }
        });
        found
    })
    .into_iter()
    .flatten()
    .collect();
    // Each run by the node it ends at: the highest top of those that run into it, and the level
    // and half-width of the widest reach that ends there.
    let mut runs: BTreeMap<u32, (f64, f64, f64)> = BTreeMap::new();
    for &(mut next, top, mut foot, mut hw) in falling.values() {
        while let Some(&(after, _, low, wide)) = falling.get(&next) {
            (next, foot, hw) = (after, low, wide);
        }
        let held = runs.entry(next).or_insert((top, foot, hw));
        *held = (held.0.max(top), held.1.min(foot), held.2.max(hw));
    }
    runs.into_iter()
        .filter_map(|(to, (top, foot, hw))| {
            let at = map.texel_of(to);
            let from = node(at);
            let (point, foot) = pool_below(map, at, from).unwrap_or((from, foot));
            let drop = (top - foot) / VPM;
            if drop < MIST_FALL_DROP_M {
                return None;
            }
            foot_at(map, point, foot, drop, hw)
        })
        .collect()
}
