//! Glaciers (#418, slice 3a): where today's Climate keeps ice on the Relief, and how thick.
//!
//! A mass balance runs down the river trees of a coarse copy of the finished map (about a
//! thousand texels along a face): snow is gained where the yearly temperature is below freezing,
//! carried downhill, and melted where it is above. Ice lies only where the past ice age carved a
//! valley or a cirque ([`super::ice`]); it ends where it has melted away, at the latest about 1 km
//! below the height where today's temperature is 0 °C, or at a lake or the sea.
//!
//! What is kept is the height of the ice's top, on tiles of [`TILE`] map texels a side that are
//! made only where there is ice (a few MB a Planet): each coarse node of ice with a node
//! downstream is a piece of a centreline, and a tile's texels take their height from the pieces
//! near them, a little convex across the valley, falling at [`MARGIN`] beyond it. Ice is where
//! that height is over the ground. It is a pure function of the map's texels, so it is the same at
//! any thread count.

use std::collections::BTreeMap;

use machine::{par_fill, par_map, par_pieces};

use super::grid::{Grid, NONE};
use super::routing::{self, Scratch};
use super::{ELEVATION_UNITS_PER_METRE, NO_LAKE, PIECE, Texel, climate};

/// Texels of the map along a tile's side.
const TILE: u32 = 32;
/// Texels of a tile.
const AREA: usize = (TILE * TILE) as usize;
/// A texel with no height of ice.
const BARE: i16 = i16::MIN;

/// Coarse texels along a face that the mass balance runs on, at most.
const COARSE: u32 = 1024;
/// The fixed point of the balance: this is one coarse texel of average area under full snow.
const UNIT: f64 = 1024.0;
/// The yearly temperature, °C below 0, at which a place keeps all of its snow.
const FULL_COLD: f64 = 3.0;
/// The part of the snow that falls where the air is driest (the rest goes with the moisture).
const DRY_SNOW: f64 = 0.4;
/// Ice lost in a coarse texel of the tongue's width, a °C above 0, in texels of full snow.
const MELT: f64 = 0.6;
/// The share of the ice lost in a kilometre, a °C above 0.
const DECAY_KM: f64 = 0.012;
/// The yearly temperature past which no ice lies: 1 km below the height of 0 °C at the air's
/// lapse rate.
const END_DEGREES: f64 = 6.5;
/// The least ice that lies anywhere, and that of the greatest Glaciers, in km² of full snow.
const LEAST_KM2: f64 = 0.12;
const FULL_KM2: f64 = 20.0;
/// A Glacier's thickness on its centreline, in metres: the least, and more for the greatest.
const THICK: [f64; 2] = [20.0, 120.0];
/// Its half width, in metres: the least, and more for the greatest.
const HALF_WIDTH: [f64; 2] = [50.0, 250.0];
/// How far the top falls from the centreline to the half width, as a share of the thickness.
/// The share of its thickness a tongue on land keeps at its end, and how far under the ground the
/// ice's top goes at its rim, in metres.
const SNOUT: f64 = 0.35;
const RIM_METRES: f64 = 4.0;
const CROWN: f64 = 0.25;
/// The fall of the top beyond the half width, metres a metre: it meets flat ground at a slope.
const MARGIN: f64 = 0.8;
/// Centrelines whose tops differ by more than this, in metres, are not blended.
const BLEND_METRES: f64 = 60.0;
/// Water deeper than this, in metres, ends a Glacier; ice stands on a bed no deeper than
/// [`DEEPEST_METRES`].
const WATER_METRES: f64 = 10.0;
const DEEPEST_METRES: f64 = 60.0;
/// The top of the ice cliff above the water it ends in, in metres.
const CLIFF_METRES: f64 = 30.0;
/// A height this far under the ground, in metres, is kept: the margin is bilinear between the
/// texels, so it needs the heights just past where it meets the ground.
const UNDER_METRES: f64 = 30.0;

/// A hash of every number of the Glaciers, for the world map's cache key.
pub(super) fn key() -> u64 {
    let numbers = [
        u64::from(TILE),
        u64::from(COARSE),
        FULL_COLD.to_bits(),
        DRY_SNOW.to_bits(),
        MELT.to_bits(),
        DECAY_KM.to_bits(),
        END_DEGREES.to_bits(),
        LEAST_KM2.to_bits(),
        FULL_KM2.to_bits(),
        THICK[0].to_bits(),
        THICK[1].to_bits(),
        HALF_WIDTH[0].to_bits(),
        HALF_WIDTH[1].to_bits(),
        CROWN.to_bits(),
        MARGIN.to_bits(),
        BLEND_METRES.to_bits(),
        WATER_METRES.to_bits(),
        DEEPEST_METRES.to_bits(),
        CLIFF_METRES.to_bits(),
        UNDER_METRES.to_bits(),
        SNOUT.to_bits(),
        RIM_METRES.to_bits(),
    ];
    numbers
        .into_iter()
        .fold(0x676c_6163_6965_7200, |hash, word| {
            (hash ^ word).wrapping_mul(0x0000_0100_0000_01b3)
        })
}

/// What a build found of the Glaciers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GlacierReport {
    /// Glaciers: pieces of ice that drain to one end.
    pub count: usize,
    /// Their area, in km²: the texels whose stored top is over their ground.
    pub area_km2: f64,
    /// The longest centreline from a head to the end, in km.
    pub longest_km: f64,
    /// The tongue that ends farthest below its snowline: the ground there, in metres above the
    /// sea, and the height of 0 °C there (below the sea where it freezes down to the shore).
    pub lowest_tongue_m: f64,
    pub its_snowline_m: f64,
    /// Glaciers that end in a lake or the sea.
    pub at_water: usize,
}

/// The tops of the ice: see the module's header.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glaciers {
    /// Map texels along a face's side.
    size: u32,
    /// The place in `tops` of each tile, `6 * n * n` of them for `n` tiles along a side, or
    /// [`u32::MAX`]; empty where there is no ice at all.
    index: Vec<u32>,
    /// The tiles with ice, in the order of their numbers.
    numbers: Vec<u32>,
    /// Their texels' heights, in units of the map's elevation, or [`BARE`].
    tops: Vec<i16>,
}

fn tiles_along(size: u32) -> u32 {
    size.div_ceil(TILE)
}

impl Glaciers {
    fn of_tiles(size: u32, numbers: Vec<u32>, tops: Vec<i16>) -> Glaciers {
        let mut index = Vec::new();
        if !numbers.is_empty() {
            let n = tiles_along(size) as usize;
            index = vec![u32::MAX; 6 * n * n];
            for (at, &number) in numbers.iter().enumerate() {
                index[number as usize] = at as u32;
            }
        }
        Glaciers {
            size,
            index,
            numbers,
            tops,
        }
    }

    /// Whether there is no ice anywhere.
    pub fn is_empty(&self) -> bool {
        self.numbers.is_empty()
    }

    /// Every texel with a height kept, as `(face, i, j, top)`, the top in units of the map's
    /// elevation: the ice where it is over the ground, and the margin just under it.
    pub fn texels(&self) -> impl Iterator<Item = (usize, u32, u32, i16)> + '_ {
        let n = tiles_along(self.size.max(1));
        (self.numbers.iter().enumerate()).flat_map(move |(at, &number)| {
            let (face, rest) = (number / (n * n), number % (n * n));
            let (tj, ti) = (rest / n, rest % n);
            (0..AREA as u32).filter_map(move |k| {
                let top = self.tops[at * AREA + k as usize];
                (top != BARE).then_some((
                    face as usize,
                    ti * TILE + k % TILE,
                    tj * TILE + k / TILE,
                    top,
                ))
            })
        })
    }

    /// The bytes it takes in memory.
    pub fn bytes(&self) -> usize {
        4 * (self.index.len() + self.numbers.len()) + 2 * self.tops.len()
    }

    /// The top over texel `(i, j)` of `face`, which are inside the face.
    #[inline]
    fn inside(&self, face: usize, i: u32, j: u32) -> Option<i16> {
        let n = tiles_along(self.size) as usize;
        let tile = face * n * n + (j / TILE) as usize * n + (i / TILE) as usize;
        let at = *self.index.get(tile)?;
        if at == u32::MAX {
            return None;
        }
        let top = self.tops[at as usize * AREA + ((j % TILE) * TILE + i % TILE) as usize];
        (top != BARE).then_some(top)
    }

    /// [`Glaciers::inside`] where `(i, j)` may be one beyond the face's edge: across it, and at a
    /// cube corner the texel that is inside.
    fn beyond(&self, face: usize, i: i32, j: i32) -> Option<i16> {
        let last = self.size as i32 - 1;
        let (inner_i, inner_j) = (i.clamp(0, last), j.clamp(0, last));
        let (ci, cj) = (inner_i as u32, inner_j as u32);
        let (face, i, j) = match (i != inner_i, j != inner_j) {
            (false, false) | (true, true) => (face, ci, cj),
            (true, false) => super::step(self.size, face, ci, cj, usize::from(i > 0)),
            (false, true) => super::step(self.size, face, ci, cj, 2 + usize::from(j > 0)),
        };
        self.inside(face, i, j)
    }

    /// The top of the ice, in units of the map's elevation, in the cell of `face` from texel
    /// centre `(i, j)` at `(fx, fy)` in it: the mean of the corners that have one, by their
    /// bilinear weights, where those weigh more than half. So the ice's edge over water, where the
    /// corners past it have none, is a smooth line.
    #[inline]
    pub(super) fn sample(&self, face: usize, i: i32, j: i32, fx: f64, fy: f64) -> Option<f64> {
        if self.index.is_empty() {
            return None;
        }
        let corners = [
            (self.beyond(face, i, j), (1.0 - fx) * (1.0 - fy)),
            (self.beyond(face, i + 1, j), fx * (1.0 - fy)),
            (self.beyond(face, i, j + 1), (1.0 - fx) * fy),
            (self.beyond(face, i + 1, j + 1), fx * fy),
        ];
        let (mut sum, mut weight) = (0.0, 0.0);
        for (top, w) in corners {
            if let Some(top) = top {
                sum += f64::from(top) * w;
                weight += w;
            }
        }
        (weight > 0.5).then(|| sum / weight)
    }

    /// The greatest top, in units of the map's elevation, over the texels `i0..=i1` by `j0..=j1`
    /// of `face` (which may reach beyond its edges), if any has ice. By whole tiles.
    pub(super) fn highest(&self, face: usize, i: (i32, i32), j: (i32, i32)) -> Option<i16> {
        if self.index.is_empty() {
            return None;
        }
        let last = self.size as i32 - 1;
        let mut most = None;
        let mut take = |top: Option<i16>| most = most.max(top);
        if i.0 < 0 || j.0 < 0 || i.1 > last || j.1 > last {
            for y in j.0..=j.1 {
                for x in i.0..=i.1 {
                    take(self.beyond(face, x, y));
                }
            }
            return most;
        }
        let (i, j) = ((i.0 as u32, i.1 as u32), (j.0 as u32, j.1 as u32));
        let n = tiles_along(self.size) as usize;
        for tj in j.0 / TILE..=j.1 / TILE {
            for ti in i.0 / TILE..=i.1 / TILE {
                if self.index[face * n * n + tj as usize * n + ti as usize] == u32::MAX {
                    continue;
                }
                for y in j.0.max(tj * TILE)..=j.1.min(tj * TILE + TILE - 1) {
                    for x in i.0.max(ti * TILE)..=i.1.min(ti * TILE + TILE - 1) {
                        take(self.inside(face, x, y));
                    }
                }
            }
        }
        most
    }

    /// The bytes of the cache file's section: the count of tiles, their numbers, their tops.
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + 4 * self.numbers.len() + 2 * self.tops.len());
        out.extend_from_slice(&(self.numbers.len() as u32).to_le_bytes());
        out.extend(self.numbers.iter().flat_map(|n| n.to_le_bytes()));
        out.extend(self.tops.iter().flat_map(|t| t.to_le_bytes()));
        out
    }

    /// The Glaciers of a map of `size` from [`Glaciers::encode`]'s bytes, if they are whole.
    pub(super) fn decode(size: u32, bytes: &[u8]) -> Option<Glaciers> {
        let count = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
        let n = tiles_along(size) as usize;
        if count > 6 * n * n || bytes.len() != 4 + count * (4 + 2 * AREA) {
            return None;
        }
        let (numbers, tops) = bytes[4..].split_at(4 * count);
        let numbers: Vec<u32> = numbers
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&b| u32::from_le_bytes(b))
            .collect();
        if !numbers.windows(2).all(|w| w[0] < w[1])
            || numbers.last().is_some_and(|&n_| n_ as usize >= 6 * n * n)
        {
            return None;
        }
        let tops = tops
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| i16::from_le_bytes(b))
            .collect();
        Some(Glaciers::of_tiles(size, numbers, tops))
    }

    /// A hash of every tile and height: the same Planet has the same one at any thread count.
    pub fn content_hash(&self) -> u64 {
        self.encode()
            .iter()
            .fold(0xcbf2_9ce4_8422_2325u64, |hash, &byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
            })
    }
}

/// The coarse texels along a face for a map of `size`, and the map texels along one of them.
fn coarse_of(size: u32) -> (u32, u32) {
    let factor = (size / COARSE).clamp(1, 4);
    (size / factor, factor)
}

/// Whether the past ice age carved any map texel of each coarse texel, from the carving's mask
/// (empty where it did not run).
pub(super) fn carved_cells(mask: &[u8], size: u32, threads: usize) -> Vec<bool> {
    if mask.is_empty() {
        return Vec::new();
    }
    let (coarse, factor) = coarse_of(size);
    let (s, c, f) = (size as usize, coarse as usize, factor as usize);
    let mut carved = vec![false; 6 * c * c];
    par_fill(&mut carved, PIECE, threads, |t| {
        let (face, rest) = (t / (c * c), t % (c * c));
        let corner = face * s * s + (rest / c) * f * s + (rest % c) * f;
        (0..f * f).any(|q| mask[corner + (q / f) * s + q % f] != 0)
    });
    carved
}

/// The level of the water over a texel, in units, if it is under water.
fn water_over(t: &Texel) -> Option<i16> {
    if t.lake != NO_LAKE && t.lake > t.elevation {
        Some(t.lake)
    } else {
        (t.elevation < 0).then_some(0)
    }
}

/// What the Glaciers are made from.
pub(super) struct Land<'a> {
    pub texel: &'a (dyn Fn(usize) -> Texel + Sync),
    /// [`carved_cells`].
    pub carved: &'a [bool],
    pub size: u32,
    /// The Planet's radius in metres.
    pub radius: f64,
    pub band_scale: f64,
    pub threads: usize,
}

/// A node of a centreline: its place on the sphere in metres, the height of the ice's top there in
/// metres above the sea, its thickness and half width.
#[derive(Clone, Copy)]
struct Node {
    at: [f64; 3],
    top: f64,
    thick: f64,
    half: f64,
}

/// The Glaciers of the finished land `land`, and what they are.
pub(super) fn build(land: &Land<'_>) -> (Glaciers, GlacierReport) {
    let &Land {
        texel,
        carved,
        size,
        radius,
        band_scale,
        threads,
    } = land;
    let none = || {
        (
            Glaciers::of_tiles(size, Vec::new(), Vec::new()),
            GlacierReport::default(),
        )
    };
    if carved.is_empty() {
        return none();
    }
    let per_metre = f64::from(ELEVATION_UNITS_PER_METRE);
    let (coarse, factor) = coarse_of(size);
    let grid = Grid::new(coarse);
    let count = grid.count();
    let (s, c, f) = (size as usize, coarse as usize, factor as usize);

    // The lowest map texel of each coarse texel (the valley's floor), the first of equals.
    let mut low = vec![0u32; count];
    par_fill(&mut low, PIECE, threads, |t| {
        let (face, rest) = (t / (c * c), t % (c * c));
        let corner = face * s * s + (rest / c) * f * s + (rest % c) * f;
        (0..f * f)
            .map(|q| corner + (q / f) * s + q % f)
            .min_by_key(|&at| (texel(at).elevation, at))
            .unwrap_or(corner) as u32
    });
    let mut least = vec![0i32; count];
    par_fill(&mut least, PIECE, threads, |t| {
        i32::from(texel(low[t] as usize).elevation)
    });
    let mut surface = vec![0i32; count];
    routing::fill(
        &least,
        grid,
        threads,
        &Scratch::new(count),
        &mut surface,
        false,
    );
    drop(least);
    let mut receiver = vec![NONE; count];
    routing::receivers(&surface, grid, threads, &mut receiver);

    let up = |at: usize| {
        let (face, rest) = (at / (s * s), at % (s * s));
        super::centre(size, face, (rest % s) as u32, (rest / s) as u32)
    };
    let step_m = radius * std::f64::consts::FRAC_PI_2 / f64::from(coarse);
    let texel_km2 = 4.0 * std::f64::consts::PI * radius * radius / count as f64 / 1e6;
    let of_km2 = |km2: f64| km2 / texel_km2 * UNIT;
    let size_of = |q: i64| (q as f64 / of_km2(FULL_KM2)).clamp(0.0, 1.0).sqrt();
    // The temperature on each node, and the depth of the water over it in metres.
    let mut degrees = vec![0f32; count];
    par_fill(&mut degrees, PIECE, threads, |t| {
        let metres = f64::from(texel(low[t] as usize).elevation) / per_metre;
        climate::temperature_scaled(up(low[t] as usize)[1], metres, band_scale) as f32
    });
    let depth = |at: usize| {
        let t = texel(at);
        water_over(&t).map(|level| f64::from(level - t.elevation) / per_metre)
    };
    let wet = |t: usize| depth(low[t] as usize).is_some_and(|d| d > WATER_METRES);
    let units = routing::area_units(&super::area_weights(coarse, threads));
    let face_len = units.len();
    let q = super::ice::flux(&surface, &receiver, grid, threads, |t, arriving| {
        let degrees = f64::from(degrees[t]);
        let area = f64::from(units[t % face_len]) / 16.0;
        if wet(t) || degrees >= END_DEGREES {
            0
        } else if degrees <= 0.0 {
            let damp = f64::from(texel(low[t] as usize).moisture) / 255.0;
            let snow = (DRY_SNOW + (1.0 - DRY_SNOW) * damp) * (-degrees / FULL_COLD).min(1.0);
            arriving + (area * snow * UNIT + 0.5) as i64
        } else if carved[t] {
            let width =
                (2.0 * (HALF_WIDTH[0] + HALF_WIDTH[1] * size_of(arriving)) / step_m).max(1.0);
            let kept = 1.0 - (degrees * DECAY_KM * step_m / 1000.0).min(0.5);
            ((arriving as f64 * kept - degrees * MELT * width * area * UNIT) as i64).max(0)
        } else {
            // Past freezing and out of the valleys: the ice does not leave them.
            0
        }
    });
    drop(units);

    let least_q = of_km2(LEAST_KM2) as i64;
    let ice = |t: usize| carved[t] && q[t] >= least_q && !wet(t);
    let nodes: Vec<usize> = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        (piece * PIECE..((piece + 1) * PIECE).min(count))
            .filter(|&t| ice(t))
            .collect::<Vec<_>>()
    })
    .concat();
    if nodes.is_empty() {
        return none();
    }

    let into_water = |t: usize| {
        let r = receiver[t];
        r != NONE && {
            let at = low[r as usize] as usize;
            depth(at).is_some_and(|d| d > WATER_METRES)
        }
    };
    let node = |t: usize| {
        let at = low[t] as usize;
        let size = size_of(q[t]);
        // The tongue thins over its last 2 °C.
        let thins = ((END_DEGREES - f64::from(degrees[t])) / 2.0).clamp(0.4, 1.0);
        let r = receiver[t];
        // The last node of a tongue on land is thin, so the ice slopes down to its snout.
        let snout = !(r != NONE && ice(r as usize)) && !into_water(t);
        let thick = (THICK[0] + THICK[1] * size) * thins * if snout { SNOUT } else { 1.0 };
        let floor = f64::from(surface[t].max(i32::from(texel(at).elevation))) / per_metre;
        Node {
            at: up(at).map(|c| c * radius),
            top: floor + thick,
            thick,
            half: HALF_WIDTH[0] + HALF_WIDTH[1] * size,
        }
    };
    // The pieces of the centrelines: from each node to the one downstream, into the water where
    // that is what is downstream, or a round end.
    let pieces: Vec<(Node, Node)> = nodes
        .iter()
        .map(|&t| {
            let mut from = node(t);
            let r = receiver[t];
            if r != NONE && ice(r as usize) {
                (from, node(r as usize))
            } else if into_water(t) {
                let at = low[r as usize] as usize;
                let level = f64::from(water_over(&texel(at)).unwrap_or(0)) / per_metre;
                let end = Node {
                    at: up(at).map(|c| c * radius),
                    top: level + CLIFF_METRES,
                    thick: CLIFF_METRES,
                    half: from.half,
                };
                from.top = from.top.max(end.top);
                (from, end)
            } else {
                (from, from)
            }
        })
        .collect();

    // The tiles each piece reaches.
    let texel_m = step_m / f as f64;
    let along = tiles_along(size);
    let reach = |n: &Node| n.half + n.thick / MARGIN + UNDER_METRES / MARGIN;
    let touched: Vec<Vec<(u32, u32)>> = par_pieces(pieces.len().div_ceil(256), threads, |p| {
        let mut out = Vec::new();
        for k in p * 256..((p + 1) * 256).min(pieces.len()) {
            let (a, b) = pieces[k];
            let t = nodes[k];
            let r = receiver[t];
            let ends = [
                Some((low[t] as usize, a)),
                (r != NONE).then(|| (low[r as usize] as usize, b)),
            ];
            for (at, end) in ends.into_iter().flatten() {
                let span = (reach(&end) / texel_m * 1.5) as i32 + 2;
                let (face, rest) = (at / (s * s), at % (s * s));
                let (x, y) = ((rest % s) as i32, (rest / s) as i32);
                let steps = ((2 * span) as u32).div_ceil(TILE / 2).max(1) as i32;
                for v in 0..=steps {
                    for u in 0..=steps {
                        let dx = -span + 2 * span * u / steps;
                        let dy = -span + 2 * span * v / steps;
                        let (face, i, j) = across(size, face, x + dx, y + dy);
                        let tile = face as u32 * along * along + (j / TILE) * along + i / TILE;
                        out.push((tile, k as u32));
                    }
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    });
    let mut by_tile: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (tile, k) in touched.into_iter().flatten() {
        by_tile.entry(tile).or_default().push(k);
    }
    for list in by_tile.values_mut() {
        list.sort_unstable();
        list.dedup();
    }
    let lists: Vec<(u32, Vec<u32>)> = by_tile.into_iter().collect();

    // Each tile's tops, and the texels of it that are ice (their top over their ground).
    let made = par_map(&lists, 1, threads, |(tile, list)| {
        let (face, rest) = (tile / (along * along), tile % (along * along));
        let (tj, ti) = (rest / along, rest % along);
        let mut tops = vec![BARE; AREA];
        let mut covered = 0u32;
        let mut near: Vec<(f64, f64, f64, f64)> = Vec::new();
        for y in 0..TILE {
            for x in 0..TILE {
                let (i, j) = (ti * TILE + x, tj * TILE + y);
                if i >= size || j >= size {
                    continue;
                }
                let at = face as usize * s * s + j as usize * s + i as usize;
                let p = super::centre(size, face as usize, i, j).map(|c| c * radius);
                // Of the piece the point is most inside: how far out it is, and its shape.
                let mut best: Option<(f64, f64, f64, Node)> = None;
                near.clear();
                for &k in list {
                    let (a, b) = pieces[k as usize];
                    let ab: [f64; 3] = std::array::from_fn(|n| b.at[n] - a.at[n]);
                    let ap: [f64; 3] = std::array::from_fn(|n| p[n] - a.at[n]);
                    let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
                    let length = dot(ab, ab);
                    let t = if length > 0.0 {
                        (dot(ap, ab) / length).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let off: [f64; 3] = std::array::from_fn(|n| ap[n] - t * ab[n]);
                    let d = dot(off, off).sqrt();
                    let lerp = |u: f64, v: f64| u + (v - u) * t;
                    let here = Node {
                        at: a.at,
                        top: lerp(a.top, b.top),
                        thick: lerp(a.thick, b.thick),
                        half: lerp(a.half, b.half),
                    };
                    let far = here.half + here.thick / MARGIN + UNDER_METRES / MARGIN;
                    if d >= far {
                        continue;
                    }
                    let w = 1.0 - (d / far) * (d / far);
                    near.push((w * w * w, here.top, d, here.half));
                    let out = d - here.half;
                    if best.is_none_or(|(o, ..)| out < o) {
                        let length = dot(ab, ab).sqrt();
                        best = Some((out, d, length, here));
                    }
                }
                let Some((out, d, _, here)) = best else {
                    continue;
                };
                let ground = texel(at);
                let elevation = f64::from(ground.elevation) / per_metre;
                let water = water_over(&ground).map(|level| f64::from(level) / per_metre);
                let deep = water.map_or(0.0, |w| w - elevation);
                if deep > WATER_METRES && (out > 0.0 || deep > DEEPEST_METRES) {
                    continue;
                }
                let (mut sum, mut weight) = (0.0, 0.0);
                for &(w, top, ..) in &near {
                    if (top - here.top).abs() <= BLEND_METRES {
                        sum += w * top;
                        weight += w;
                    }
                }
                let across = (d / here.half).min(1.0);
                let mut top =
                    sum / weight - CROWN * here.thick * across * across - MARGIN * out.max(0.0);
                // Towards its rim the ice thins to the ground, so it never ends in a wall where
                // the ground falls away under it.
                let rim = (d / (here.half + here.thick / MARGIN)).min(1.0);
                let rim = rim * rim * rim * rim;
                top = top.min(
                    elevation.max(water.unwrap_or(elevation))
                        + (1.2 * here.thick + RIM_METRES) * (1.0 - rim)
                        - RIM_METRES,
                );
                if let Some(water) = water.filter(|_| deep > WATER_METRES) {
                    top = top.clamp(water + 20.0, water + 40.0);
                }
                if top < elevation - UNDER_METRES {
                    continue;
                }
                let units = (top * per_metre + 0.5).floor() as i16;
                covered += u32::from(units > ground.elevation);
                tops[(y * TILE + x) as usize] = units;
            }
        }
        (covered, tops)
    });

    let mut numbers = Vec::new();
    let mut tops = Vec::new();
    let mut covered = 0u64;
    for ((tile, _), (ice_texels, tile_tops)) in lists.iter().zip(made) {
        if ice_texels > 0 {
            covered += u64::from(ice_texels);
            numbers.push(*tile);
            tops.extend_from_slice(&tile_tops);
        }
    }

    // What the Glaciers are: each drains to one node, in the order of the heights.
    let mut order = nodes.clone();
    order.sort_unstable_by_key(|&t| (surface[t], t));
    let slot = |t: usize| nodes.binary_search(&t).ok();
    // The end of each node's Glacier and the length of the centreline down to it, downstream
    // first: a receiver is never higher than what drains into it.
    let mut end = vec![usize::MAX; nodes.len()];
    let mut down = vec![0.0f64; nodes.len()];
    for &t in &order {
        let mut chain = Vec::new();
        let mut at = t;
        while let Some(k) = slot(at) {
            if end[k] != usize::MAX {
                break;
            }
            chain.push(k);
            let r = receiver[at];
            if r == NONE || slot(r as usize).is_none() || chain.len() > nodes.len() {
                end[k] = at;
                down[k] = step_m;
                break;
            }
            at = r as usize;
        }
        for &k in chain.iter().rev() {
            if end[k] != usize::MAX {
                continue;
            }
            let r = slot(receiver[nodes[k]] as usize).expect("a chain runs through ice");
            end[k] = end[r];
            let (a, b) = pieces[k];
            let gone: f64 = (0..3)
                .map(|n| (a.at[n] - b.at[n]) * (a.at[n] - b.at[n]))
                .sum();
            down[k] = down[r] + gone.sqrt();
        }
    }
    let mut report = GlacierReport {
        area_km2: covered as f64 * (texel_m * texel_m) / 1e6,
        longest_km: down.iter().copied().fold(0.0, f64::max) / 1000.0,
        lowest_tongue_m: f64::INFINITY,
        its_snowline_m: f64::NEG_INFINITY,
        ..GlacierReport::default()
    };
    for (k, &t) in nodes.iter().enumerate() {
        if end[k] != t {
            continue;
        }
        report.count += 1;
        report.at_water += usize::from(into_water(t));
        let at = low[t] as usize;
        let ground = f64::from(texel(at).elevation) / per_metre;
        let snowline =
            climate::temperature_scaled(up(at)[1], 0.0, band_scale) / climate::LAPSE_RATE * 1000.0;
        if report.count == 1 || snowline - ground > report.its_snowline_m - report.lowest_tongue_m {
            (report.lowest_tongue_m, report.its_snowline_m) = (ground, snowline);
        }
    }
    if report.count == 0 {
        (report.lowest_tongue_m, report.its_snowline_m) = (0.0, 0.0);
    }
    (Glaciers::of_tiles(size, numbers, tops), report)
}

/// The texel `(i, j)` of `face` where either may be far beyond the face's edge: across the edge,
/// near enough for the tiles a piece of ice reaches.
fn across(size: u32, face: usize, i: i32, j: i32) -> (usize, u32, u32) {
    let last = size as i32 - 1;
    let (ci, cj) = (i.clamp(0, last), j.clamp(0, last));
    let over_i = i - ci;
    let over_j = j - cj;
    let mut at = (face, ci as u32, cj as u32);
    if over_i == 0 && over_j == 0 {
        return at;
    }
    let (side, over) = if over_i.abs() >= over_j.abs() {
        (usize::from(over_i > 0), over_i.unsigned_abs())
    } else {
        (2 + usize::from(over_j > 0), over_j.unsigned_abs())
    };
    // One step over the edge, then on along the direction that leads away from it.
    let next = super::step(size, at.0, at.1, at.2, side);
    let mut previous = at;
    at = next;
    for _ in 1..over {
        let onward = (0..4)
            .map(|side| super::step(size, at.0, at.1, at.2, side))
            .filter(|&n| n.0 == at.0 && n != previous)
            .max_by_key(|n| n.1.abs_diff(previous.1) + n.2.abs_diff(previous.2));
        let Some(n) = onward else {
            break;
        };
        previous = at;
        at = n;
    }
    at
}
