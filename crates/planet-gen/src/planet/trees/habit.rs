//! What its place does to a species' tree (#526, `docs/plants.md` §3, "Its place shapes it"): how
//! crowded it is on each side, by the neighbouring trees; the water it leans over; the wind; the
//! dry or cold end of its range; the slope; the tree line; and the rock beside it. A kind's
//! strength for each is data beside its other numbers ([`Reacts`]).
//!
//! How crowded a tree is comes from its Biome's cover, as before #526; the neighbours say which
//! side of it is open, at a forest's edge or in a clearing.
//!
//! All of it is a function of the generated world round the anchor (ADR 0003), so a tree is the
//! same at every level and in any order, and an Edit nearby does not change it. A neighbour is
//! read as a **site** (where it stands, its kind and its size), never as a shape: the sites of a
//! cube are worked out without growing any tree, so no tree waits for another.
//!
//! The crown's side of it is in `species`; what moves the whole tree is a [`Bend`], applied to the
//! ends of its wood and the middles of its leaf masses as they are made.

use std::cell::RefCell;

use super::place::{Site, Spot, crowd_of, cube_of};
use super::*;
use crate::biomes::Biome;
use crate::detail;
use crate::world_map::Family;

/// How far to its side a tree looks for neighbours, in metres. A forest's trees stand far enough
/// apart that within one cube of sites (6.4 m) a third of them have a side with nobody on it;
/// within this, one in eighty.
pub(super) const NEAR: f64 = 9.6;
/// A neighbour more than this far above or below, in metres, does not shade.
const NEAR_HIGH: f64 = 8.0;
/// The height of a neighbour, in metres, that counts as one grown tree.
const FULL_HEIGHT: f64 = 22.0;
/// The neighbours' weight on a side that closes it; with less, it is that much open.
const SOME_SIDE: f64 = 0.05;
/// How far from the anchor the ground is probed, in metres.
const PROBE_AT: f64 = 4.0;
/// Ground this much higher than the anchor at a probe, in metres, is rock beside the tree, and
/// this much lower a cliff's edge; either is full at [`WALL_FULL`] more.
const WALL_FROM: f64 = 2.5;
const WALL_FULL: f64 = 3.0;
/// The slope that the butt takes for level (a rise over a run).
const SLOPE_LEVEL: f64 = 0.08;
/// The steepest slope the butt answers to (a rise over a run), how far down the slope, in metres,
/// a metre of rise a metre puts the trunk, and how high it is upright again.
const SLOPE_MOST: f64 = 0.8;
const SLOPE_OUT: f64 = 1.2;
const SLOPE_RISE: f64 = 1.5;
/// The wind's speed that sweeps a tree in full, metres a second (the westerlies').
const WIND_FULL: f64 = 12.0;
/// The share of that speed below which a wind shapes nothing.
const WIND_CALM: f64 = 0.2;
/// A tree stands proud of its surroundings from this many metres above the mean of the probes,
/// and in full at [`RIDGE_FULL`] more; and is high from [`HIGH_FROM`] metres above the sea.
const RIDGE_FROM: f64 = 0.6;
const RIDGE_FULL: f64 = 2.0;
const HIGH_FROM: f64 = 600.0;
const HIGH_FULL: f64 = 900.0;
/// How far downwind a metre of height is moved by a wind that a kind answers in full, from
/// [`SWEEP_LOW`] of its height up, and twice that from [`SWEEP_HIGH`] up: the trunk bends and the
/// top bends more.
const SWEEP_MOST: f64 = 0.18;
const SWEEP_LOW: f64 = 0.25;
const SWEEP_HIGH: f64 = 0.6;
/// The furthest, in metres, that the wind moves a tree's top.
const SWEPT_MOST: f64 = 6.0;
/// The least reach to the lee, in metres, that the wind leaves a crown inside the trees' side reach.
const LEE_LEAST: f64 = 3.5;
/// What a wind answered in full takes of the crown's reach to windward and adds to the lee.
const WINDWARD: f64 = 0.6;
const LEE: f64 = 0.35;
/// What the windward side loses of its leaf in it: a leafy crown's clusters are smaller by this
/// share straight to windward, and a conifer's branches barer.
const THIN: f64 = 0.35;
/// The most that a wind is answered: a kind stronger than 1 in the hardest wind.
const BLOWN_MOST: f64 = 1.2;
/// Where water is looked for, in metres from the anchor, and how close to its edge counts.
const WATER_AT: [(f64, f64); 2] = [(3.0, 1.0), (6.5, 0.5)];
const WATER_BAND: f64 = 1.0;
/// The eight ways round, in the frame's ahead and across.
const DIAGONAL: f64 = std::f64::consts::FRAC_1_SQRT_2;
const WAYS: [[f64; 2]; 8] = [
    [1.0, 0.0],
    [DIAGONAL, DIAGONAL],
    [0.0, 1.0],
    [-DIAGONAL, DIAGONAL],
    [-1.0, 0.0],
    [-DIAGONAL, -DIAGONAL],
    [0.0, -1.0],
    [DIAGONAL, -DIAGONAL],
];
/// The tree line, in a range: trees are shorter and twisted below [`LINE_FROM`] degrees of mean
/// temperature, at their shortest at [`LINE_MAT`] (170 m higher), and a crawling mat above it.
const LINE_FROM: f64 = 3.0;
const LINE_MAT: f64 = 1.9;
/// The share of its height a tree at the line's top has lost, and what a mat keeps of that.
const LINE_LOSES: f64 = 0.6;
const MAT_KEEPS: f64 = 0.3;
/// The twist of a tree at the line: metres to the side for a metre of height.
const TWIST_MOST: f64 = 0.35;
/// The dry or cold end of a kind's range is full this many degrees below [`Reacts::cold`], or
/// this much moisture share below [`Reacts::parched`].
const COLD_FULL: f64 = 5.0;
const PARCHED_FULL: f64 = 0.15;
/// The room a bent tree leaves inside the trees' side reach, in metres, for the leaf mass round a
/// point.
const EDGE_ROOM: f64 = 2.5;
/// The draw of a tree's dice that turns its twist.
const TWIST_DRAW: u64 = 1000;

/// How strongly a kind reacts to its place. Each is 0 for not at all.
#[derive(Clone, Copy, Debug)]
pub(super) struct Reacts {
    /// The share of its neighbours' crowding that its crown answers to.
    pub(super) crowd: f64,
    /// How far, in metres for a metre of height, it leans over fresh water.
    pub(super) water: f64,
    /// How far, in metres, its trunk goes out low over the water before it turns up (the willow).
    pub(super) out: f64,
    /// How strongly the wind sweeps it: 1 is in full (the oak), and 0 not at all.
    pub(super) wind: f64,
    /// The share of its height it loses at the dry or cold end of its range.
    pub(super) dry: f64,
    /// Where that end starts: the mean temperature (°C) below which it is cold, and the moisture
    /// share below which it is dry (0: never).
    pub(super) cold: f64,
    pub(super) parched: f64,
    /// The share of a slope its butt answers to.
    pub(super) slope: f64,
    /// The share of the tree line's stunting it takes.
    pub(super) line: f64,
    /// How much rock beside it and a cliff's edge move it.
    pub(super) rock: f64,
}

/// A kind that reacts in a middling way; a row says what differs.
pub(super) const REACTS: Reacts = Reacts {
    crowd: 1.0,
    water: 0.08,
    out: 0.0,
    wind: 1.0,
    dry: 0.3,
    cold: 2.0,
    parched: 0.2,
    slope: 0.6,
    line: 1.0,
    rock: 0.7,
};

/// What moves the whole of a tree sideways, by how high a point of it is (metres in its frame).
#[derive(Clone, Copy, Debug)]
pub(super) struct Bend {
    /// The butt on a slope: the trunk is this far down the slope from [`SLOPE_RISE`] up.
    pub(super) butt: [f64; 2],
    /// A trunk that goes out low over water: this far from `out_rise` up.
    pub(super) out: [f64; 2],
    pub(super) out_rise: f64,
    /// A lean, metres for a metre of height.
    pub(super) lean: [f64; 2],
    /// The wind's: metres for a metre of height above `sweep_from`, and twice that above
    /// `sweep_more`.
    pub(super) sweep: [f64; 2],
    pub(super) sweep_from: f64,
    pub(super) sweep_more: f64,
    /// A twisted trunk's: one way up to `turn`, the other above it.
    pub(super) twist: [f64; 2],
    pub(super) turn: f64,
    /// What a mat keeps of its height.
    pub(super) squash: f64,
    /// How far out, in metres, the tree's layer lets the bend take a shape.
    pub(super) side: f64,
}

pub(super) const UPRIGHT: Bend = Bend {
    butt: [0.0; 2],
    out: [0.0; 2],
    out_rise: 1.0,
    lean: [0.0; 2],
    sweep: [0.0; 2],
    sweep_from: 0.0,
    sweep_more: 0.0,
    twist: [0.0; 2],
    turn: 1.0,
    squash: 1.0,
    side: SIDE_REACH / M,
};

/// 0 at 0 and 1 from 1 on, leaving 0 steeply and arriving level.
fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

impl Bend {
    pub(super) fn bends(&self) -> bool {
        let still = |v: [f64; 2]| v == [0.0; 2];
        !(still(self.butt)
            && still(self.out)
            && still(self.lean)
            && still(self.sweep)
            && still(self.twist))
            || self.squash != 1.0
    }

    /// The sweep of a tree of `height`: from where on it, and no further than [`SWEPT_MOST`] at
    /// its top, nor than the room that the rest of the bend leaves.
    pub(super) fn swept(self, height: f64) -> Bend {
        let (sweep_from, sweep_more) = (SWEEP_LOW * height, SWEEP_HIGH * height);
        let top = (height - sweep_from) + (height - sweep_more);
        let long = |v: [f64; 2]| (v[0] * v[0] + v[1] * v[1]).sqrt();
        let other = long(
            Bend {
                sweep: [0.0; 2],
                ..self
            }
            .shift(height),
        );
        let most = (self.side - EDGE_ROOM - LEE_LEAST - other).clamp(0.0, SWEPT_MOST);
        let far = long(self.sweep) * top;
        let keep = if far > most { most / far } else { 1.0 };
        Bend {
            sweep: self.sweep.map(|c| c * keep),
            sweep_from,
            sweep_more,
            ..self
        }
    }

    /// How far a point of the upright tree at `height` is moved to the side.
    fn shift(&self, height: f64) -> [f64; 2] {
        let z = height.max(0.0);
        let butt = ease(z / SLOPE_RISE);
        let out = ease(z / self.out_rise);
        let sweep = (z - self.sweep_from).max(0.0) + (z - self.sweep_more).max(0.0);
        let twist = z.min(self.turn) - (z - self.turn).max(0.0);
        [0, 1].map(|a| {
            self.butt[a] * butt
                + self.out[a] * out
                + self.lean[a] * z
                + self.sweep[a] * sweep
                + self.twist[a] * twist
        })
    }

    /// How far out from its axis a branch may go towards the unit `heading` at `height`, so that
    /// once bent it stays [`EDGE_ROOM`] inside the trees' side reach. A tree that the wind sweeps
    /// holds its lee side in by this, rather than giving up its bend.
    pub(super) fn room(&self, heading: [f64; 2], height: f64) -> f64 {
        if self.sweep == [0.0; 2] {
            return f64::INFINITY;
        }
        let most = self.side - EDGE_ROOM;
        let shift = self.shift(height);
        let along = shift[0] * heading[0] + shift[1] * heading[1];
        let square = along * along - shift[0] * shift[0] - shift[1] * shift[1] + most * most;
        (square.max(0.0).sqrt() - along).max(1.0)
    }

    /// This bend but the sweep, made less where a tree of `height` with a crown `wide` to the side
    /// (metres) would not fit inside the trees' side reach: the whole bend by one share, so that
    /// the clamp of [`Bend::point`], which would pull leaf off its wood, stays out of it.
    pub(super) fn within(self, height: f64, wide: f64) -> Bend {
        let long = |v: [f64; 2]| (v[0] * v[0] + v[1] * v[1]).sqrt();
        let shift = long(self.butt)
            + long(self.out)
            + long(self.lean) * height
            + long(self.twist) * self.turn;
        let room = (self.side - EDGE_ROOM - wide).max(0.5);
        if shift <= room {
            return self;
        }
        let [butt, out, lean, twist] =
            [self.butt, self.out, self.lean, self.twist].map(|v| v.map(|c| c * room / shift));
        Bend {
            butt,
            out,
            lean,
            twist,
            ..self
        }
    }

    /// Where the bent tree has the point `p` of the upright one (metres), kept [`EDGE_ROOM`] inside
    /// the trees' side reach. It goes by the point alone, so that what touched still touches.
    pub(super) fn point(&self, p: [f64; 3]) -> [f64; 3] {
        if !self.bends() {
            return p;
        }
        let shift = self.shift(p[2]);
        let [x, y] = [p[0] + shift[0], p[1] + shift[1]];
        let most = self.side - EDGE_ROOM;
        let away = (x * x + y * y).sqrt();
        let keep = if away > most { most / away } else { 1.0 };
        let height = if p[2] > 0.0 { p[2] * self.squash } else { p[2] };
        [x * keep, y * keep, height]
    }

    /// The heights that a piece of wood is cut at, so that it follows the bend: infinity where
    /// there is none.
    pub(super) fn knots(&self) -> [f64; 8] {
        let at = |bends: bool, z: f64| if bends { z } else { f64::INFINITY };
        let still = |v: [f64; 2]| v == [0.0; 2];
        let (butt, out) = (!still(self.butt), !still(self.out));
        [
            at(butt, 0.4 * SLOPE_RISE),
            at(butt, SLOPE_RISE),
            at(out, 0.3 * self.out_rise),
            at(out, 0.6 * self.out_rise),
            at(out, self.out_rise),
            at(!still(self.twist), self.turn),
            at(!still(self.sweep), self.sweep_from),
            at(!still(self.sweep), self.sweep_more),
        ]
    }
}

/// What a tree's place does to it. The sides are the frame's ahead, across, behind and the other
/// across.
#[derive(Clone, Copy, Debug)]
pub(super) struct Shaping {
    /// How crowded it is on each side, 0 in the open to 1 in a forest.
    pub(super) crowd: [f64; 4],
    /// The share of the crown's reach that the wind and the rock leave on each side.
    pub(super) reach: [f64; 4],
    /// The share of its height that its range's end or the tree line leaves it.
    pub(super) stunt: f64,
    pub(super) bend: Bend,
    /// Which way the wind blows it and how strongly, at most [`BLOWN_MOST`] long.
    pub(super) blown: [f64; 2],
}

impl Shaping {
    /// A tree whose place does nothing but crowd it, the same on all sides.
    pub(super) fn even(crowd: f64) -> Shaping {
        Shaping {
            crowd: [crowd; 4],
            reach: [1.0; 4],
            stunt: 1.0,
            bend: UPRIGHT,
            blown: [0.0; 2],
        }
    }

    pub(super) fn mean_crowd(&self) -> f64 {
        0.25 * self.crowd.iter().sum::<f64>()
    }
}

/// The crowding that a giant outside a grove grows by (#528).
const LONE_CROWD: f64 = 0.3;

/// The size that a leaf mass at `c` (metres from the axis) keeps of its own in the wind `blown`:
/// the windward side is thinned.
pub(super) fn thinned(blown: [f64; 2], c: [f64; 3]) -> f64 {
    let long = |x: f64, y: f64| (x * x + y * y).sqrt();
    let (wind, out) = (long(blown[0], blown[1]), long(c[0], c[1]));
    if wind == 0.0 || out == 0.0 {
        return 1.0;
    }
    let windward = (-(blown[0] * c[0] + blown[1] * c[1]) / (wind * out)).max(0.0);
    1.0 - THIN * wind.min(1.0) * windward
}

/// What `sides` (ahead, across, behind, the other across) says towards the unit `heading`: each of
/// the two sides the heading has a part in, by the square of the part.
pub(super) fn towards(sides: &[f64; 4], heading: [f64; 2]) -> f64 {
    let [x, y] = heading;
    let along = sides[if x >= 0.0 { 0 } else { 2 }];
    let across = sides[if y >= 0.0 { 1 } else { 3 }];
    along * x * x + across * y * y
}

/// Adds `weight` to the sides that the unit `way` points to.
fn onto(sides: &mut [f64; 4], way: [f64; 2], weight: f64) {
    let [x, y] = way;
    sides[if x >= 0.0 { 0 } else { 2 }] += weight * x * x;
    sides[if y >= 0.0 { 1 } else { 3 }] += weight * y * y;
}

/// What a tree's place is, before it is a shape: what the generated world says round its anchor.
/// Lengths are metres, and vectors are in the tree's frame (ahead, across).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Surroundings {
    /// How crowded its Biome's trees stand, 0 in the open to 1 in a forest.
    pub(super) cover: f64,
    /// The neighbours' weight on each side.
    pub(super) crowd: [f64; 4],
    /// How much higher the ground is at [`PROBE_AT`] on each side.
    pub(super) rise: [f64; 4],
    /// The way to fresh water, at most 1 long.
    pub(super) water: [f64; 2],
    /// The wind, a unit for [`WIND_FULL`].
    pub(super) wind: [f64; 2],
    /// How high above the sea, and whether it is a coast's Biome.
    pub(super) height: f64,
    pub(super) coast: bool,
    /// The mean temperature (°C) at the anchor's own height, and the moisture share.
    pub(super) temperature: f64,
    pub(super) moisture: f64,
    /// How far up the tree line: 0 below it, 1 where the mat starts, more above.
    pub(super) line: f64,
}

/// The [`Shaping`] that a tree of a kind of strengths `k` takes in `around`, a twisted one turned to
/// `twist_way`. The heights of its [`Bend`] are the grower's to set, from the tree's own.
pub(super) fn shaping_of(k: &Reacts, around: &Surroundings, twist_way: [f64; 2]) -> Shaping {
    let mut shaping = Shaping::even(0.0);
    let bend = &mut shaping.bend;
    shaping.crowd = around
        .crowd
        .map(|w| around.cover * (w / SOME_SIDE).min(1.0) * k.crowd);

    // Rock beside it: it grows on its free side; at a cliff's edge it leans out.
    let ways: [[f64; 2]; 4] = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
    for (side, way) in ways.iter().enumerate() {
        // What a plane's slope through the anchor explains, the other side falling as much as
        // this one rises, is neither.
        let (here, there) = (around.rise[side], around.rise[(side + 2) % 4]);
        let beyond = |rise: f64, fall: f64| {
            ((rise - fall.max(0.0) - WALL_FROM) / WALL_FULL).clamp(0.0, 1.0) * k.rock
        };
        let (wall, drop) = (beyond(here, -there), beyond(-here, there));
        if wall > 0.0 {
            shaping.crowd[side] = shaping.crowd[side].max(wall.min(1.0));
            shaping.reach[side] *= 1.0 - 0.5 * wall.min(1.0);
        }
        for (lean, w) in bend.lean.iter_mut().zip(way) {
            *lean += w * (0.14 * drop - 0.1 * wall);
        }
    }

    // A slope: the butt leaves the ground down it and turns upright.
    let gradient = [0, 1].map(|a| {
        let g = (around.rise[a] - around.rise[a + 2]) / (2.0 * PROBE_AT);
        // Ground that is as good as level leaves the trunk straight.
        (g.abs() - SLOPE_LEVEL).clamp(0.0, SLOPE_MOST) * g.signum()
    });
    bend.butt = gradient.map(|g| -g * k.slope * SLOPE_OUT);

    // Fresh water: it leans over it.
    for a in 0..2 {
        bend.lean[a] += around.water[a] * k.water;
        bend.out[a] = around.water[a] * k.out;
    }

    // The wind, on ridges, heights and coasts: the tree is bent downwind, its windward side short
    // and thin and its lee side long.
    let proud = -0.25 * around.rise.iter().sum::<f64>();
    let ridge = ((proud - RIDGE_FROM) / RIDGE_FULL).clamp(0.0, 1.0);
    // Height alone does not expose a tree in a hollow, which the slopes around it shelter.
    let open = (1.0 + proud / RIDGE_FULL).clamp(0.0, 1.0);
    let high = ((around.height - HIGH_FROM) / HIGH_FULL).clamp(0.0, 1.0) * open;
    let exposed = ridge.max(high).max(if around.coast { 1.0 } else { 0.0 });
    let wind = around.wind.map(|w| w * exposed);
    // A light wind, as height alone gives in a valley, shapes nothing: of any kind, so the cut is
    // made before the kind's strength.
    let blows = (wind[0] * wind[0] + wind[1] * wind[1]).sqrt();
    let speed = ((blows.min(1.0) - WIND_CALM) / (1.0 - WIND_CALM)).max(0.0);
    let strength = (speed * k.wind).min(BLOWN_MOST);
    if strength > 0.0 {
        let downwind = wind.map(|w| w / blows);
        shaping.blown = downwind.map(|w| w * strength);
        bend.sweep = shaping.blown.map(|w| w * SWEEP_MOST);
        for (side, way) in ways.iter().enumerate() {
            let with = way[0] * downwind[0] + way[1] * downwind[1];
            let share = if with < 0.0 { WINDWARD } else { LEE };
            shaping.reach[side] *= 1.0 + share * strength * with;
        }
    }

    // The dry or cold end of its range, or the tree line: whichever takes more height.
    let line = around.line * k.line;
    let cold = ((k.cold - around.temperature) / COLD_FULL).clamp(0.0, 1.0);
    let parched = if k.parched > 0.0 {
        ((k.parched - around.moisture) / PARCHED_FULL).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dry = 1.0 - cold.max(parched) * k.dry;
    let stunt = 1.0 - LINE_LOSES * line.min(1.0);
    shaping.stunt = dry.min(stunt);
    if line > 0.0 {
        let twist = TWIST_MOST * line.min(1.0);
        bend.twist = twist_way.map(|w| w * twist);
    }
    if line > 1.0 {
        bend.squash = MAT_KEEPS;
        // A mat lies downwind.
        for a in 0..2 {
            bend.lean[a] += around.wind[a] * 0.3;
        }
        bend.twist = [0.0; 2];
    }
    shaping
}

/// A neighbouring tree as a tree reads it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Neighbour {
    pub(super) anchor: [f64; 3],
    /// Its height in metres, about.
    pub(super) height: f64,
    pub(super) kind: Kind,
    /// Its crown's radius in metres, about.
    pub(super) crown: f64,
    /// Dead wood (#527): it shades and crowds nothing, but its trunk still stands there.
    pub(super) dead: bool,
}

/// The crowned trees of a cube of sites, a slot each.
pub(super) type CubeNeighbours = [Option<Neighbour>; SLOTS as usize];

/// How many cubes' neighbours a thread keeps (about 400 KiB). A cache only saves work.
const KEPT: usize = 4096;

struct Kept {
    planet: u64,
    cube: [i32; 3],
    found: CubeNeighbours,
}

thread_local! {
    static NEIGHBOURS: RefCell<Vec<Option<Kept>>> = const { RefCell::new(Vec::new()) };
}

fn slot_of(planet: u64, cube: [i32; 3]) -> usize {
    crate::hash(planet, cube) as usize % KEPT
}

pub(super) fn keep_neighbours(planet: u64, cube: [i32; 3], found: CubeNeighbours) {
    NEIGHBOURS.with(|kept| {
        let kept = &mut *kept.borrow_mut();
        if kept.is_empty() {
            kept.resize_with(KEPT, || None);
        }
        kept[slot_of(planet, cube)] = Some(Kept {
            planet,
            cube,
            found,
        });
    });
}

fn kept_neighbours(planet: u64, cube: [i32; 3]) -> Option<CubeNeighbours> {
    NEIGHBOURS.with(|kept| {
        kept.borrow()
            .get(slot_of(planet, cube))?
            .as_ref()
            .filter(|k| k.planet == planet && k.cube == cube)
            .map(|k| k.found)
    })
}

impl Planet {
    /// The neighbours' weight on each side of the tree at `anchor`, whose frame's ahead and across
    /// are `frame`: from the sites of the cubes round it.
    pub(super) fn crowding(
        &self,
        anchor: [f64; 3],
        frame: [[f64; 3]; 3],
        cache: &mut detail::Cache,
    ) -> [f64; 4] {
        let [ahead, aside, up] = frame;
        let mut sides = [0.0; 4];
        self.for_neighbours(anchor, up, cache, |n, d| {
            let at = [dot(d, ahead) / M, dot(d, aside) / M];
            let away = (at[0] * at[0] + at[1] * at[1]).sqrt();
            // Nearer than a Voxel is the tree itself.
            if n.dead || away < 0.05 || away >= NEAR {
                return;
            }
            let weight = (1.0 - away / NEAR) * (n.height / FULL_HEIGHT).clamp(0.2, 1.2);
            onto(&mut sides, [at[0] / away, at[1] / away], weight);
        });
        sides
    }

    /// Calls `see` with each crowned tree of the cubes of sites within [`NEAR`] of `anchor` that
    /// is not more than [`NEAR_HIGH`] above or below it, and the way to it in Voxels, in the order
    /// of the cubes and of each cube's list.
    pub(super) fn for_neighbours(
        &self,
        anchor: [f64; 3],
        up: [f64; 3],
        cache: &mut detail::Cache,
        mut see: impl FnMut(&Neighbour, [f64; 3]),
    ) {
        let id = self.sites_id(Layer::Trees);
        let reach = NEAR * M;
        let (first, last) = (
            anchor.map(|c| cube_of(c - reach, SITE_CELL)),
            anchor.map(|c| cube_of(c + reach, SITE_CELL)),
        );
        for z in first[2]..=last[2] {
            for y in first[1]..=last[1] {
                for x in first[0]..=last[0] {
                    let cube = [x, y, z];
                    let found = kept_neighbours(id, cube)
                        .unwrap_or_else(|| self.neighbours_of(id, cube, cache));
                    for n in found.iter().flatten() {
                        let d = minus(n.anchor, anchor);
                        if dot(d, up).abs() <= NEAR_HIGH * M {
                            see(n, d);
                        }
                    }
                }
            }
        }
    }

    /// What the ground, the water, the wind and the Climate say round the tree of `spot` in `row`.
    pub(super) fn surroundings(
        &self,
        row: &Biome,
        spot: &Spot,
        cache: &mut detail::Cache,
    ) -> Surroundings {
        let (ahead, aside) = tangents(spot.up);
        let radius = distance(spot.anchor);
        let along = |way: [f64; 2], metres: f64| {
            let q = plus(spot.anchor, ahead, way[0] * metres * M);
            plus(q, aside, way[1] * metres * M)
        };
        // What the cache holds decides the last digits of a height: start from nothing.
        cache.forget_near();
        let rise = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]].map(|way| {
            let q = along(way, PROBE_AT);
            (self.shape.sea + self.ground_height_with(q, cache) - radius) / M
        });
        let wind = crate::weather::band_wind(spot.up);
        let height = (radius - self.shape.sea) / M;
        // The texel's temperature, moved by the lapse rate to the anchor's own height.
        let temperature = spot.temperature
            - crate::world_map::climate::LAPSE_RATE * (height - spot.map_height) / 1000.0;
        let line = if row.family == Family::Range {
            ((LINE_FROM - temperature) / (LINE_FROM - LINE_MAT)).max(0.0)
        } else {
            0.0
        };
        Surroundings {
            cover: crowd_of(row),
            crowd: [0.0; 4],
            rise,
            water: self.way_to_water(spot, &along),
            wind: [dot(wind, ahead) / WIND_FULL, dot(wind, aside) / WIND_FULL],
            height,
            coast: row.family == Family::Coast,
            temperature,
            moisture: spot.moisture,
            line,
        }
    }

    /// The way from the anchor to the fresh water near it, at most 1 long; nothing where there is
    /// none within a few metres, or the same on all sides.
    fn way_to_water(&self, spot: &Spot, along: &impl Fn([f64; 2], f64) -> [f64; 3]) -> [f64; 2] {
        let far = WATER_AT[1].0 + WATER_BAND;
        let corners = [
            spot.anchor,
            along([1.0, 0.0], far),
            along([-1.0, 0.0], far),
            along([0.0, 1.0], far),
            along([0.0, -1.0], far),
        ];
        let Some(near) = Near::build(&self.map, &corners, 1.0) else {
            return [0.0; 2];
        };
        if !near.within(spot.anchor, far) {
            return [0.0; 2];
        }
        let mut sum = [0.0; 2];
        for way in WAYS {
            for (metres, weight) in WATER_AT {
                if near.within(along(way, metres), WATER_BAND) {
                    sum[0] += way[0] * weight;
                    sum[1] += way[1] * weight;
                    break;
                }
            }
        }
        let long = (sum[0] * sum[0] + sum[1] * sum[1]).sqrt();
        if long < 0.5 {
            return [0.0; 2];
        }
        // One hit far off leans less than a bank beside it.
        sum.map(|s| s / long.max(1.5))
    }

    /// The shaping of the tree of `site`, of strengths `k`.
    pub(super) fn shaping(&self, k: &Reacts, site: &Site, cache: &mut detail::Cache) -> Shaping {
        let spot = &site.spot;
        let row = biomes::table().get(spot.biome);
        let mut around = self.surroundings(row, spot, cache);
        let (ahead, aside) = tangents(spot.up);
        around.crowd = if site.kind.layer() == Layer::Giants {
            // A giant stands over the trees: a grove's redwoods are one another's forest, and a
            // lone jungle giant is open above the canopy.
            [self.grove_share(spot.up).max(LONE_CROWD); 4]
        } else {
            // In a redwood grove the giants' shade crowds a tree as a forest does, though few
            // of its own layer are left round it.
            let shade = self.grove_share(spot.up) * SOME_SIDE;
            self.crowding(spot.anchor, [ahead, aside, spot.up], cache)
                .map(|w| w.max(shade))
        };
        // A draw of its own, far past what the tree's growth takes.
        let mut dice = site.dice_after(TWIST_DRAW);
        let (x, y) = (dice.between((-1.0, 1.0)), dice.between((-1.0, 1.0)));
        let long = (x * x + y * y).sqrt().max(1e-6);
        shaping_of(k, &around, [x / long, y / long])
    }

    /// The crowned trees among the `sites` of a cube, as their neighbours read them.
    pub(super) fn neighbours_in(&self, sites: &[Site]) -> CubeNeighbours {
        let mut found = [None; SLOTS as usize];
        let crowned = sites.iter().filter(|site| site.kind.leaf().is_some());
        for (slot, site) in found.iter_mut().zip(crowned) {
            let (height, crown) = site.about();
            *slot = Some(Neighbour {
                anchor: site.spot.anchor,
                height,
                kind: site.kind,
                crown,
                dead: self.fate(site).is_some(),
            });
        }
        found
    }

    /// The crowned trees of the cube of sites `cube`, worked out from the sites alone, and kept.
    fn neighbours_of(
        &self,
        planet: u64,
        cube: [i32; 3],
        cache: &mut detail::Cache,
    ) -> CubeNeighbours {
        let found = self.neighbours_in(&self.plant_sites_in(Layer::Trees, cube, cache));
        keep_neighbours(planet, cube, found);
        found
    }
}
