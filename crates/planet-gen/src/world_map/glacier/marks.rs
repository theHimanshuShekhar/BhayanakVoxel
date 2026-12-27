//! What a Glacier's surface shows (#418, slice 3b): where its snow ends, its stripes of rubble
//! and its crevasses. All are worked out from the centrelines when the map is built, and asked
//! Voxel by Voxel at a place of the map (after the warp, as the ice's height is).
//!
//! - **The snow line** of a Glacier is [`FIRN`] of the way from the top of its end to the top of
//!   its head. It is kept on blocks of [`BLOCK`] texels and ragged by noise where it is drawn.
//! - **Stripes**: where two Glaciers join, the rubble of their sides runs on down the middle, as
//!   far to the side as the smaller one's share of the ice, widening and thinning as it goes. No
//!   stripe stops short on the ice: it starts broken up, thin and sparse, and runs on to the
//!   Glacier's end, or breaks up again where it has run its full length. The rubble along the
//!   edges needs nothing kept: it is where the ice is thin.
//! - **Crevasses**: arcs across the flow, in groups where the bed steepens or the flow bends. Where
//!   the groups of two branches would cross, the smaller branch's are dropped.
//!
//! A centreline follows the map's drainage from texel to texel, so what is drawn along the flow
//! follows a smoothed [`course`] of it.

use super::{BARE, Glaciers, Segment, TILE, across, tiles_along};
use crate::value_noise;

/// Texels along the side of a block of the snow line.
pub(super) const BLOCK: u32 = 8;
/// Blocks of a tile.
pub(super) const BLOCKS: usize = ((TILE / BLOCK) * (TILE / BLOCK)) as usize;
/// The share of a Glacier's height, from its end to its head, below its snow line.
pub(super) const FIRN: f64 = 0.45;
/// How far a stripe of rubble runs below the joining that made it, at most, in metres.
const STRIPE_METRES: f64 = 2500.0;
/// The least share of the ice a joining Glacier brings to leave a stripe.
const STRIPE_SHARE: f64 = 0.08;
/// The half width of a stripe, in metres: the least, and what the share adds.
const STRIPE_HALF: [f64; 2] = [2.0, 8.0];
/// The most a stripe moves to the side for each metre down the line, where the ice widens,
/// narrows or is joined; and the metres to each side that its direction is taken over.
const STRIPE_SLANT: f64 = 0.15;
const STRIPE_SMOOTH: f64 = 120.0;
/// How much wider a stripe is after [`STRIPE_METRES`] than at its start, and the share of its
/// rubble that is gone there.
const STRIPE_WIDEN: f64 = 0.8;
const STRIPE_FADE: f64 = 0.45;
/// The metres over which a stripe breaks up, at its start and where it has run its full length:
/// the share of its half width left at the very end, and of its rubble gone there.
const BREAK_METRES: f64 = 400.0;
const BROKEN_HALF: f64 = 0.35;
const BROKEN_FADE: f64 = 0.75;
/// Metres between the places of a smoothed course, and to each side that one is smoothed over.
const SMOOTH_STEP: f64 = 8.0;
const SMOOTH_METRES: f64 = 200.0;
/// The places of a course from one end of a length of stripe to the other.
const STRIPE_EVERY: usize = 3;
/// The metres kept between two crevasses of different branches, beyond their own half widths.
const CLEAR_METRES: f64 = 4.0;
/// The share of the snow line's noise on a cirque's Glacier, which is small beside a valley's.
pub(crate) const BOWL_SNOW_NOISE: f64 = 0.2;
/// The steepening of the bed (metres a metre, from one stretch to the next), the slope, and the
/// cosine of the bend that open a group of crevasses.
const STEEPENS: f64 = 0.06;
const STEEP_BED: f64 = 0.3;
const BENDS: f64 = 0.86;
/// The least thickness of ice under a group, in metres.
const GROUP_THICK: f64 = 25.0;
/// The part of a hundred such places that have a group.
const GROUPS_IN_100: u64 = 70;
/// The crevasses of a group, the metres from one to the next, their half width and their depth:
/// the least, and what chance adds.
const GROUP: [u64; 2] = [3, 4];
const APART: [f64; 2] = [9.0, 12.0];
const HALF_GAP: [f64; 2] = [0.25, 0.75];
const DEPTH: [f64; 2] = [3.0, 7.0];
/// A crevasse's half length and the most it lies to the side of the centreline, as shares of the
/// Glacier's half width: so it stays in the middle two thirds.
const HALF_LENGTH: [f64; 2] = [0.22, 0.25];
const ASIDE: f64 = 0.18;

/// The least ice left under a crevasse, in metres: it never reaches the ground.
pub(crate) const KEEP_UNDER: f64 = 3.0;
/// The least ice in a column for a crevasse to be in it, in metres: none at the body's edge.
pub(crate) const THICK_UNDER: f64 = 8.0;
/// The deepest a crevasse goes below the ice's top, in metres.
pub(crate) const DEEPEST: f64 = DEPTH[0] + DEPTH[1];

/// Numbers that change what is made, for the cache key.
pub(super) fn numbers() -> [u64; 31] {
    [
        4, // the layout of the section, and of how the ice and its marks are worked out
        BREAK_METRES.to_bits(),
        BROKEN_HALF.to_bits(),
        BROKEN_FADE.to_bits(),
        STRIPE_WIDEN.to_bits(),
        STRIPE_FADE.to_bits(),
        SMOOTH_STEP.to_bits(),
        SMOOTH_METRES.to_bits(),
        STRIPE_EVERY as u64,
        CLEAR_METRES.to_bits(),
        BOWL_SNOW_NOISE.to_bits(),
        u64::from(BLOCK),
        FIRN.to_bits(),
        STRIPE_METRES.to_bits(),
        STRIPE_SHARE.to_bits(),
        STRIPE_HALF[0].to_bits() ^ STRIPE_HALF[1].to_bits().rotate_left(1),
        STEEPENS.to_bits(),
        STEEP_BED.to_bits(),
        BENDS.to_bits(),
        GROUP_THICK.to_bits(),
        GROUPS_IN_100,
        GROUP[0] ^ GROUP[1] << 8,
        APART[0].to_bits() ^ APART[1].to_bits().rotate_left(1),
        HALF_GAP[0].to_bits() ^ HALF_GAP[1].to_bits().rotate_left(1),
        DEPTH[0].to_bits() ^ DEPTH[1].to_bits().rotate_left(1),
        HALF_LENGTH[0].to_bits() ^ HALF_LENGTH[1].to_bits().rotate_left(1),
        ASIDE.to_bits(),
        KEEP_UNDER.to_bits(),
        THICK_UNDER.to_bits(),
        STRIPE_SLANT.to_bits(),
        STRIPE_SMOOTH.to_bits(),
    ]
}

/// A length of a stripe of rubble: its ends in metres from the Planet's centre, on the sphere of
/// the map, its half width in metres, and the share of its rubble that is gone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stripe {
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub half: f32,
    pub fade: f32,
}

/// The ground of a cirque's Glacier: its middle (metres, on the sphere of the map) and how far it
/// reaches from there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bowl {
    pub at: [f32; 3],
    pub radius: f32,
}

/// A crevasse: an arc across the flow, with its middle at `at` (metres, on the sphere of the map),
/// running `half_length` each way along the unit vector `along`, its ends bowed `bow` metres
/// downstream (negative: upstream, so the arc is convex downstream). It is `2 * half_gap` wide at
/// the top and `depth` deep, in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crevasse {
    pub at: [f32; 3],
    pub along: [f32; 3],
    pub half_length: f32,
    pub half_gap: f32,
    pub depth: f32,
    pub bow: f32,
}

type V = [f64; 3];

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add_scaled(a: V, b: V, s: f64) -> V {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}

fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: V) -> V {
    let length = dot(a, a).sqrt();
    if length > 0.0 {
        a.map(|c| c / length)
    } else {
        [0.0; 3]
    }
}

fn wide(a: [f32; 3]) -> V {
    a.map(f64::from)
}

fn narrow(a: V) -> [f32; 3] {
    a.map(|c| c as f32)
}

impl Stripe {
    /// The metres from `p`, a place on the map's sphere, to the stripe's middle line, less its
    /// half width.
    fn past(&self, p: V) -> f64 {
        let (a, b) = (wide(self.a), wide(self.b));
        let ab = sub(b, a);
        let ap = sub(p, a);
        let length = dot(ab, ab);
        let t = if length > 0.0 {
            (dot(ap, ab) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let off = add_scaled(ap, ab, -t);
        dot(off, off).sqrt() - f64::from(self.half)
    }

    fn middle_and_reach(&self) -> (V, f64) {
        let (a, b) = (wide(self.a), wide(self.b));
        let middle = add_scaled(a, sub(b, a), 0.5);
        let half = dot(sub(b, a), sub(b, a)).sqrt() / 2.0;
        // The noise of the edge of a stripe moves it by up to half its half width and a metre.
        (middle, half + 1.5 * f64::from(self.half) + 6.0)
    }
}

impl Bowl {
    fn middle_and_reach(&self) -> (V, f64) {
        (wide(self.at), f64::from(self.radius))
    }
}

impl Crevasse {
    /// Whether the point of a Voxel is in this crevasse: `p` on the map's sphere, `below` metres
    /// under the ice's top, in a column `thick` metres thick; `shrink` metres is what a coarse
    /// Voxel takes from every side of a hollow, as it does of a cave ([`crate::formation`]).
    pub fn holds(&self, p: V, below: f64, thick: f64, shrink: f64) -> bool {
        let at = wide(self.at);
        let along = wide(self.along);
        let rel = sub(p, at);
        let u = dot(rel, along) / f64::from(self.half_length);
        if u.abs() >= 1.0 {
            return false;
        }
        let u2 = u * u;
        // Shallower towards its ends, and never near the ground.
        let depth = (f64::from(self.depth) * (1.0 - 0.6 * u2)).min(thick - KEEP_UNDER);
        if below + shrink >= depth {
            return false;
        }
        let flow = unit(cross(at, along));
        let off = dot(rel, flow) - f64::from(self.bow) * u2;
        // Narrower towards its ends and towards its floor.
        let gap = f64::from(self.half_gap) * (1.0 - u2 * u2) * (1.0 - 0.6 * below / depth);
        off.abs() + shrink < gap
    }

    fn middle_and_reach(&self) -> (V, f64) {
        let reach = f64::from(self.half_length) + f64::from(self.bow.abs() + self.half_gap);
        (wide(self.at), reach)
    }
}

/// Items on the map, listed by the tiles they reach.
#[derive(Clone, Debug, PartialEq)]
pub struct ByTile<T> {
    pub items: Vec<T>,
    /// The tiles that any reaches, in order; where each one's list ends in `list`; the lists.
    tiles: Vec<u32>,
    ends: Vec<u32>,
    list: Vec<u32>,
}

impl<T> Default for ByTile<T> {
    fn default() -> Self {
        ByTile {
            items: Vec::new(),
            tiles: Vec::new(),
            ends: Vec::new(),
            list: Vec::new(),
        }
    }
}

impl<T> ByTile<T> {
    /// The items listed by the tiles of a map of `size` on a Planet of `radius` metres that each
    /// reaches, `reach` giving its middle and how far it goes from there in metres.
    fn new(items: Vec<T>, size: u32, radius: f64, reach: impl Fn(&T) -> (V, f64)) -> ByTile<T> {
        let along = tiles_along(size);
        let texel_m = radius * std::f64::consts::FRAC_PI_2 / f64::from(size);
        let mut pairs = Vec::new();
        for (k, item) in items.iter().enumerate() {
            let (middle, far) = reach(item);
            let (face, x, y) = super::super::locate(size, middle);
            let (x, y) = (x as i32, y as i32);
            // Texels are narrower towards a face's corners.
            let span = (far / texel_m * 1.5) as i32 + 2;
            let steps = ((2 * span) as u32).div_ceil(TILE / 2).max(1) as i32;
            for v in 0..=steps {
                for u in 0..=steps {
                    let dx = -span + 2 * span * u / steps;
                    let dy = -span + 2 * span * v / steps;
                    let (face, i, j) = across(size, face, x + dx, y + dy);
                    let tile = face as u32 * along * along + (j / TILE) * along + i / TILE;
                    pairs.push((tile, k as u32));
                }
            }
        }
        pairs.sort_unstable();
        pairs.dedup();
        let (mut tiles, mut ends, mut list) = (Vec::new(), Vec::new(), Vec::new());
        for (tile, k) in pairs {
            if tiles.last() != Some(&tile) {
                tiles.push(tile);
                ends.push(list.len() as u32);
            }
            list.push(k);
            *ends.last_mut().expect("a tile was just pushed") = list.len() as u32;
        }
        ByTile {
            items,
            tiles,
            ends,
            list,
        }
    }

    /// The items that reach `tile`.
    fn at(&self, tile: u32) -> impl Iterator<Item = &T> + '_ {
        let range = match self.tiles.binary_search(&tile) {
            Ok(k) => {
                let from = if k == 0 { 0 } else { self.ends[k - 1] };
                from as usize..self.ends[k] as usize
            }
            Err(_) => 0..0,
        };
        self.list[range].iter().map(|&k| &self.items[k as usize])
    }

    fn bytes(&self) -> usize {
        size_of::<T>() * self.items.len()
            + 4 * (self.tiles.len() + self.ends.len() + self.list.len())
    }
}

/// The stripes and crevasses of a Planet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub stripes: ByTile<Stripe>,
    pub crevasses: ByTile<Crevasse>,
    pub bowls: ByTile<Bowl>,
}

impl Marks {
    pub(super) fn new(
        stripes: Vec<Stripe>,
        crevasses: Vec<Crevasse>,
        bowls: Vec<Bowl>,
        size: u32,
        radius: f64,
    ) -> Marks {
        Marks {
            stripes: ByTile::new(stripes, size, radius, Stripe::middle_and_reach),
            crevasses: ByTile::new(crevasses, size, radius, Crevasse::middle_and_reach),
            bowls: ByTile::new(bowls, size, radius, Bowl::middle_and_reach),
        }
    }

    pub(super) fn bytes(&self) -> usize {
        self.stripes.bytes() + self.crevasses.bytes() + self.bowls.bytes()
    }

    /// The count of stripes, their numbers, the count of crevasses, theirs, the count of cirques'
    /// bowls, theirs.
    pub(super) fn encode(&self, out: &mut Vec<u8>) {
        let mut put = |words: &[f32]| out.extend(words.iter().flat_map(|w| w.to_le_bytes()));
        put(&[f32::from_bits(self.stripes.items.len() as u32)]);
        for s in &self.stripes.items {
            put(&s.a);
            put(&s.b);
            put(&[s.half, s.fade]);
        }
        put(&[f32::from_bits(self.crevasses.items.len() as u32)]);
        for c in &self.crevasses.items {
            put(&c.at);
            put(&c.along);
            put(&[c.half_length, c.half_gap, c.depth, c.bow]);
        }
        put(&[f32::from_bits(self.bowls.items.len() as u32)]);
        for b in &self.bowls.items {
            put(&b.at);
            put(&[b.radius]);
        }
    }

    /// [`Marks::encode`]'s bytes back, if they are whole.
    pub(super) fn decode(bytes: &[u8], size: u32, radius: f64) -> Option<Marks> {
        if !bytes.len().is_multiple_of(4) {
            return None;
        }
        let words: Vec<f32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&b| f32::from_le_bytes(b))
            .collect();
        let count = words.first()?.to_bits() as usize;
        let rest = &words[1..];
        let (stripes, rest) = rest.split_at_checked(count.checked_mul(8)?)?;
        let stripes = stripes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|&[a, b, c, d, e, f, half, fade]| Stripe {
                a: [a, b, c],
                b: [d, e, f],
                half,
                fade,
            })
            .collect();
        let count = rest.first()?.to_bits() as usize;
        let (crevasses, rest) = rest[1..].split_at_checked(count.checked_mul(10)?)?;
        let crevasses: Vec<Crevasse> = crevasses
            .as_chunks::<10>()
            .0
            .iter()
            .map(
                |&[a, b, c, d, e, f, half_length, half_gap, depth, bow]| Crevasse {
                    at: [a, b, c],
                    along: [d, e, f],
                    half_length,
                    half_gap,
                    depth,
                    bow,
                },
            )
            .collect();
        let count = rest.first()?.to_bits() as usize;
        let bowls = &rest[1..];
        if bowls.len() != count.checked_mul(4)? {
            return None;
        }
        let bowls = bowls
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[a, b, c, radius]| Bowl {
                at: [a, b, c],
                radius,
            })
            .collect();
        Some(Marks::new(stripes, crevasses, bowls, size, radius))
    }
}

/// The snow line of each block of a tile, from each texel's (in the map's units, not a number
/// where no piece reaches): the mean over the block, or over the tile where a block has none.
pub(super) fn blocks_of(texels: &[f32]) -> [i16; BLOCKS] {
    let mean = |values: &mut dyn Iterator<Item = f32>| {
        let (sum, count) = values
            .filter(|v| !v.is_nan())
            .fold((0.0f64, 0u32), |(s, n), v| (s + f64::from(v), n + 1));
        (count > 0).then(|| (sum / f64::from(count) + 0.5).floor() as i16)
    };
    let tile = mean(&mut texels.iter().copied()).unwrap_or(BARE);
    let along = TILE / BLOCK;
    std::array::from_fn(|b| {
        let (bx, by) = (b as u32 % along, b as u32 / along);
        mean(
            &mut (0..BLOCK * BLOCK).map(|k| {
                texels[((by * BLOCK + k / BLOCK) * TILE + bx * BLOCK + k % BLOCK) as usize]
            }),
        )
        .unwrap_or(tile)
    })
}

/// A place of the map as the Glaciers' surface is asked of it.
pub struct Surface<'a> {
    glaciers: &'a Glaciers,
    /// The place on the map's sphere, metres from the Planet's centre.
    pub at: [f64; 3],
    tile: u32,
    face: usize,
    /// Its place on the face, in texels from the edges.
    x: f64,
    y: f64,
}

impl Glaciers {
    /// The surface at `direction` on the map.
    pub(crate) fn surface(&self, direction: [f64; 3]) -> Surface<'_> {
        let (face, x, y) = super::super::position(self.size, direction);
        let last = self.size.max(1) - 1;
        let (i, j) = ((x as u32).min(last), (y as u32).min(last));
        let n = tiles_along(self.size.max(1));
        let length = dot(direction, direction).sqrt();
        Surface {
            glaciers: self,
            at: direction.map(|c| c / length * self.radius),
            tile: face as u32 * n * n + (j / TILE) * n + i / TILE,
            face,
            x,
            y,
        }
    }

    /// The stripes and crevasses.
    pub fn marks(&self) -> &Marks {
        &self.marks
    }
}

impl Surface<'_> {
    /// The snow line here, in the map's units over the sea, bilinear between the blocks that
    /// have one.
    pub(crate) fn firn(&self) -> Option<f64> {
        let glaciers = self.glaciers;
        if glaciers.index.is_empty() {
            return None;
        }
        let along = TILE / BLOCK;
        let (bx, by) = (
            self.x / f64::from(BLOCK) - 0.5,
            self.y / f64::from(BLOCK) - 0.5,
        );
        let (i, j) = (bx.floor(), by.floor());
        let (fx, fy) = (bx - i, by - j);
        let (mut sum, mut weight) = (0.0, 0.0);
        for (di, dj, w) in [
            (0, 0, (1.0 - fx) * (1.0 - fy)),
            (1, 0, fx * (1.0 - fy)),
            (0, 1, (1.0 - fx) * fy),
            (1, 1, fx * fy),
        ] {
            let middle = |b: i32| b * BLOCK as i32 + BLOCK as i32 / 2;
            let (face, x, y) = across(
                glaciers.size,
                self.face,
                middle(i as i32 + di),
                middle(j as i32 + dj),
            );
            let n = tiles_along(glaciers.size);
            let tile = face as u32 * n * n + (y / TILE) * n + x / TILE;
            let at = glaciers.index[tile as usize];
            if at == u32::MAX {
                continue;
            }
            let block = (y % TILE) / BLOCK * along + (x % TILE) / BLOCK;
            let firn = glaciers.firn[at as usize * BLOCKS + block as usize];
            if firn != BARE {
                sum += f64::from(firn) * w;
                weight += w;
            }
        }
        (weight > 1e-9).then(|| sum / weight)
    }

    /// Whether rubble of a stripe is here: `ragged` (-1 to 1, over some metres) moves its edges by
    /// up to half its half width, and `grit` (-1 to 1, over a few) by a metre and thins it where it
    /// fades.
    pub(crate) fn striped(&self, ragged: f64, grit: f64) -> bool {
        self.glaciers.marks.stripes.at(self.tile).any(|stripe| {
            let edge = 0.5 * f64::from(stripe.half) * ragged + grit;
            grit < 1.0 - 2.5 * f64::from(stripe.fade) && stripe.past(self.at) < edge
        })
    }

    /// Whether this is in the bowl of a cirque's Glacier, which is small and thin beside a
    /// valley's: its snow line is less ragged, and rubble lies only on its thinnest ice.
    pub(crate) fn in_bowl(&self) -> bool {
        self.glaciers.marks.bowls.at(self.tile).any(|bowl| {
            let off = sub(self.at, wide(bowl.at));
            dot(off, off) < f64::from(bowl.radius) * f64::from(bowl.radius)
        })
    }

    /// Whether a crevasse holds the Voxel: see [`Crevasse::holds`].
    pub(crate) fn crevassed(&self, below: f64, thick: f64, shrink: f64) -> bool {
        self.glaciers
            .marks
            .crevasses
            .at(self.tile)
            .any(|c| c.holds(self.at, below, thick, shrink))
    }
}

/// SplitMix64 of `a` and `b`: the chances of the marks.
fn mix(a: u64, b: u64) -> u64 {
    let mut x = a ^ b.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// The `k`th number of `hash`, in 0 to 1.
fn chance(hash: u64, k: u32) -> f64 {
    (mix(hash, u64::from(k)) >> 11) as f64 / (1u64 << 53) as f64
}

/// A node of the Glaciers' tree, as the marks need it.
pub(super) struct Reach<'a> {
    /// Its number on the coarse grid, which picks its chances.
    pub id: usize,
    /// Its centreline, down to the next.
    pub line: &'a [Segment],
    /// The node downstream, where it is ice, and the nodes that flow into this one, by the ice
    /// each brings, the most first.
    pub next: Option<usize>,
    pub donors: Vec<(usize, i64)>,
}

/// The unit vector down the line from `node`, and the fall of its bed in metres a metre.
fn run(line: &[Segment]) -> (V, f64) {
    let (a, b) = (line[0].a, line[line.len() - 1].b);
    let along = sub(b.at, a.at);
    let length = dot(along, along).sqrt();
    if length == 0.0 {
        return ([0.0; 3], 0.0);
    }
    let fall = (a.top - a.thick) - (b.top - b.thick);
    (unit(along), fall / length)
}

/// Where the ice of the node `from` lies across the Glacier below its joining into `into`: its
/// middle and half width, as shares of the Glacier's half width. A side Glacier keeps to the side
/// it came from, with its share of the ice; the main one takes the rest.
fn band(reaches: &[Reach<'_>], into: usize, from: usize) -> (f64, f64) {
    let reach = &reaches[into];
    let Some(&(main, _)) = reach.donors.first() else {
        return (0.0, 1.0);
    };
    let (down, _) = run(reach.line);
    let right = unit(cross(reach.line[0].a.at, down));
    let main_at = reaches[main].line[0].a.at;
    let total = reach.donors.iter().map(|&(_, ice)| ice).sum::<i64>().max(1) as f64;
    let side = |d: usize| dot(sub(reaches[d].line[0].a.at, main_at), right).signum();
    if from != main {
        let share = (reach.donors.iter().find(|d| d.0 == from)).map_or(0.0, |d| d.1 as f64 / total);
        return (side(from) * (1.0 - share), share);
    }
    (reach.donors[1..].iter()).fold((0.0, 1.0), |(middle, half), &(d, ice)| {
        let share = ice as f64 / total;
        (middle - side(d) * share, half - share)
    })
}

/// A place of a course: where it is on the sphere, how far to its side a stripe would be there,
/// and the Glacier's half width, in metres.
#[derive(Clone, Copy)]
struct Place {
    at: V,
    aside: f64,
    half: f64,
}

fn distance(a: V, b: V) -> f64 {
    dot(sub(a, b), sub(a, b)).sqrt()
}

/// The centreline through the node `k`, from [`SMOOTH_METRES`] above its head (up its largest
/// donors) to `down` metres and as much again below it, as places every [`SMOOTH_STEP`] metres,
/// one of which is the head: the places and the head's index. `aside` is how far to the side a
/// stripe starts, as a share of the half width.
fn course(reaches: &[Reach<'_>], k: usize, mut aside: f64, down: f64) -> (Vec<Place>, usize) {
    // The pieces above the head, the nearest first.
    let mut above = Vec::new();
    let (mut length, mut at) = (0.0, k);
    while length < SMOOTH_METRES {
        let Some(&(main, _)) = reaches[at].donors.first() else {
            break;
        };
        for piece in reaches[main].line.iter().rev() {
            length += distance(piece.a.at, piece.b.at);
            above.push(piece);
        }
        at = main;
    }
    // The corners of the raw line, with the metres down from the head at each.
    let mut raw: Vec<(f64, Place)> = Vec::new();
    let mut gone = -length;
    let head = reaches[k].line[0].a;
    let at_head = aside * head.half;
    for piece in above.iter().rev() {
        raw.push((
            gone,
            Place {
                at: piece.a.at,
                aside: at_head,
                half: piece.a.half,
            },
        ));
        gone += distance(piece.a.at, piece.b.at);
    }
    gone = 0.0;
    raw.push((
        gone,
        Place {
            at: head.at,
            aside: at_head,
            half: head.half,
        },
    ));
    let mut at = Some(k);
    while let Some(n) = at.filter(|_| gone < down + SMOOTH_METRES) {
        for piece in reaches[n].line {
            gone += distance(piece.a.at, piece.b.at);
            raw.push((
                gone,
                Place {
                    at: piece.b.at,
                    aside: aside * piece.b.half,
                    half: piece.b.half,
                },
            ));
        }
        at = reaches[n].next;
        if let Some(next) = at {
            let (middle, width) = band(reaches, next, n);
            aside = middle + aside * width;
        }
    }
    let first = (raw[0].0 / SMOOTH_STEP).ceil() as i64;
    let last = (raw[raw.len() - 1].0 / SMOOTH_STEP).floor() as i64;
    let mut piece = 0;
    let places = (first..=last)
        .map(|i| {
            let s = i as f64 * SMOOTH_STEP;
            while piece + 2 < raw.len() && raw[piece + 1].0 < s {
                piece += 1;
            }
            let ((from, a), (to, b)) = (raw[piece], raw[(piece + 1).min(raw.len() - 1)]);
            let t = if to > from {
                ((s - from) / (to - from)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            Place {
                at: add_scaled(a.at, sub(b.at, a.at), t),
                aside: a.aside + (b.aside - a.aside) * t,
                half: a.half + (b.half - a.half) * t,
            }
        })
        .collect();
    (places, (-first) as usize)
}

/// `places`, each the mean of those within [`SMOOTH_METRES`] by nearness, as far to each side: the
/// window narrows towards the two ends, which stay.
fn smoothed(places: &[Place]) -> Vec<Place> {
    let window = (SMOOTH_METRES / SMOOTH_STEP) as usize;
    (0..places.len())
        .map(|i| {
            let reach = window.min(i).min(places.len() - 1 - i);
            let (mut at, mut aside, mut half) = ([0.0; 3], 0.0, 0.0);
            for (n, place) in places[i - reach..=i + reach].iter().enumerate() {
                let weight = (reach + 1 - n.abs_diff(reach)) as f64;
                at = add_scaled(at, place.at, weight);
                aside += weight * place.aside;
                half += weight * place.half;
            }
            let total = ((reach + 1) * (reach + 1)) as f64;
            Place {
                at: at.map(|c| c / total),
                aside: aside / total,
                half: half / total,
            }
        })
        .collect()
}

/// The unit vector along `course` at its place `i`, over `reach` places to each side.
fn heading(course: &[Place], i: usize, reach: usize) -> V {
    let (from, to) = (i.saturating_sub(reach), (i + reach).min(course.len() - 1));
    unit(sub(course[to].at, course[from].at))
}

/// A stripe that starts at the head of the node `k`'s line, `aside` of the half width from its
/// middle: one line down the Glacier, as lengths. It is broken up over its first
/// [`BREAK_METRES`]; where the Glacier ends first, it runs on past the centreline to the ice's
/// end (the ice reaches about its half width further), and else it breaks up again.
fn medial(reaches: &[Reach<'_>], k: usize, aside: f64, half: f64, out: &mut Vec<Stripe>) {
    let (mut places, head) = course(reaches, k, aside, STRIPE_METRES);
    // It moves to the side no faster than `STRIPE_SLANT`.
    let mut off = places[head].aside;
    let room = STRIPE_SLANT * SMOOTH_STEP;
    for (i, place) in places.iter_mut().enumerate() {
        if i > head {
            off = place.aside.clamp(off - room, off + room);
        }
        place.aside = off;
    }
    let mut places = smoothed(&places);
    let turn = (STRIPE_SMOOTH / SMOOTH_STEP) as usize;
    let full = head + (STRIPE_METRES / SMOOTH_STEP) as usize;
    let ends_with_the_ice = places.len() - 1 < full;
    if ends_with_the_ice {
        let last = places[places.len() - 1];
        let on = heading(&places, places.len() - 1, turn);
        let radius = dot(last.at, last.at).sqrt();
        places.extend((1..=(last.half / SMOOTH_STEP) as usize).map(|n| {
            let at = add_scaled(last.at, on, n as f64 * SMOOTH_STEP);
            Place {
                at: unit(at).map(|c| c * radius),
                ..last
            }
        }));
    }
    let end = if ends_with_the_ice {
        places.len() - 1
    } else {
        full
    };
    let shifted = |i: usize| {
        let right = unit(cross(places[i].at, heading(&places, i, turn)));
        add_scaled(places[i].at, right, places[i].aside)
    };
    // A place that would double back, on the inside of a bend, is passed over.
    let (mut last, mut from) = (head, shifted(head));
    for i in (head + STRIPE_EVERY..=end).step_by(STRIPE_EVERY) {
        let to = shifted(i);
        if dot(sub(to, from), sub(places[i].at, places[last].at)) <= 0.0 {
            continue;
        }
        let gone = ((last - head) as f64 * SMOOTH_STEP / STRIPE_METRES).min(1.0);
        // How whole the stripe is here: 0 where it is most broken up, 1 where it is not at all.
        let middle = (last + i) as f64 / 2.0;
        let from_start = (middle - head as f64) * SMOOTH_STEP / BREAK_METRES;
        let to_cut = if ends_with_the_ice {
            1.0
        } else {
            (end as f64 - middle) * SMOOTH_STEP / BREAK_METRES
        };
        let whole = from_start.min(to_cut).clamp(0.0, 1.0);
        let wide = half * (1.0 + STRIPE_WIDEN * gone);
        out.push(Stripe {
            a: narrow(from),
            b: narrow(to),
            half: (wide * (BROKEN_HALF + (1.0 - BROKEN_HALF) * whole)) as f32,
            fade: (BROKEN_FADE + (STRIPE_FADE * gone - BROKEN_FADE) * whole) as f32,
        });
        (last, from) = (i, to);
    }
}

/// The stripes of rubble below the node `k`'s joinings.
pub(super) fn stripes(reaches: &[Reach<'_>], k: usize) -> Vec<Stripe> {
    let mut out = Vec::new();
    let reach = &reaches[k];
    let (down, _) = run(reach.line);
    if down == [0.0; 3] {
        return out;
    }
    let start = reach.line[0].a;
    if let Some(&(main, main_ice)) = reach.donors.first() {
        let right = unit(cross(start.at, down));
        let main_at = reaches[main].line[0].a.at;
        for &(donor, ice) in &reach.donors[1..] {
            let share = ice as f64 / (ice + main_ice).max(1) as f64;
            if share < STRIPE_SHARE {
                continue;
            }
            let side = dot(sub(reaches[donor].line[0].a.at, main_at), right).signum();
            // The boundary between the two ices lies as far from the donor's side as its share
            // of the width.
            let aside = side * (1.0 - 2.0 * share);
            let half = STRIPE_HALF[0] + STRIPE_HALF[1] * share;
            medial(reaches, k, aside, half, &mut out);
        }
    }
    out
}

/// The group of crevasses at the head of the node `k`'s centreline, if its bed steepens or its
/// flow bends there.
pub(super) fn crevasses(reaches: &[Reach<'_>], k: usize, seed: u64) -> Vec<Crevasse> {
    let reach = &reaches[k];
    let (down, fall) = run(reach.line);
    let Some(&(main, _)) = reach.donors.first() else {
        return Vec::new();
    };
    // Not on a snout, nor at a front, whose cliff a crevasse would cut.
    if reach.next.is_none() || reach.line.iter().any(|s| s.front) || down == [0.0; 3] {
        return Vec::new();
    }
    let (up_down, up_fall) = run(reaches[main].line);
    let opens = fall - up_fall > STEEPENS
        || fall > STEEP_BED
        || (up_down != [0.0; 3] && dot(up_down, down) < BENDS);
    let hash = mix(seed, reach.id as u64);
    if !opens || reach.line[0].a.thick < GROUP_THICK || mix(hash, 0) % 100 >= GROUPS_IN_100 {
        return Vec::new();
    }
    let count = GROUP[0] + mix(hash, 1) % GROUP[1];
    let apart = APART[0] + APART[1] * chance(hash, 2);
    let length: f64 = reach.line.iter().map(|p| distance(p.a.at, p.b.at)).sum();
    let (places, head) = course(reaches, k, 0.0, length);
    let places = smoothed(&places);
    let mut out = Vec::new();
    for j in 0..count {
        // The place `j * apart` metres down the line.
        let gone = j as f64 * apart;
        let s = gone / SMOOTH_STEP;
        let i = head + s as usize;
        if gone > length || i + 1 >= places.len() {
            break;
        }
        let (a, b, t) = (places[i], places[i + 1], s.fract());
        let hash = mix(hash, 16 + j);
        let half = a.half + (b.half - a.half) * t;
        let flow = heading(&places, i, 6);
        let middle = add_scaled(a.at, sub(b.at, a.at), t);
        let side = unit(cross(flow, middle));
        let middle = add_scaled(middle, side, (2.0 * chance(hash, 3) - 1.0) * ASIDE * half);
        out.push(crevasse(hash, middle, flow, half));
    }
    out
}

/// Whether two crevasses cross or touch.
fn cross_each_other(a: &Crevasse, b: &Crevasse) -> bool {
    // Its arc at `u`, from -1 at one end to 1 at the other.
    let arc = |c: &Crevasse, u: f64| {
        let (at, along) = (wide(c.at), wide(c.along));
        let flow = unit(cross(at, along));
        let along = add_scaled(at, along, u * f64::from(c.half_length));
        add_scaled(along, flow, f64::from(c.bow) * u * u)
    };
    let near = f64::from(a.half_gap + b.half_gap) + CLEAR_METRES;
    let reach =
        f64::from(a.half_length + b.half_length) + near + f64::from(a.bow.abs() + b.bow.abs());
    if distance(wide(a.at), wide(b.at)) >= reach {
        return false;
    }
    // Places of the one every metre or so, against four lengths of the other.
    let steps = (2.0 * b.half_length).ceil().max(1.0) as u32;
    (0..=steps).any(|n| {
        let p = arc(b, 2.0 * f64::from(n) / f64::from(steps) - 1.0);
        (0..4).any(|k| {
            let (from, to) = (
                arc(a, f64::from(k) / 2.0 - 1.0),
                arc(a, f64::from(k + 1) / 2.0 - 1.0),
            );
            let (ab, ap) = (sub(to, from), sub(p, from));
            let t = (dot(ap, ab) / dot(ab, ab).max(1e-9)).clamp(0.0, 1.0);
            distance(ap, ab.map(|c| c * t)) < near
        })
    })
}

/// The crevasses of `all` (each with the ice of its node and the node), in their order, without
/// those that cross one of a larger branch.
pub(super) fn uncrossed(all: &[(i64, usize, Crevasse)]) -> Vec<Crevasse> {
    // Cells wider than the distance between the middles of two that can touch.
    let cell = |c: &Crevasse| c.at.map(|x| (x / 256.0).floor() as i32);
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by_key(|&n| (std::cmp::Reverse(all[n].0), all[n].1));
    let mut kept = vec![false; all.len()];
    let mut cells: std::collections::BTreeMap<[i32; 3], Vec<usize>> = Default::default();
    for n in order {
        let (_, node, crevasse) = all[n];
        let [x, y, z] = cell(&crevasse);
        let crossed = (0..27).any(|k| {
            let at = [x + k % 3 - 1, y + k / 3 % 3 - 1, z + k / 9 - 1];
            (cells.get(&at).into_iter().flatten())
                .any(|&m| all[m].1 != node && cross_each_other(&all[m].2, &crevasse))
        });
        if !crossed {
            kept[n] = true;
            cells.entry([x, y, z]).or_default().push(n);
        }
    }
    (all.iter().zip(kept))
        .filter(|(_, kept)| *kept)
        .map(|(entry, _)| entry.2)
        .collect()
}

/// A crevasse of chance `hash` with its middle at `middle`, on ice that flows along `flow` with
/// half width `half`.
pub(super) fn crevasse(hash: u64, middle: V, flow: V, half: f64) -> Crevasse {
    // Across the flow, a little askew; so that the flow is `middle × along`.
    let up = unit(middle);
    let side = unit(cross(flow, up));
    let along = unit(add_scaled(side, flow, 0.5 * (chance(hash, 4) - 0.5)));
    let half_length = (HALF_LENGTH[0] + HALF_LENGTH[1] * chance(hash, 5)) * half;
    Crevasse {
        at: narrow(middle),
        along: narrow(along),
        half_length: half_length as f32,
        half_gap: (HALF_GAP[0] + HALF_GAP[1] * chance(hash, 6)) as f32,
        depth: (DEPTH[0] + DEPTH[1] * chance(hash, 7)) as f32,
        bow: (-(0.04 + 0.1 * chance(hash, 8)) * half_length) as f32,
    }
}

/// The noise that moves the snow line, in metres: by up to about 25 m up or down, over some
/// 100 m and 13 m. `point` is on the surface, in Voxels.
pub(crate) fn snow_noise(seed: u64, point: [i32; 3]) -> f64 {
    18.0 * value_noise(seed, point, 1 << 11, &mut None)
        + 7.0 * value_noise(seed ^ 1, point, 1 << 8, &mut None)
}

/// The noise of the grain of a stripe of rubble, in -1 to 1, over some 3 m.
pub(crate) fn grit_noise(seed: u64, point: [i32; 3]) -> f64 {
    value_noise(seed ^ 4, point, 1 << 6, &mut None)
}

/// The noise of the edges of the rubble, in -1 to 1, over some 26 m and 3 m.
pub(crate) fn rubble_noise(seed: u64, point: [i32; 3]) -> f64 {
    0.7 * value_noise(seed ^ 2, point, 1 << 9, &mut None)
        + 0.3 * value_noise(seed ^ 3, point, 1 << 6, &mut None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A crevasse across the `x` axis of a sphere of 1000 m, at its pole.
    fn one() -> Crevasse {
        crevasse(7, [0.0, 0.0, 1000.0], [1.0, 0.0, 0.0], 100.0)
    }

    #[test]
    fn a_crevasse_is_narrow_shallow_and_stays_off_the_ground_and_closes_when_coarse() {
        for seed in 0..500 {
            let c = crevasse(seed, [0.0, 0.0, 1000.0], [1.0, 0.0, 0.0], 100.0);
            assert!((0.25..=1.0).contains(&c.half_gap), "{c:?}");
            assert!((3.0..=DEEPEST as f32).contains(&c.depth), "{c:?}");
            assert!((22.0..=47.0).contains(&c.half_length), "{c:?}");
        }
        let c = one();
        let middle = [0.0, 0.0, 1000.0];
        assert!(c.holds(middle, 0.5, 50.0, 0.0));
        assert!(!c.holds(middle, f64::from(c.depth), 50.0, 0.0));
        // None where the ice is too thin, and none near the ground.
        assert!(!c.holds(middle, 0.5, KEEP_UNDER + 0.4, 0.0));
        assert!(!c.holds(middle, 2.0, 2.0 + KEEP_UNDER, 0.0));
        // Downstream of it is ice, and past its ends.
        assert!(!c.holds([1.5, 0.0, 1000.0], 0.5, 50.0, 0.0));
        assert!(!c.holds(
            [0.0, f64::from(c.half_length) + 1.0, 1000.0],
            0.5,
            50.0,
            0.0
        ));
        // A coarse Voxel takes its shrink from each side: the hole only gets smaller.
        assert!(!c.holds(middle, 0.5, 50.0, f64::from(c.half_gap)));
        for x in -30..=30 {
            let p = [f64::from(x) * 0.05, 3.0, 1000.0];
            assert!(!c.holds(p, 1.0, 50.0, 0.2) || c.holds(p, 1.0, 50.0, 0.0));
        }
    }

    #[test]
    fn marks_are_the_same_after_being_written_and_read() {
        let stripe = Stripe {
            a: [0.0, 0.0, 1000.0],
            b: [50.0, 0.0, 1000.0],
            half: 3.0,
            fade: 0.25,
        };
        let bowl = Bowl {
            at: [0.0, 0.0, 1000.0],
            radius: 90.0,
        };
        let marks = Marks::new(vec![stripe], vec![one()], vec![bowl], 256, 1000.0);
        let mut bytes = Vec::new();
        marks.encode(&mut bytes);
        assert_eq!(Marks::decode(&bytes, 256, 1000.0), Some(marks));
        assert_eq!(Marks::decode(&bytes[..bytes.len() - 4], 256, 1000.0), None);
        assert_eq!(Marks::decode(&[], 256, 1000.0), None);
    }

    #[test]
    fn a_stripe_is_one_line_that_never_slants_steeply_or_crosses_another() {
        // A trunk down the x axis of a huge sphere, its width jumping at two joinings, each of
        // which brings a side Glacier from the left.
        let node = |x: f64, y: f64, half: f64| super::super::Node {
            at: [x, y, 1.0e6],
            top: 0.0,
            thick: 50.0,
            half,
            firn: 0.0,
        };
        let line = |x: f64, y: f64, half: f64, to_y: f64| -> Vec<Segment> {
            (0..4)
                .map(|k| {
                    let at = |k: i32| {
                        let t = f64::from(k) / 4.0;
                        node(x + 400.0 * t, y + (to_y - y) * t, half)
                    };
                    Segment {
                        a: at(k),
                        b: at(k + 1),
                        texels: [0; 2],
                        front: false,
                    }
                })
                .collect()
        };
        // 0: the head of the trunk. 1: the first side. 2: the trunk below it. 3: the second
        // side. 4: the trunk below both.
        let lines = [
            line(0.0, 0.0, 60.0, 0.0),
            line(0.0, 200.0, 60.0, 0.0),
            line(400.0, 0.0, 250.0, 0.0),
            line(400.0, 300.0, 60.0, 0.0),
            line(800.0, 0.0, 400.0, 0.0),
        ];
        let donors = [
            vec![],
            vec![],
            vec![(0, 3), (1, 2)],
            vec![],
            vec![(2, 5), (3, 2)],
        ];
        let next = [Some(2), Some(2), Some(4), Some(4), None];
        let reaches: Vec<Reach<'_>> = (0..5)
            .map(|k| Reach {
                id: k,
                line: &lines[k],
                next: next[k],
                donors: donors[k].clone(),
            })
            .collect();
        let (upper, lower) = (stripes(&reaches, 2), stripes(&reaches, 4));
        assert!(!upper.is_empty() && !lower.is_empty());
        for stripe in [&upper, &lower] {
            for pair in stripe.windows(2) {
                assert_eq!(pair[0].b, pair[1].a);
            }
            for s in stripe {
                let d = sub(wide(s.b), wide(s.a));
                assert!(d[1].abs() <= 1.1 * STRIPE_SLANT * d[0], "{s:?}");
            }
        }
        // Below the second joining the two keep their order across the ice.
        let across = |stripe: &[Stripe], x: f32| {
            let s = stripe.iter().find(|s| s.a[0] <= x && x <= s.b[0]).unwrap();
            s.a[1] + (s.b[1] - s.a[1]) * (x - s.a[0]) / (s.b[0] - s.a[0])
        };
        let first = across(&upper, 801.0) - across(&lower, 801.0);
        for x in (810..1190).step_by(20) {
            let apart = across(&upper, x as f32) - across(&lower, x as f32);
            assert!(apart * first > 0.0, "cross at {x}: {first} then {apart}");
        }
    }
    /// The one stripe below two equal Glaciers that join into a trunk `metres` long.
    fn joined(metres: f64) -> Vec<Stripe> {
        let line = |from: [f64; 2], to: [f64; 2], half: f64| -> Vec<Segment> {
            (0..40)
                .map(|k| {
                    let at = |k: i32| {
                        let t = f64::from(k) / 40.0;
                        super::super::Node {
                            at: [
                                from[0] + (to[0] - from[0]) * t,
                                from[1] + (to[1] - from[1]) * t,
                                1.0e6,
                            ],
                            top: 0.0,
                            thick: 50.0,
                            half,
                            firn: 0.0,
                        }
                    };
                    Segment {
                        a: at(k),
                        b: at(k + 1),
                        texels: [0; 2],
                        front: false,
                    }
                })
                .collect()
        };
        let lines = [
            line([-400.0, 0.0], [0.0, 0.0], 60.0),
            line([-400.0, 200.0], [0.0, 0.0], 60.0),
            line([0.0, 0.0], [metres, 0.0], 200.0),
        ];
        let donors = [vec![], vec![], vec![(0, 3), (1, 3)]];
        let next = [Some(2), Some(2), None];
        let reaches: Vec<Reach<'_>> = (0..3)
            .map(|k| Reach {
                id: k,
                line: &lines[k],
                next: next[k],
                donors: donors[k].clone(),
            })
            .collect();
        stripes(&reaches, 2)
    }

    #[test]
    fn a_stripe_breaks_up_where_it_starts_and_never_stops_short_on_the_ice() {
        let broken = |s: &Stripe| f64::from(s.fade) > 0.9 * BROKEN_FADE;
        // The Glacier ends first: the stripe runs on past the centreline to the ice's end, whole.
        let short = joined(1500.0);
        let (first, last) = (short[0], short[short.len() - 1]);
        assert!(broken(&first), "{first:?}");
        assert!(f64::from(last.b[0]) > 1500.0 + 0.8 * 200.0, "{last:?}");
        assert!(!broken(&last) && last.half > 2.0 * first.half, "{last:?}");
        // The trunk runs on: the stripe breaks up again where its length is done.
        let long = joined(4000.0);
        let (first, last) = (long[0], long[long.len() - 1]);
        assert!(broken(&first) && broken(&last), "{first:?} {last:?}");
        assert!(f64::from(last.b[0]) <= STRIPE_METRES + 1.0, "{last:?}");
        assert!(long.iter().any(|s| s.fade < 0.3), "never whole");
    }
}
