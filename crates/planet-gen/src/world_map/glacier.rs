//! Glaciers (#418, slice 3a): where today's Climate keeps ice on the Relief, and how thick.
//!
//! A mass balance runs down the river trees of a coarse copy of the finished map (about a
//! thousand texels along a face): snow is gained where the yearly temperature is below freezing,
//! carried downhill, and melted where it is above. Ice lies only where the past ice age carved a
//! valley or a cirque ([`super::ice`]); it ends where it has melted away, at the latest about 1 km
//! below the height where today's temperature is 0 °C, or at a lake or the sea.
//!
//! What is kept is the height of the ice's top, on tiles of [`TILE`] map texels a side that are
//! made only where there is ice (a few MB a Planet). Each coarse node of ice has a centreline down
//! to the next, along the map's own drainage, in pieces of a few texels. A texel's top is the mean
//! of what the pieces near it give it (each a little convex across, falling at [`MARGIN`] beyond
//! its half width), weighted by their nearness, so it has no step where branches meet. Over the
//! ground it is no thicker than a cap that falls to nothing at the edge, so it ends in no wall, and
//! it thins away on steep slopes. Ice is where that height is over the ground. It is a pure
//! function of the map's texels, so it is the same at any thread count.

use std::collections::BTreeMap;

use machine::{par_fill, par_map, par_pieces};

mod cirques;
mod marks;

pub(super) use cirques::Head;
#[cfg(test)]
pub(crate) use marks::KEEP_UNDER;
pub(crate) use marks::{
    BOWL_SNOW_NOISE, DEEPEST, THICK_UNDER, grit_noise, rubble_noise, snow_noise,
};
pub use marks::{Crevasse, Marks, Stripe, Surface};

use super::grid::{Grid, NONE};
use super::routing::{self, Scratch};
use super::{ELEVATION_UNITS_PER_METRE, NO_LAKE, NO_RECEIVER, PIECE, Texel, climate};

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
const MELT: f64 = 3.0;
/// The share of the ice lost in a kilometre, a °C above 0.
const DECAY_KM: f64 = 0.012;
/// The yearly temperature past which no ice lies: about 300 m below the height of 0 °C at the
/// air's lapse rate.
const END_DEGREES: f64 = 2.0;
/// The least ice that lies anywhere, and that of the greatest Glaciers, in km² of full snow.
const LEAST_KM2: f64 = 0.12;
const FULL_KM2: f64 = 20.0;
/// The longest uncarved stretch that ice flows across to carved ground, in km.
const BRIDGE_KM: f64 = 5.0;
/// The catchment a flow must reach somewhere for it to be a Glacier at all, in km² of full snow.
const TRUNK_KM2: f64 = 4.5;
/// A Glacier's thickness on its centreline, in metres: the least, and more for the greatest.
const THICK: [f64; 2] = [20.0, 120.0];
/// Its half width, in metres: the least, and more for the greatest.
const HALF_WIDTH: [f64; 2] = [50.0, 250.0];
/// The share of its thickness a tongue on land keeps at its end, and how far under the ground the
/// ice's top goes at its rim, in metres.
const SNOUT: f64 = 0.35;
const RIM_METRES: f64 = 4.0;
/// How far the top falls from the centreline to the half width, as a share of the thickness.
const CROWN: f64 = 0.25;
/// The fall of the top beyond the half width, metres a metre: it meets flat ground at a slope.
const MARGIN: f64 = 0.8;
/// The distance from a centreline under which its height all but alone counts, in metres.
const SOFT_METRES: f64 = 16.0;
/// The most a centreline's height lies under another's that covers the same place, in metres:
/// two that run side by side at different heights are one body, with no shelf between them.
const SHELF_METRES: f64 = 15.0;
/// How fast the cap on the ice's thickness grows inwards from its edge, metres a metre: with the
/// ground's own slope, the steepest the ice's edge falls.
const EDGE_RISE: f64 = 0.7;
/// The slopes of the ground, metres a metre, over which the ice beside a centreline thins away.
const STEEP: [f64; 2] = [0.7, 1.2];
/// Ice thinner than this, in metres, thins twice as fast, so its edge is not ragged.
const MIN_ICE: f64 = 8.0;
/// The sea, and a lake deeper than this in metres, ends a Glacier; the ice of its front stands on a
/// bed no deeper than [`DEEPEST_METRES`].
const WATER_METRES: f64 = 10.0;
const DEEPEST_METRES: f64 = 60.0;
/// The top of the ice cliff above the water it ends in, in metres.
const CLIFF_METRES: f64 = 30.0;
/// Behind its front at water the ice climbs from that cliff to the ice on land: at `d` metres
/// its top may stand `CLIFF_METRES + FRONT_RISE * d / (1 - d / FRONT_REACH)` over the water, so
/// gently at first, steeper farther up, and without limit from [`FRONT_REACH`] on.
const FRONT_RISE: f64 = 0.12;
const FRONT_REACH: f64 = 700.0;
/// The ice left where the bed behind a front rises through that, in metres.
const FRONT_THICK: f64 = 15.0;
/// The lowest a height is kept under the ground, in metres: the margin is bent between the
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
        BRIDGE_KM.to_bits(),
        TRUNK_KM2.to_bits(),
        THICK[0].to_bits(),
        THICK[1].to_bits(),
        HALF_WIDTH[0].to_bits(),
        HALF_WIDTH[1].to_bits(),
        CROWN.to_bits(),
        MARGIN.to_bits(),
        SOFT_METRES.to_bits(),
        SHELF_METRES.to_bits(),
        EDGE_RISE.to_bits(),
        STEEP[0].to_bits(),
        STEEP[1].to_bits(),
        MIN_ICE.to_bits(),
        WATER_METRES.to_bits(),
        DEEPEST_METRES.to_bits(),
        CLIFF_METRES.to_bits(),
        FRONT_RISE.to_bits(),
        FRONT_REACH.to_bits(),
        FRONT_THICK.to_bits(),
        UNDER_METRES.to_bits(),
        SNOUT.to_bits(),
        RIM_METRES.to_bits(),
    ];
    numbers
        .into_iter()
        .chain(marks::numbers())
        .chain(cirques::numbers())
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
    /// Small Glaciers in cirques, apart from those above.
    pub cirques: usize,
    /// Lengths of stripes of rubble, and crevasses.
    pub stripes: usize,
    pub crevasses: usize,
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
    /// The snow line of each tile's blocks, in the same units, or [`BARE`].
    firn: Vec<i16>,
    /// The stripes of rubble and the crevasses.
    marks: Marks,
    /// The Planet's radius in metres.
    radius: f64,
}

fn tiles_along(size: u32) -> u32 {
    size.div_ceil(TILE)
}

/// The weights of a uniform cubic B-spline at `t` (0 to 1) past the second of four places.
fn spline(t: f64) -> [f64; 4] {
    let s = 1.0 - t;
    let middle = |t: f64| (3.0 * t * t * t - 6.0 * t * t + 4.0) / 6.0;
    [s * s * s / 6.0, middle(t), middle(s), t * t * t / 6.0]
}

/// A smooth curve from `p[1]` at 0 to `p[2]` at 1: a monotone cubic (Fritsch and Butland), so it
/// never goes past either, and its slope carries on into the next length's.
fn curve(p: [f64; 4], t: f64) -> f64 {
    let [before, rise, after] = [p[1] - p[0], p[2] - p[1], p[3] - p[2]];
    let slope = |u: f64, v: f64| {
        if u * v > 0.0 {
            2.0 * u * v / (u + v)
        } else {
            0.0
        }
    };
    let (from, to) = (slope(before, rise), slope(rise, after));
    p[1] + t * (from + t * (3.0 * rise - 2.0 * from - to + t * (from + to - 2.0 * rise)))
}

impl Glaciers {
    fn of_tiles(
        size: u32,
        radius: f64,
        numbers: Vec<u32>,
        tops: Vec<i16>,
        firn: Vec<i16>,
        marks: Marks,
    ) -> Glaciers {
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
            firn,
            marks,
            radius,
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
        4 * (self.index.len() + self.numbers.len())
            + 2 * (self.tops.len() + self.firn.len())
            + self.marks.bytes()
    }

    /// The Glaciers as the GPU pass of tile heights reads them (#562): the tiles along a face's
    /// side (0 if there is no ice), then for every tile its place among those with ice
    /// (`u32::MAX` if none), then those tiles, two tops a word, the first in the low half.
    pub(crate) fn words(&self) -> (u32, Vec<u32>) {
        if self.index.is_empty() {
            return (0, vec![0]);
        }
        let mut words = Vec::with_capacity(self.index.len() + self.tops.len() / 2);
        words.extend_from_slice(&self.index);
        let half = |top: i16| u32::from(top as u16);
        words.extend(
            (self.tops.as_chunks::<2>().0.iter()).map(|&[low, high]| half(low) | half(high) << 16),
        );
        (tiles_along(self.size), words)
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

    /// [`Glaciers::inside`] where `(i, j)` may be beyond the face's edge: across it, and at a
    /// cube corner the texel that is inside.
    fn beyond(&self, face: usize, i: i32, j: i32) -> Option<i16> {
        let last = self.size as i32 - 1;
        let (inner_i, inner_j) = (i.clamp(0, last), j.clamp(0, last));
        let (face, i, j) = match (i != inner_i, j != inner_j) {
            (false, false) | (true, true) => (face, inner_i as u32, inner_j as u32),
            _ => across(self.size, face, i, j),
        };
        self.inside(face, i, j)
    }

    /// The heights of the 4 by 4 texels from `(i, j)` of `face`, row by row, [`BARE`] where
    /// there is none; `None` if there is no ice anywhere, or if the tiles they are in have
    /// none (over a face's edge, `Some` of 16 [`BARE`] instead).
    #[inline]
    pub(crate) fn block(&self, face: usize, i: i32, j: i32) -> Option<[i16; 16]> {
        let (size, tile) = (self.size as i32, TILE as i32);
        if self.index.is_empty() {
            return None;
        }
        let mut block = [BARE; 16];
        if i >= 0 && j >= 0 && i + 3 < size && j + 3 < size {
            let n = tiles_along(self.size) as usize;
            let tile_at = |i: i32, j: i32| {
                self.index[face * n * n + (j / tile) as usize * n + (i / tile) as usize]
            };
            if i % tile <= tile - 4 && j % tile <= tile - 4 {
                // All in one tile, as most are.
                let at = tile_at(i, j);
                if at == u32::MAX {
                    return None;
                }
                let from = at as usize * AREA + ((j % tile) * tile + i % tile) as usize;
                for (row, out) in block.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    out.copy_from_slice(&self.tops[from + row * TILE as usize..][..4]);
                }
                return Some(block);
            }
            // Over a tile's line: each row is up to two pieces, of this tile and of the next.
            let first = (tile - i % tile).min(4) as usize;
            let mut some = false;
            for (y, out) in (j..).zip(block.as_chunks_mut::<4>().0) {
                let within = ((y % tile) * tile) as usize;
                let (head, rest) = out.split_at_mut(first);
                for (x, piece) in [(i, head), (i + first as i32, rest)] {
                    if piece.is_empty() {
                        continue;
                    }
                    let at = tile_at(x, y);
                    if at != u32::MAX {
                        let from = at as usize * AREA + within + (x % tile) as usize;
                        piece.copy_from_slice(&self.tops[from..][..piece.len()]);
                        some = true;
                    }
                }
            }
            return some.then_some(block);
        }
        for (k, top) in (0..).zip(&mut block) {
            *top = self.beyond(face, i + k % 4, j + k / 4).unwrap_or(BARE);
        }
        Some(block)
    }

    /// The top of the ice, in units of the map's elevation, in the cell of `face` from texel
    /// centre `(i, j)` at `(fx, fy)` in it: the mean of a [`curve`] along each row of the 4 by 4
    /// texels about the cell and one across the four of them, and of the same with rows and columns
    /// changed over. So it keeps every texel's height, ice one
    /// texel wide among them, has no crease at the texels' lines however steep, at every level,
    /// and is never over the highest of them. Where texels have no height, it covers where the
    /// cubic B-spline's weight of those that have one is more than half, so the ice's edge over
    /// water is a smooth line, and the others count as the B-spline's mean of those.
    #[inline]
    pub(super) fn sample(&self, face: usize, i: i32, j: i32, fx: f64, fy: f64) -> Option<f64> {
        if self.index.is_empty() {
            return None;
        }
        let block = self.block(face, i - 1, j - 1)?;
        let mut none = 0.0;
        if block.contains(&BARE) {
            if block == [BARE; 16] {
                return None;
            }
            let (across_x, across_y) = (spline(fx), spline(fy));
            let (mut sum, mut weight) = (0.0, 0.0);
            for (row, wy) in block.as_chunks::<4>().0.iter().zip(across_y) {
                for (&top, wx) in row.iter().zip(across_x) {
                    if top != BARE {
                        sum += f64::from(top) * (wx * wy);
                        weight += wx * wy;
                    }
                }
            }
            if weight <= 0.5 {
                return None;
            }
            none = sum / weight;
        }
        let height = |top: i16| if top == BARE { none } else { f64::from(top) };
        let rows: [[f64; 4]; 4] =
            std::array::from_fn(|y| std::array::from_fn(|x| height(block[y * 4 + x])));
        // Both ways round, so that a face whose axes are crosswise to its neighbour's reads the
        // same height at their edge.
        let rows_first = curve(rows.map(|row| curve(row, fx)), fy);
        let columns_first = curve(
            std::array::from_fn(|x| curve(rows.map(|row| row[x]), fy)),
            fx,
        );
        Some((rows_first + columns_first) * 0.5)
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

    /// The least top, in units of the map's elevation, over the texels `i0..=i1` by `j0..=j1` of
    /// `face` (which may reach beyond its edges): `None` if any of them has none. A
    /// [`Glaciers::sample`] in the cells between them is at least this, as each [`curve`] stays
    /// between the two texels it is between.
    pub(super) fn lowest(&self, face: usize, i: (i32, i32), j: (i32, i32)) -> Option<i16> {
        if self.index.is_empty() {
            return None;
        }
        let mut least = i16::MAX;
        for y in j.0..=j.1 {
            for x in i.0..=i.1 {
                least = least.min(self.beyond(face, x, y)?);
            }
        }
        Some(least)
    }

    /// The bytes of the cache file's section: the radius, the count of tiles, their numbers,
    /// their tops, their snow lines, and the marks.
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + self.bytes());
        out.extend_from_slice(&self.radius.to_le_bytes());
        out.extend_from_slice(&(self.numbers.len() as u32).to_le_bytes());
        out.extend(self.numbers.iter().flat_map(|n| n.to_le_bytes()));
        out.extend(self.tops.iter().flat_map(|t| t.to_le_bytes()));
        out.extend(self.firn.iter().flat_map(|t| t.to_le_bytes()));
        self.marks.encode(&mut out);
        out
    }

    /// The Glaciers of a map of `size` from [`Glaciers::encode`]'s bytes, if they are whole.
    pub(super) fn decode(size: u32, bytes: &[u8]) -> Option<Glaciers> {
        let radius = f64::from_le_bytes(bytes.get(..8)?.try_into().ok()?);
        let bytes = &bytes[8..];
        let count = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
        let n = tiles_along(size) as usize;
        let each = 4 + 2 * (AREA + marks::BLOCKS);
        if count > 6 * n * n || bytes.len() < 4 + count * each {
            return None;
        }
        let (tiles, rest) = bytes[4..].split_at(count * each);
        let marks = Marks::decode(rest, size, radius)?;
        let (numbers, heights) = tiles.split_at(4 * count);
        let (tops, firn) = heights.split_at(2 * AREA * count);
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
        let shorts = |bytes: &[u8]| {
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&b| i16::from_le_bytes(b))
                .collect()
        };
        Some(Glaciers::of_tiles(
            size,
            radius,
            numbers,
            shorts(tops),
            shorts(firn),
            marks,
        ))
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
    /// The past ice age's cirques.
    pub heads: &'a [Head],
    /// The seed of the marks' chances.
    pub seed: u64,
}

/// A node of a centreline: its place on the sphere in metres, the height of the ice's top there in
/// metres above the sea, its thickness and half width, and the height of its snow line.
#[derive(Clone, Copy)]
struct Node {
    at: [f64; 3],
    top: f64,
    thick: f64,
    half: f64,
    firn: f64,
}

/// A piece of a centreline, from `a` downstream to `b`, and the map texels under its ends.
#[derive(Clone, Copy)]
struct Segment {
    a: Node,
    b: Node,
    texels: [usize; 2],
    /// Whether its centreline ends at the sea or a lake.
    front: bool,
}

/// The most the ice may stand over the water it ends in, `d` metres from it, if it is near
/// enough to its front for any limit: see [`FRONT_RISE`].
fn front_limit(d: f64) -> Option<f64> {
    (d < FRONT_REACH).then(|| CLIFF_METRES + FRONT_RISE * d / (1.0 - d / FRONT_REACH))
}

/// The water texels along the shore that `ends_ice` within `margin` texels of the tile at
/// `(ti, tj)` of `face`, as their place on the sphere in metres and their level above the sea.
fn shore(
    land: &Land<'_>,
    ends_ice: &(dyn Fn(usize) -> bool + Sync),
    face: usize,
    (ti, tj): (u32, u32),
    margin: i32,
) -> Vec<([f64; 3], f64)> {
    let (size, s) = (land.size, land.size as usize);
    let at = |i: i32, j: i32| {
        let (face, i, j) = across(size, face, i, j);
        (face * s * s + j as usize * s + i as usize, face, i, j)
    };
    let mut found = Vec::new();
    let (x, y) = ((ti * TILE) as i32, (tj * TILE) as i32);
    for j in y - margin..y + TILE as i32 + margin {
        for i in x - margin..x + TILE as i32 + margin {
            let (texel, face, ci, cj) = at(i, j);
            let dry = |(i, j): (i32, i32)| !ends_ice(at(i, j).0);
            if ends_ice(texel)
                && [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)]
                    .into_iter()
                    .any(dry)
            {
                let level = water_over(&(land.texel)(texel)).unwrap_or(0);
                let p = super::centre(size, face, ci, cj).map(|c| c * land.radius);
                found.push((p, f64::from(level) / f64::from(ELEVATION_UNITS_PER_METRE)));
            }
        }
    }
    found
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
        heads,
        seed,
    } = land;
    let none = || {
        let marks = Marks::default();
        (
            Glaciers::of_tiles(size, radius, Vec::new(), Vec::new(), Vec::new(), marks),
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
    let mut steepest = vec![NONE; count];
    routing::receivers(&surface, grid, threads, &mut steepest);

    // The map's drainage: the texel a texel's water runs to, and the coarse texel of a texel.
    let fine = Grid::new(size);
    let downhill = |at: usize| {
        let slot = texel(at).receiver;
        let next = (slot != NO_RECEIVER).then(|| fine.neighbours(at)[usize::from(slot)]);
        next.filter(|&n| n != NONE).map(|n| n as usize)
    };
    let cell_of = |at: usize| {
        let (face, rest) = (at / (s * s), at % (s * s));
        face * c * c + rest / s / f * c + rest % s / f
    };
    // The coarse tree goes where the map's drainage goes: to the coarse texel that the path from
    // a coarse texel's lowest map texel first leaves it for, where that one is lower (so the tree
    // has no cycle).
    let mut receiver = vec![NONE; count];
    par_fill(&mut receiver, PIECE, threads, |t| {
        let mut at = low[t] as usize;
        for _ in 0..f * f {
            let Some(next) = downhill(at) else {
                break;
            };
            let cell = cell_of(next);
            if cell != t {
                let lower = surface[cell] < surface[t];
                if lower && grid.neighbours(t).contains(&(cell as u32)) {
                    return cell as u32;
                }
                break;
            }
            at = next;
        }
        steepest[t]
    });
    drop(steepest);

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
    // The sea, or a lake deep enough to end a Glacier.
    let ends_ice = |at: usize| {
        let t = texel(at);
        (t.lake == NO_LAKE && t.elevation < 0) || depth(at).is_some_and(|d| d > WATER_METRES)
    };
    let wet = |t: usize| ends_ice(low[t] as usize);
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
    let fed = |t: usize| q[t] >= least_q && !wet(t);
    // A Glacier is a flow that reaches `TRUNK_KM2` somewhere: it runs from its head, up the donor
    // that brings most of its snow, down to where it melts out. A side tongue that never reaches
    // that has no ice, so cold land is not striped.
    let trunk_q = of_km2(TRUNK_KM2) as i64;
    let trunk = |t: usize| q[t] >= trunk_q && fed(t);
    let mut donor = vec![NONE; count];
    par_fill(&mut donor, PIECE, threads, |t| {
        (grid.neighbours(t).into_iter())
            .filter(|&n| n != NONE && receiver[n as usize] == t as u32 && fed(n as usize))
            .max_by_key(|&n| (q[n as usize], std::cmp::Reverse(n)))
            .unwrap_or(NONE)
    });
    let runs: Vec<u32> = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        let mut out = Vec::new();
        for t in (piece * PIECE..((piece + 1) * PIECE).min(count)).filter(|&t| trunk(t)) {
            out.push(t as u32);
            // Above the highest trunk node of a stem: its head.
            if donor[t] == NONE || !trunk(donor[t] as usize) {
                let mut at = donor[t];
                while at != NONE {
                    out.push(at);
                    at = donor[at as usize];
                }
            }
            // Below the lowest: its tongue.
            let r = receiver[t];
            if r != NONE && !trunk(r as usize) {
                let mut at = r;
                while at != NONE && fed(at as usize) && !trunk(at as usize) {
                    out.push(at);
                    at = receiver[at as usize];
                }
            }
        }
        out
    })
    .concat();
    let mut glacier = vec![false; count];
    for t in runs {
        glacier[t as usize] = true;
    }
    let carved_ice = |t: usize| carved[t] && glacier[t];
    // Ice flows on through a reach the past ice age did not carve: the nodes of a short stretch
    // that the snow still feeds, between two carved ones down the tree.
    let bridge = (BRIDGE_KM * 1000.0 / step_m) as usize;
    let bridged: Vec<u32> = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        let mut out = Vec::new();
        let mut reach = Vec::new();
        for t in (piece * PIECE..((piece + 1) * PIECE).min(count)).filter(|&t| carved_ice(t)) {
            reach.clear();
            let mut at = receiver[t];
            while at != NONE && reach.len() <= bridge && fed(at as usize) {
                if carved[at as usize] {
                    out.extend_from_slice(&reach);
                    break;
                }
                reach.push(at);
                at = receiver[at as usize];
            }
        }
        out
    })
    .concat();
    let mut iced = vec![false; count];
    par_fill(&mut iced, PIECE, threads, carved_ice);
    for t in bridged {
        iced[t as usize] = true;
    }
    let ice = |t: usize| iced[t];
    let nodes: Vec<usize> = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        (piece * PIECE..((piece + 1) * PIECE).min(count))
            .filter(|&t| ice(t))
            .collect::<Vec<_>>()
    })
    .concat();
    if nodes.is_empty() && heads.is_empty() {
        return none();
    }

    let into_water = |t: usize| {
        let r = receiver[t];
        r != NONE && wet(r as usize)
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
            firn: 0.0,
        }
    };
    // The centreline from each node: along the map's drainage to the node downstream, or into the
    // water where that is what is downstream (ending at the shore it comes to), or a round end.
    let spacing = (f / 2).max(1);
    let line = |t: usize| {
        let at = low[t] as usize;
        let from = node(t);
        let r = receiver[t];
        let water = into_water(t);
        if r == NONE || !(water || ice(r as usize)) {
            let only = Segment {
                a: from,
                b: from,
                texels: [at, at],
                front: false,
            };
            return vec![only];
        }
        let r = r as usize;
        // The map texels of the drainage path to the node downstream, if it goes there.
        let mut path = vec![at];
        let mut here = at;
        let mut end = None;
        for _ in 0..4 * f {
            let Some(next) = downhill(here) else {
                break;
            };
            let cell = cell_of(next);
            here = next;
            if water && ends_ice(next) {
                end = Some(next);
                break;
            }
            if next == low[r] as usize || (!water && cell == r) {
                end = Some(low[r] as usize);
                break;
            }
            if cell != t && cell != r {
                break;
            }
            path.push(next);
        }
        let end = match end {
            Some(end) => end,
            None => {
                path.truncate(1);
                low[r] as usize
            }
        };
        let to = if water {
            let level = f64::from(water_over(&texel(end)).unwrap_or(0)) / per_metre;
            Node {
                at: up(end).map(|c| c * radius),
                top: level + CLIFF_METRES,
                thick: CLIFF_METRES,
                half: from.half,
                firn: 0.0,
            }
        } else {
            node(r)
        };
        let steps = path.len();
        let mut points = vec![(at, from)];
        for k in (spacing..steps).step_by(spacing) {
            let q = path[k];
            let u = k as f64 / steps as f64;
            let lerp = |a: f64, b: f64| a + (b - a) * u;
            let thick = lerp(from.thick, to.thick);
            // Over a step of the valley the ice lies on the ground it flows over.
            let floor = lerp(from.top - from.thick, to.top - to.thick)
                .max(f64::from(texel(q).elevation) / per_metre);
            points.push((
                q,
                Node {
                    at: up(q).map(|c| c * radius),
                    top: floor + thick,
                    thick,
                    half: lerp(from.half, to.half),
                    firn: 0.0,
                },
            ));
        }
        points.push((end, to));
        points
            .windows(2)
            .map(|w| Segment {
                a: w[0].1,
                b: w[1].1,
                texels: [w[0].0, w[1].0],
                front: water,
            })
            .collect()
    };
    let mut lines: Vec<Vec<Segment>> = par_pieces(nodes.len().div_ceil(256), threads, |p| {
        (p * 256..((p + 1) * 256).min(nodes.len()))
            .map(|k| line(nodes[k]))
            .collect::<Vec<_>>()
    })
    .into_iter()
    .flatten()
    .collect();

    // Each node's Glacier drains to one node: the end of its chain, found downstream first (a
    // receiver is never higher than what drains into it), with the length of the centreline down
    // to it.
    let mut order = nodes.clone();
    order.sort_unstable_by_key(|&t| (surface[t], t));
    let slot = |t: usize| nodes.binary_search(&t).ok();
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
            let gone: f64 = lines[k]
                .iter()
                .map(|piece| {
                    let (a, b) = (piece.a.at, piece.b.at);
                    (0..3)
                        .map(|n| (a[n] - b[n]) * (a[n] - b[n]))
                        .sum::<f64>()
                        .sqrt()
                })
                .sum();
            down[k] = down[r] + gone;
        }
    }
    // The snow line of a Glacier: part of the way from its end up to its head.
    let mut head_top = vec![f64::NEG_INFINITY; nodes.len()];
    for (k, line) in lines.iter().enumerate() {
        let e = slot(end[k]).expect("an end is a node");
        head_top[e] = head_top[e].max(line[0].a.top);
    }
    for (k, line) in lines.iter_mut().enumerate() {
        let e = slot(end[k]).expect("an end is a node");
        let low = node(end[k]).top;
        let firn = low + marks::FIRN * (head_top[e] - low).max(0.0);
        for piece in line {
            piece.a.firn = firn;
            piece.b.firn = firn;
        }
    }
    // Where each centreline that ends at water comes to it, and its half width there.
    let fronts: Vec<([f64; 3], f64)> = (lines.iter())
        .filter_map(|line| line.last().filter(|piece| piece.front))
        .map(|piece| (piece.b.at, piece.b.half))
        .collect();
    let valleys: Vec<[f64; 3]> = (lines.iter())
        .flat_map(|line| line.iter().map(|piece| piece.a.at))
        .collect();
    let cirques = cirques::choose(land, heads, &valleys, marks::FIRN);
    // The valleys' pieces, then the cirques', whose ice has a shape of its own.
    let mut pieces: Vec<Segment> = lines.iter().flatten().copied().collect();
    let valley_pieces = pieces.len();
    pieces.extend(cirques.iter().map(|c| c.segment));

    // The stripes of rubble and the crevasses.
    let reaches: Vec<marks::Reach<'_>> = (0..nodes.len())
        .map(|k| {
            let t = nodes[k];
            let mut donors: Vec<(usize, i64)> = (grid.neighbours(t).into_iter())
                .filter(|&n| n != NONE && receiver[n as usize] == t as u32)
                .filter_map(|n| slot(n as usize).map(|d| (d, q[n as usize])))
                .collect();
            donors.sort_unstable_by_key(|&(d, q)| (std::cmp::Reverse(q), d));
            let r = receiver[t];
            marks::Reach {
                id: t,
                line: &lines[k],
                next: (r != NONE).then(|| slot(r as usize)).flatten(),
                donors,
            }
        })
        .collect();
    // Each node's stripes, and its crevasses with the ice and the number of the node.
    type Marked = (Vec<Stripe>, Vec<(i64, usize, Crevasse)>);
    let marked: Vec<Marked> = par_pieces(nodes.len().div_ceil(256), threads, |p| {
        let (mut stripes, mut crevasses) = Marked::default();
        for (k, &t) in nodes.iter().enumerate().skip(p * 256).take(256) {
            stripes.extend(marks::stripes(&reaches, k));
            let found = marks::crevasses(&reaches, k, seed);
            crevasses.extend(found.into_iter().map(|c| (q[t], t, c)));
        }
        (stripes, crevasses)
    });
    let stripes: Vec<Stripe> = marked.iter().flat_map(|m| m.0.iter().copied()).collect();
    let found: Vec<_> = marked.iter().flat_map(|m| m.1.iter().copied()).collect();
    let mut crevasses = marks::uncrossed(&found);
    drop((marked, found));
    drop(reaches);
    // A cirque's Glacier has its crevasse at its head, where it parts from the headwall.
    for (k, cirque) in cirques.iter().enumerate() {
        let (a, b) = (cirque.segment.a, cirque.segment.b);
        let flow: [f64; 3] = std::array::from_fn(|n| b.at[n] - a.at[n]);
        let middle: [f64; 3] = std::array::from_fn(|n| a.at[n] + flow[n] * 0.3);
        let length = flow.iter().map(|c| c * c).sum::<f64>().sqrt();
        if length > 0.0 {
            let flow = flow.map(|c| c / length);
            crevasses.push(marks::crevasse(seed ^ k as u64, middle, flow, a.half));
        }
    }

    // The tiles each piece reaches.
    let texel_m = step_m / f as f64;
    let along = tiles_along(size);
    let reach = |n: &Node| n.half + n.thick / MARGIN + UNDER_METRES / MARGIN;
    let touched: Vec<Vec<(u32, u32)>> = par_pieces(pieces.len().div_ceil(256), threads, |p| {
        let mut out = Vec::new();
        for (k, &Segment { a, b, texels, .. }) in pieces.iter().enumerate().skip(p * 256).take(256)
        {
            for (at, end) in texels.into_iter().zip([a, b]) {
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
        let mut firn = vec![f32::NAN; AREA];
        let mut covered = 0u32;
        // The elevation of the texel `(i, j)`, which may be one beyond the face, in metres.
        let height = |i: i32, j: i32| {
            let (face, i, j) = across(size, face as usize, i, j);
            let at = face * s * s + j as usize * s + i as usize;
            f64::from(texel(at).elevation) / per_metre
        };
        // Each covering piece's height at a texel and its weight.
        let mut heights = Vec::new();
        // The fronts at water near enough to hold this tile's ice down, and then the shore.
        let middle = {
            let (face, i, j) = across(
                size,
                face as usize,
                (ti * TILE + TILE / 2) as i32,
                (tj * TILE + TILE / 2) as i32,
            );
            super::centre(size, face, i, j).map(|c| c * radius)
        };
        let apart = |a: [f64; 3], b: [f64; 3]| {
            (0..3)
                .map(|n| (a[n] - b[n]) * (a[n] - b[n]))
                .sum::<f64>()
                .sqrt()
        };
        let near: Vec<([f64; 3], f64)> = (fronts.iter().copied())
            .filter(|&(at, half)| {
                apart(at, middle) < half + FRONT_REACH + f64::from(TILE) * texel_m
            })
            .collect();
        let shore = if near.is_empty() {
            Vec::new()
        } else {
            // Texels are narrower towards a face's corners.
            let margin = (FRONT_REACH / texel_m * 1.5) as i32 + 1;
            shore(land, &ends_ice, face as usize, (ti, tj), margin)
        };
        for y in 0..TILE {
            for x in 0..TILE {
                let (i, j) = (ti * TILE + x, tj * TILE + y);
                if i >= size || j >= size {
                    continue;
                }
                let at = face as usize * s * s + j as usize * s + i as usize;
                let p = super::centre(size, face as usize, i, j).map(|c| c * radius);
                let ground = texel(at);
                let elevation = f64::from(ground.elevation) / per_metre;
                let water = water_over(&ground).map(|level| f64::from(level) / per_metre);
                let at_water = ends_ice(at);
                // The top and the snow line of a cirque's Glacier here, if one reaches here.
                let mut bowl: Option<(f64, f64)> = None;
                // The mean of the pieces' tops by nearness, the most the ice may stand over the
                // ground here (and on a steep slope, by its centreline), and whether this is in
                // the front of a Glacier at water.
                let (mut sum, mut weight) = (0.0, 0.0);
                let (mut cap, mut core) = (f64::NEG_INFINITY, 0.0f64);
                let mut front = false;
                let mut snow = 0.0;
                heights.clear();
                for &k in list {
                    let piece = &pieces[k as usize];
                    let (a, b) = (piece.a, piece.b);
                    if k as usize >= valley_pieces {
                        let top = cirques::top(piece, p, elevation).filter(|_| !at_water);
                        if let Some(top) = top.filter(|&t| bowl.is_none_or(|(b, _)| t > b)) {
                            bowl = Some((top, a.firn));
                        }
                        continue;
                    }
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
                    let d2 = dot(off, off);
                    let lerp = |u: f64, v: f64| u + (v - u) * t;
                    let (thick, half) = (lerp(a.thick, b.thick), lerp(a.half, b.half));
                    let far = half + (thick + UNDER_METRES) / MARGIN;
                    if d2 >= far * far {
                        continue;
                    }
                    let d = d2.sqrt();
                    let fade = 1.0 - d2 / (far * far);
                    let close = d2 + SOFT_METRES * SOFT_METRES;
                    let w = fade * fade * fade / (close * close);
                    let across = (d / half).min(1.0);
                    let here = lerp(a.top, b.top)
                        - CROWN * thick * across * across
                        - MARGIN * (d - half).max(0.0);
                    heights.push((here, w));
                    weight += w;
                    snow += w * lerp(a.firn, b.firn);
                    let rise = (EDGE_RISE * (half + thick / MARGIN - d)).min(1.2 * thick);
                    cap = cap.max(rise);
                    core = core.max(rise * (1.0 - across));
                    front |= piece.front && d < half;
                }
                // The top of the valleys' Glaciers here.
                let mut valley = None;
                let dry_or_front =
                    !at_water || (front && water.is_none_or(|w| w - elevation <= DEEPEST_METRES));
                if weight > 0.0 {
                    firn[(y * TILE + x) as usize] = (snow / weight * per_metre) as f32;
                }
                if weight > 0.0 && dry_or_front {
                    let highest = heights
                        .iter()
                        .map(|h| h.0)
                        .fold(f64::NEG_INFINITY, f64::max);
                    for &(here, w) in &heights {
                        sum += w * here.max(highest - SHELF_METRES);
                    }
                    // The ice beside a centreline does not hold on a steep slope.
                    let (i, j) = (i as i32, j as i32);
                    let (east, north) = (
                        height(i + 1, j) - height(i - 1, j),
                        height(i, j + 1) - height(i, j - 1),
                    );
                    let slope = (east * east + north * north).sqrt() / (2.0 * texel_m);
                    let steep = ((slope - STEEP[0]) / (STEEP[1] - STEEP[0])).clamp(0.0, 1.0);
                    let cap = cap + (core - cap) * steep;
                    let base = elevation.max(water.unwrap_or(elevation));
                    let mut top = (sum / weight).min(base + cap - RIM_METRES);
                    if top - base < MIN_ICE {
                        top -= MIN_ICE - (top - base);
                    }
                    if let Some(water) = water.filter(|_| at_water) {
                        // One clean cliff at the water.
                        top = top.clamp(water + 20.0, water + 40.0);
                    } else if !near.is_empty() {
                        // And the land ice comes down to it on a slope: by the distance to the
                        // water, and no nearer than to the end of a centreline there, so a lake
                        // the ice only passes does not hold it down.
                        let from_front = near
                            .iter()
                            .map(|&(at, half)| apart(at, p) - half)
                            .fold(f64::INFINITY, f64::min);
                        let limit = shore
                            .iter()
                            .filter_map(|&(at, level)| {
                                Some(level + front_limit(apart(at, p).max(from_front))?)
                            })
                            .fold(f64::INFINITY, f64::min);
                        top = top.min(limit.max(elevation + FRONT_THICK));
                    }
                    valley = Some(top);
                }
                let top = match (valley, bowl) {
                    (Some(valley), Some((bowl, line))) if bowl > valley => {
                        firn[(y * TILE + x) as usize] = (line * per_metre) as f32;
                        bowl
                    }
                    (None, Some((bowl, line))) => {
                        firn[(y * TILE + x) as usize] = (line * per_metre) as f32;
                        bowl
                    }
                    (Some(valley), _) => valley,
                    (None, None) => continue,
                };
                // Every texel a piece reaches keeps a height, under the ground where there is no
                // ice: a corner with none would end the ice beside it in a step.
                let top = top.max(elevation - UNDER_METRES);
                let units = (top * per_metre + 0.5).floor() as i16;
                covered += u32::from(units > ground.elevation);
                tops[(y * TILE + x) as usize] = units;
            }
        }
        (covered, tops, marks::blocks_of(&firn))
    });

    let mut numbers = Vec::new();
    let mut tops = Vec::new();
    let mut firn = Vec::new();
    let mut covered = 0u64;
    for ((tile, _), (ice_texels, tile_tops, blocks)) in lists.iter().zip(made) {
        if ice_texels > 0 {
            covered += u64::from(ice_texels);
            numbers.push(*tile);
            tops.extend_from_slice(&tile_tops);
            firn.extend_from_slice(&blocks);
        }
    }

    let mut report = GlacierReport {
        area_km2: covered as f64 * (texel_m * texel_m) / 1e6,
        longest_km: down.iter().copied().fold(0.0, f64::max) / 1000.0,
        lowest_tongue_m: f64::INFINITY,
        its_snowline_m: f64::NEG_INFINITY,
        cirques: cirques.len(),
        stripes: stripes.len(),
        crevasses: crevasses.len(),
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
    let bowls = cirques.iter().map(cirques::Cirque::bowl).collect();
    let marks = Marks::new(stripes, crevasses, bowls, size, radius);
    (
        Glaciers::of_tiles(size, radius, numbers, tops, firn, marks),
        report,
    )
}

/// A point as one face names it: `(face, x, y)`.
#[cfg(test)]
pub(crate) type EdgePoint = (usize, f64, f64);

/// The points of every edge of the cube of a map of `size`, `per_edge` + 1 along each, as each of
/// the two faces that share the edge names them: `(face, x, y)` in texels, texel `(i, j)` covering
/// `i <= x < i + 1`. And whether the two faces run their axes crosswise there.
#[cfg(test)]
pub(crate) fn edge_pairs(size: u32, per_edge: u32) -> Vec<([EdgePoint; 2], bool)> {
    let far = f64::from(size);
    let dot = |a: [i8; 3], b: [i8; 3]| (0..3).map(|k| i32::from(a[k] * b[k])).sum::<i32>();
    let mut pairs = Vec::new();
    for face in 0..6 {
        for side in 0..4 {
            let [n, u, v] = super::FACES[face];
            // The axis of this face that runs along the edge: j on an edge in i.
            let kept = if side < 2 { v } else { u };
            let edge = if side % 2 == 0 { 0 } else { size - 1 };
            let (i, j) = if side < 2 { (edge, 0) } else { (0, edge) };
            let next = super::step(size, face, i, j, side).0;
            // Each edge once.
            if next < face {
                continue;
            }
            let [_, next_u, next_v] = super::FACES[next];
            let crosswise = (dot(next_u, kept) != 0) == (side < 2);
            for k in 0..=per_edge {
                let t = far * f64::from(k) / f64::from(per_edge);
                let across = f64::from(edge) + f64::from(side as u32 % 2);
                let here = if side < 2 { (across, t) } else { (t, across) };
                let along = |axis: [i8; 3]| match dot(axis, kept) {
                    0 if dot(axis, n) > 0 => far,
                    0 => 0.0,
                    d if d > 0 => t,
                    _ => far - t,
                };
                pairs.push((
                    [(face, here.0, here.1), (next, along(next_u), along(next_v))],
                    crosswise,
                ));
            }
        }
    }
    pairs
}

/// The texel `(i, j)` of `face` where either may be far beyond the face's edge: across the edge,
/// near enough for the tiles a piece of ice reaches.
fn across(size: u32, face: usize, i: i32, j: i32) -> (usize, u32, u32) {
    let last = size as i32 - 1;
    let (ci, cj) = (i.clamp(0, last), j.clamp(0, last));
    let over_i = i - ci;
    let over_j = j - cj;
    if over_i == 0 && over_j == 0 {
        return (face, ci as u32, cj as u32);
    }
    let (side, over) = if over_i.abs() >= over_j.abs() {
        (usize::from(over_i > 0), over_i.unsigned_abs())
    } else {
        (2 + usize::from(over_j > 0), over_j.unsigned_abs())
    };
    // One step over the edge, then straight on, away from the edge: along the axis of the new face
    // that points back along the normal of the face we came from, so that the edge is at its far
    // end. The two faces' texel numbers can not be compared (their axes differ).
    let (next, a, b) = super::step(size, face, ci as u32, cj as u32, side);
    let [normal, ..] = super::FACES[face];
    let [_, u, v] = super::FACES[next];
    let deeper = (over - 1).min(size - 1);
    let onward = |coordinate: u32, axis: [i8; 3]| {
        let towards: i32 = (0..3).map(|k| i32::from(axis[k] * normal[k])).sum();
        match towards {
            1 => coordinate - deeper,
            -1 => coordinate + deeper,
            _ => coordinate,
        }
    };
    (next, onward(a, u), onward(b, v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_map::{TEST_RADIUS, WorldMap};

    /// One tile of a face, its texels as high as `top` says.
    fn one_tile(top: impl Fn(u32, u32) -> i16) -> Glaciers {
        let tops = (0..AREA as u32).map(|k| top(k % TILE, k / TILE)).collect();
        let firn = vec![BARE; marks::BLOCKS];
        let marks = Marks::default();
        Glaciers::of_tiles(TILE, 100_000.0, vec![0], tops, firn, marks)
    }

    #[test]
    fn the_ice_is_a_smooth_curve_across_the_texels_and_never_over_the_highest() {
        // A steep step in the heights, which bilinear sampling would draw as three flat facets.
        let glaciers = one_tile(|i, _| if i < 10 { 0 } else { 400 });
        let at = |x: f64| {
            let i = x.floor();
            glaciers
                .sample(0, i as i32, 8, x - i, 0.3)
                .expect("ice here")
        };
        let mut before = 0.0;
        for k in 0..1200 {
            let x = 3.0 + f64::from(k) / 100.0;
            let (here, next) = (at(x), at(x + 0.01));
            let slope = next - here;
            assert!((0.0..=400.0 + 1e-9).contains(&here), "{x}: {here}");
            assert!(slope >= -1e-9, "{x} falls");
            // No crease: the slope changes a little at a time, at the texels' lines too.
            assert!(
                k == 0 || (slope - before).abs() < 0.3,
                "{x}: {before} {slope}"
            );
            before = slope;
        }
        // Ice one texel wide, in a margin well under the ground, keeps its height.
        let ridge = one_tile(|i, _| if i == 10 { 40 } else { -120 });
        assert_eq!(ridge.sample(0, 10, 8, 0.0, 0.3), Some(40.0));
        // A plane stays that plane, and ground with no heights about it has none.
        let glaciers = one_tile(|i, j| (i * 30 + j * 20) as i16);
        let sampled = glaciers.sample(0, 9, 12, 0.25, 0.75).expect("ice here");
        assert!((sampled - (9.25 * 30.0 + 12.75 * 20.0)).abs() < 1e-9);
        let bare = one_tile(|i, _| if i < 10 { 50 } else { BARE });
        assert!(bare.sample(0, 6, 8, 0.5, 0.5).is_some());
        assert_eq!(bare.sample(0, 12, 8, 0.5, 0.5), None);
    }

    /// [`Glaciers::block`] leaves out texels only where reading each of them gives no ice.
    #[test]
    fn a_block_is_its_sixteen_texels_on_every_tile_line_and_face_edge() {
        // Three tiles along a face, a third of them with ice, its texels partly bare.
        let size = 3 * TILE;
        let numbers: Vec<u32> = (0..54).filter(|n| n % 3 == 0 || *n == 4).collect();
        let tops = (0..numbers.len() * AREA)
            .map(|k| if k % 7 == 0 { BARE } else { (k % 911) as i16 })
            .collect();
        let firn = vec![BARE; numbers.len() * marks::BLOCKS];
        let glaciers = Glaciers::of_tiles(size, 100_000.0, numbers, tops, firn, Marks::default());
        let (mut none, mut some) = (0, 0);
        for face in 0..6 {
            for j in -3..size as i32 {
                for i in -3..size as i32 {
                    let texels: [i16; 16] = std::array::from_fn(|k| {
                        let (di, dj) = (k as i32 % 4, k as i32 / 4);
                        glaciers.beyond(face, i + di, j + dj).unwrap_or(BARE)
                    });
                    match glaciers.block(face, i, j) {
                        Some(block) => {
                            assert_eq!(block, texels, "{face} {i} {j}");
                            some += 1;
                        }
                        None => {
                            assert_eq!(texels, [BARE; 16], "{face} {i} {j}");
                            none += 1;
                        }
                    }
                }
            }
        }
        assert!(none > 10_000 && some > 10_000, "{none} {some}");
    }

    /// The ice has no step where one face of the cube meets the next: an edge point read from
    /// either face has one height, whether or not their axes run the same way there.
    #[test]
    fn the_ice_has_one_height_from_both_faces_of_an_edge() {
        for (seed, size) in [(3, 256), (4, 256)] {
            let (map, _) = WorldMap::with_threads(seed, size, TEST_RADIUS, machine::threads());
            let glaciers = map.glaciers();
            let top = |(face, x, y): (usize, f64, f64)| {
                let (x, y) = (x - 0.5, y - 0.5);
                let (i, j) = (x.floor(), y.floor());
                glaciers.sample(face, i as i32, j as i32, x - i, y - j)
            };
            // The most the two differ by in Voxels, edges whose axes run alike and crosswise.
            let mut worst = [0.0_f64; 2];
            let mut iced = [0; 2];
            for ([here, there], crosswise) in edge_pairs(size, 16 * size) {
                // Ice on one side only is left out: on the line where half the weight is bare,
                // rounding decides. The whole numbers have their own test in `heights`.
                if let (Some(a), Some(b)) = (top(here), top(there)) {
                    let way = usize::from(crosswise);
                    worst[way] = worst[way].max((a - b).abs() * 5.0);
                    iced[way] += 1;
                }
            }
            assert!(
                iced.iter().all(|&n| n > 200),
                "seed {seed}: {iced:?} points"
            );
            assert!(
                worst.iter().all(|&w| w < 0.001),
                "seed {seed}: a step of {worst:?} Voxels (alike, crosswise)"
            );
        }
    }

    /// Behind a front at water the ice comes down to the cliff on a slope, with no wall.
    #[test]
    fn the_ice_behind_a_front_at_water_stands_no_higher_than_its_ramp() {
        let (map, _) = WorldMap::with_threads(0x2a, 512, 1_000_000, machine::threads());
        let glaciers = map.glaciers();
        let per_metre = f64::from(ELEVATION_UNITS_PER_METRE);
        let size = glaciers.size;
        let tops: BTreeMap<(usize, u32, u32), i16> = glaciers
            .texels()
            .map(|(face, i, j, top)| ((face, i, j), top))
            .collect();
        let ends_ice = |t: &Texel| {
            (t.lake == NO_LAKE && t.elevation < 0)
                || water_over(t)
                    .is_some_and(|level| f64::from(level - t.elevation) / per_metre > WATER_METRES)
        };
        let mut shores = 0;
        for (&(face, i, j), &top) in &tops {
            let land = map.texel(face, i, j);
            if ends_ice(&land) || top <= land.elevation {
                continue;
            }
            for side in 0..4 {
                let (f, x, y) = super::super::step(size, face, i, j, side);
                let water = map.texel(f, x, y);
                let front = tops.get(&(f, x, y));
                let Some(level) = water_over(&water).filter(|_| ends_ice(&water)) else {
                    continue;
                };
                // Only a front: ice stands in the water here.
                if front.is_none_or(|&t| t <= level) {
                    continue;
                }
                shores += 1;
                let at = |f, x, y| {
                    let d = super::super::centre(size, f, x, y);
                    d.map(|c| c * glaciers.radius)
                };
                let (a, b) = (at(face, i, j), at(f, x, y));
                let apart = (0..3)
                    .map(|n| (a[n] - b[n]) * (a[n] - b[n]))
                    .sum::<f64>()
                    .sqrt();
                // The nearest water may be a little farther than this neighbour's ramp says,
                // where no centreline ends near it.
                let limit = front_limit(apart * 1.5).expect("a neighbour is near");
                let most = (f64::from(level) / per_metre + limit)
                    .max(f64::from(land.elevation) / per_metre + FRONT_THICK);
                let top = f64::from(top) / per_metre;
                assert!(top <= most + 1.0, "{face} {i} {j}: {top} over {most}");
            }
        }
        assert!(shores > 0, "no front at water to look at");
    }
}
