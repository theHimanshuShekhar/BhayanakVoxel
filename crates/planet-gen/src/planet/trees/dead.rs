//! Dead wood, the harm done to very old trees, hollows, fire and storm (#527, `docs/plants.md`
//! §5).
//!
//! **A dead tree is a tree of its species**, grown by the same grower and then stripped: it has
//! lost its leaves and its twigs, and it stands, or has snapped to a stump, or lies on the
//! ground. A very old living tree may have lost its top or some of its limbs, or be hollow. All
//! of that takes parts away from the grown tree, so that no dead wood has a shape of its own.
//!
//! Which tree is dead is a pure function of its [`Site`], decided apart from the tree's own
//! draws: a live tree is the same tree whatever its neighbours' fate.
//!
//! What the giants of #528 take from here: [`break_at`] (a broken top), [`hollow`] (a cavity in
//! a trunk) and [`Planet::hollow_rooms`], which lists any Plant's [`Hollow`].

use super::build::{Extents, cross};
use super::habit::Shaping;
use super::place::{Site, Spot, Stand};
use super::shape::as_f32;
use super::*;
use crate::biomes::Biome;

// ---- The shares ---------------------------------------------------------------------------

/// The share of a forest's trees that is dead wood, times the Biome's `dead` (`biomes.toml`).
const DEAD_SHARE: f64 = 0.05;
/// The share in an old forest, and the most that any place has.
const OLD_FOREST_DEAD: f64 = 0.1;
/// Of the dead: the weights of standing, fallen and a broken stump, and the same where the
/// Biome's dead wood lies (`dead_lies`: the Jungle).
const STATES: [f64; 3] = [1.0, 1.0, 1.0];
const STATES_LIE: [f64; 3] = [1.0, 3.0, 2.0];
/// The texel's temperature below which a place is at the tree line, where dead wood is rare.
const LINE: f64 = 3.0;
const LINE_DEAD: f64 = 0.2;
/// Of the very old living trees: the shares with a broken top, with lost limbs and hollow. Each
/// is drawn apart.
const BROKEN_TOP: f64 = 0.25;
const LOST_LIMBS: f64 = 0.35;
const HOLLOW: f64 = 0.3;
/// The share of its limbs that such a tree has lost.
const LIMBS_LOST: f64 = 0.35;
/// Where an old tree's top breaks, as a share of its trunk's height.
const TOP_AT: (f64, f64) = (0.7, 0.88);
/// The share of the standing dead whose top has snapped off, and where.
const SNAPPED: f64 = 0.5;
const SNAPPED_AT: (f64, f64) = (0.5, 0.85);
/// How high a broken stump is, in Voxels.
const STUMP_HIGH: (f64, f64) = (6.0, 28.0);
/// A dead tree's branches thinner than this radius, in Voxels, have fallen off.
const TWIG: f64 = 1.1;
/// The longest and the shortest fallen trunk, in Voxels: its ends stay within the trees' reach.
const LONGEST: f64 = 17.0 * M;
const SHORTEST: f64 = 4.0 * M;
/// How long the stub of a lost limb is, in Voxels.
const STUB: (f64, f64) = (5.0, 14.0);
/// The share of its radius that a fallen trunk has sunk into the ground.
const SUNK: f64 = 0.2;
/// The furthest the ground under one end of a fallen trunk is above or below the anchor, the
/// furthest it bulges over the line between the ends, and the deepest it dips under it, in Voxels.
const END_DROP: f64 = 9.0;
const BULGE: f64 = 2.0;
const DIP: f64 = 5.0;
/// The room under a wet place: the trunk stays this far, in metres, from river and lake water.
const DRY_BAND: f64 = 1.0;

/// A storm gap is where this noise is over [`STORM_FROM`]: patches some 10 to 20 m across.
const STORM_CELL: i32 = 200;
const STORM_FROM: f64 = 0.62;
/// Of a gap's trees: the share that lies along the wind, and the share that is a stump.
const STORM_LIES: f64 = 0.7;
const STORM_STUMPS: f64 = 0.2;
/// Fire has been where this noise is over [`FIRE_FROM`] (patches of some 50 m), and there this
/// share of the Savanna's trees and of the pines is scarred.
const FIRE_CELL: i32 = 512;
const FIRE_FROM: f64 = 0.25;
const SCARRED: f64 = 0.6;
/// How high a scar is, in Voxels.
const SCAR_HIGH: (f64, f64) = (8.0, 24.0);

/// The trunk radius, in Voxels, from which an old tree can be hollow, and the diameter from
/// which its hollow is a room (`docs/plants.md`: "over 2.5 m across").
const HOLLOW_FROM: f64 = 5.5;
const ROOM_ACROSS: f64 = 2.5 * M;
/// The least wall of a hollow, in Voxels, and the share of the trunk's radius it is.
const WALL: f64 = 2.5;
const WALL_SHARE: f64 = 0.25;
/// The widest Voxel that sees a hollow: levels 0 and 1, where a wall is a Voxel or more.
const HOLLOW_UP_TO: f64 = 2.0;

const DEAD_SALT: u64 = 0x6465_6164_776f_6f64;
const OLD_SALT: u64 = 0x6f6c_6468_6172_6d73;
const STORM_SALT: u64 = 0x7374_6f72_6d67_6170;
const FIRE_SALT: u64 = 0x6669_7265_7363_6172;
const LIE_SALT: u64 = 0x6c69_6573_646f_776e;
const JAG_SALT: u64 = 0x6a61_6767_6564_656e;

/// Charred wood, the scar of a fire (`materials.toml`).
pub(super) const CHAR: Material = Material(235);

// ---- What happens to a tree ---------------------------------------------------------------

/// The fate of a dead tree, before the ground has been asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fate {
    Standing,
    /// Fallen, along the wind if a storm felled it.
    Fallen {
        storm: bool,
    },
    Stump,
}

/// What a dead tree is, as its grower makes it.
#[derive(Clone, Copy, Debug)]
pub(super) enum Dead {
    Standing,
    Stump,
    Fallen(Lie),
}

/// Where a fallen trunk lies.
#[derive(Clone, Copy, Debug)]
pub(super) struct Lie {
    /// The way the trunk points from its foot, in the frame's ahead and across.
    way: [f64; 2],
    /// Its length, in Voxels: its middle is over the anchor.
    long: f64,
    /// The ground's height over the anchor's at its foot's end and at its top's, in Voxels.
    ends: [f64; 2],
}

/// A number from 0 to 1 of a tree's own, apart from the draws that shape it.
fn draw(seed: u64, salt: u64, cube: [i32; 3]) -> f64 {
    (crate::hash(seed ^ salt, cube) >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
}

/// A stream of such numbers.
struct Draws {
    seed: u64,
    cube: [i32; 3],
    drawn: u64,
}

impl Draws {
    fn next(&mut self) -> f64 {
        self.drawn += 1;
        draw(
            self.seed,
            self.drawn.wrapping_mul(0x9e37_79b9_7f4a_7c15),
            self.cube,
        )
    }

    fn between(&mut self, (lo, hi): (f64, f64)) -> f64 {
        lo + (hi - lo) * self.next()
    }
}

/// Whether dead wood is made of the trees of a kind. A baobab does not die in this world.
fn can_die(kind: Kind) -> bool {
    kind.form().is_some() && kind != Kind::Baobab
}

/// The share of the trees that are dead wood in the Biome of `row`, in an `old` forest or not,
/// at a texel of `temperature`.
pub(super) fn dead_share(row: &Biome, old: bool, temperature: f64) -> f64 {
    let mut share = DEAD_SHARE * row.dead;
    if old {
        share = (2.0 * share).min(OLD_FOREST_DEAD);
    }
    if temperature < LINE {
        share *= LINE_DEAD;
    }
    share
}

impl Planet {
    /// Whether the noise of `salt`, `cell` Voxels wide, is over `from` at the anchor.
    fn patch(&self, anchor: [f64; 3], salt: u64, cell: i32, from: f64) -> bool {
        let at = anchor.map(|c| c.round() as i32);
        crate::value_noise(self.map.seed() ^ salt, at, cell, &mut None) > from
    }

    /// Whether a storm has opened a gap at the anchor, in a forest.
    pub(super) fn storm_gap(&self, row: &Biome, anchor: [f64; 3]) -> bool {
        row.dead >= 1.0 && self.patch(anchor, STORM_SALT, STORM_CELL, STORM_FROM)
    }

    /// The fate of the tree of `site`: `None` if it lives.
    pub(super) fn fate(&self, site: &Site) -> Option<Fate> {
        if !can_die(site.kind) {
            return None;
        }
        let spot = &site.spot;
        let row = biomes::table().get(spot.biome);
        let dice = site.dice_after(0);
        let mut draws = Draws {
            seed: dice.seed ^ DEAD_SALT,
            cube: dice.cube,
            drawn: 0,
        };
        let pick = draws.next();
        if self.storm_gap(row, spot.anchor) {
            return if pick < STORM_LIES {
                Some(Fate::Fallen { storm: true })
            } else if pick < STORM_LIES + STORM_STUMPS {
                Some(Fate::Stump)
            } else {
                None
            };
        }
        if pick >= dead_share(row, site.stand == Stand::Old, spot.temperature) {
            return None;
        }
        let states = if row.dead_lies { STATES_LIE } else { STATES };
        let at = draws.next() * states.iter().sum::<f64>();
        Some(if at < states[0] {
            Fate::Standing
        } else if at < states[0] + states[1] {
            Fate::Fallen { storm: false }
        } else {
            Fate::Stump
        })
    }

    /// What the grower is to make of the dead tree of `site` of `fate`: a fallen trunk that no
    /// ground round the anchor can carry is a broken stump instead.
    pub(super) fn dead_tree(&self, site: &Site, fate: Fate) -> Dead {
        match fate {
            Fate::Standing => Dead::Standing,
            Fate::Stump => Dead::Stump,
            Fate::Fallen { storm } => self.lie(site, storm).map_or(Dead::Stump, Dead::Fallen),
        }
    }

    /// A place for the fallen trunk of `site` to rest: along the wind for a `storm`'s, any way
    /// for another's. Both ends are on the ground, no bump holds an end up, no hollow runs under
    /// it, and no water is under it.
    fn lie(&self, site: &Site, storm: bool) -> Option<Lie> {
        let spot = &site.spot;
        let dice = site.dice_after(0);
        let mut draws = Draws {
            seed: dice.seed ^ LIE_SALT,
            cube: dice.cube,
            drawn: 0,
        };
        let long = (site.about_height() * M * draws.between((0.6, 0.85))).min(LONGEST);
        let first = if storm {
            self.downwind(spot, &mut draws)
        } else {
            let (x, y) = (draws.between((-1.0, 1.0)), draws.between((-1.0, 1.0)));
            let n = (x * x + y * y).sqrt();
            if n < 1e-6 { [1.0, 0.0] } else { [x / n, y / n] }
        };
        // Turns of the first way: itself, across it either way and against it, the order in which
        // a place is looked for. A storm's trunk lies along the wind or not at all.
        let turns: &[[f64; 2]] = if storm {
            &[[1.0, 0.0]]
        } else {
            &[[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]]
        };
        [long, 0.6 * long]
            .into_iter()
            .filter(|&l| l >= SHORTEST)
            .find_map(|long| {
                turns.iter().find_map(|t| {
                    let way = [
                        first[0] * t[0] - first[1] * t[1],
                        first[0] * t[1] + first[1] * t[0],
                    ];
                    self.rest(spot, way, long)
                })
            })
    }

    /// The way the wind blows at `spot` in the frame's ahead and across, a little either side.
    fn downwind(&self, spot: &Spot, draws: &mut Draws) -> [f64; 2] {
        let (ahead, aside) = tangents(spot.up);
        let wind = crate::weather::band_wind(spot.up);
        let [x, y] = [dot(wind, ahead), dot(wind, aside)];
        let side = draws.between((-0.2, 0.2));
        let [x, y] = [x - y * side, y + x * side];
        let n = (x * x + y * y).sqrt();
        if n < 1e-6 { [1.0, 0.0] } else { [x / n, y / n] }
    }

    /// The lie of a trunk `long` Voxels along `way` with its middle over `spot`, if the ground
    /// there can carry it.
    fn rest(&self, spot: &Spot, way: [f64; 2], long: f64) -> Option<Lie> {
        let (ahead, aside) = tangents(spot.up);
        let along: [f64; 3] = std::array::from_fn(|i| ahead[i] * way[0] + aside[i] * way[1]);
        const PROBES: usize = 9;
        let at: [[f64; 3]; PROBES] = std::array::from_fn(|i| {
            let s = (i as f64 / (PROBES - 1) as f64 - 0.5) * long;
            plus(spot.anchor, along, s)
        });
        let here = self.ground_height(spot.anchor);
        let heights = at.map(|p| self.ground_height(p));
        let ends = [heights[0] - here, heights[PROBES - 1] - here];
        if ends.iter().any(|e| e.abs() > END_DROP) {
            return None;
        }
        for (i, height) in heights.iter().enumerate() {
            let t = i as f64 / (PROBES - 1) as f64;
            let off = height - here - (ends[0] + (ends[1] - ends[0]) * t);
            if !(-DIP..=BULGE).contains(&off) || *height < LAND_MIN {
                return None;
            }
        }
        let ups = at.map(|p| {
            let r = distance(p);
            p.map(|c| c / r)
        });
        if let Some(near) = Near::build(&self.map, &ups, 1.0)
            && ups.iter().any(|&up| near.within(up, DRY_BAND))
        {
            return None;
        }
        Some(Lie { way, long, ends })
    }

    /// Which way a fire has scarred the tree of `site`, and how high, if one has: the Savanna's
    /// trees and the pines, in the patches that burnt.
    pub(super) fn scar(&self, site: &Site) -> Option<Scar> {
        let spot = &site.spot;
        let row = biomes::table().get(spot.biome);
        let burns = site.kind == Kind::Pine || (row.fire && site.kind.form().is_some());
        if !burns || spot.snowy || !self.patch(spot.anchor, FIRE_SALT, FIRE_CELL, FIRE_FROM) {
            return None;
        }
        let dice = site.dice_after(0);
        let mut draws = Draws {
            seed: dice.seed ^ FIRE_SALT,
            cube: dice.cube,
            drawn: 0,
        };
        if draws.next() >= SCARRED {
            return None;
        }
        let high = draws.between(SCAR_HIGH);
        // The fire came with the wind, and scars the side it left by.
        Some(Scar {
            toward: self.downwind(spot, &mut draws).map(|c| c as f32),
            high: high as f32,
        })
    }
}

/// The scar of a fire on a trunk.
#[derive(Clone, Copy, Debug)]
pub(super) struct Scar {
    toward: [f32; 2],
    high: f32,
}

impl Scar {
    /// What a hash of the Plants takes of it.
    pub(super) fn numbers(&self) -> [f64; 3] {
        [self.toward[0], self.toward[1], self.high].map(f64::from)
    }

    /// Whether the point `h` Voxels up a trunk, `out` from its axis along the frame's ahead and
    /// across, is charred: a tongue that narrows to its top.
    pub(super) fn chars(&self, out: [f64; 2], h: f64) -> bool {
        let n = (out[0] * out[0] + out[1] * out[1]).sqrt();
        let high = f64::from(self.high);
        if h > high || n <= 0.0 {
            return false;
        }
        let facing = (out[0] * f64::from(self.toward[0]) + out[1] * f64::from(self.toward[1])) / n;
        facing > -0.1 + 1.05 * (h / high).max(0.0)
    }
}

// ---- A broken end -------------------------------------------------------------------------

/// A broken piece of wood: like a capsule from `a` to `a + ab`, but its end at `a + ab` is not
/// round: it is torn, with splinters round its rim.
#[derive(Clone, Copy, Debug)]
pub(super) struct Snag {
    pub(super) a: [f32; 3],
    pub(super) ab: [f32; 3],
    pub(super) ra: f32,
    pub(super) rb: f32,
    /// As [`Shape::Limb`]'s.
    pub(super) rooted: bool,
}

/// The longest splinter, in Voxels.
const SPLINTER_MOST: f64 = 9.0;

impl Snag {
    /// The longest splinter over the end.
    pub(super) fn splinter(&self) -> f64 {
        (1.6 * f64::from(self.rb)).min(SPLINTER_MOST)
    }

    pub(super) fn sphere(&self) -> ([f64; 3], f64) {
        let (a, ab) = (self.a.map(f64::from), self.ab.map(f64::from));
        (
            plus(a, ab, 0.5),
            0.5 * distance(ab) + f64::from(self.ra).max(f64::from(self.rb)) + self.splinter(),
        )
    }

    /// The rim's height over the end at `turn` (0 to 1 round the wood), from -0.5 to 1 of a
    /// splinter: eight torn points, and straight between them.
    fn torn(&self, turn: f64) -> f64 {
        let h = crate::hash(
            JAG_SALT ^ u64::from(self.ra.to_bits()),
            self.a.map(|c| c.to_bits() as i32),
        );
        let at = turn * 8.0;
        let i = (at as u32).min(7);
        let of = |i: u32| f64::from((h >> (8 * (i % 8))) as u8) / 255.0 * 1.5 - 0.5;
        of(i) + (of(i + 1) - of(i)) * (at - f64::from(i))
    }

    /// How far `p` (from `a` as given) is along the piece and out from its axis, the radius
    /// there and how far along the wood goes there.
    fn place(&self, a: [f64; 3], ab: [f64; 3], p: [f64; 3], least: f64) -> (f64, f64, f64, f64) {
        let len = distance(ab);
        let w = ab.map(|c| c / len.max(1e-9));
        let d = minus(p, a);
        let s = dot(d, w);
        let off: [f64; 3] = std::array::from_fn(|i| d[i] - w[i] * s);
        let q = distance(off);
        let (ra, rb) = (f64::from(self.ra), f64::from(self.rb));
        let r = (ra + (rb - ra) * (s / len.max(1e-9)).clamp(0.0, 1.0)).max(least);
        let k = usize::from(w[0].abs() > 0.9);
        let e1: [f64; 3] = std::array::from_fn(|i| f64::from(u8::from(i == k)) - w[i] * w[k]);
        let e1 = {
            let n = distance(e1);
            e1.map(|c| c / n)
        };
        let e2 = cross(w, e1);
        let turn = bark::turns(dot(off, e1), dot(off, e2));
        let top = len + self.splinter() * self.torn(turn) * (q / r).min(1.0);
        (s, q, r, top)
    }

    /// How deep inside the piece `p` is, if it is: `a` and `ab` as a coarse level moves them,
    /// and no radius under `least`.
    pub(super) fn depth(&self, a: [f64; 3], ab: [f64; 3], p: [f64; 3], least: f64) -> Option<f64> {
        let (s, q, r, top) = self.place(a, ab, p, least);
        if s <= 0.0 {
            // The other end is round.
            let q = distance(minus(p, a));
            let r = f64::from(self.ra).max(least);
            return (q <= r).then_some(r - q);
        }
        (q <= r && s <= top).then(|| (r - q).min(top - s))
    }

    /// Whether `p`, inside the piece, is on its torn end, where the wood shows.
    pub(super) fn on_the_break(&self, p: [f64; 3]) -> bool {
        let (a, ab) = (self.a.map(f64::from), self.ab.map(f64::from));
        let (s, _, r, top) = self.place(a, ab, p, 0.0);
        s > 0.0 && top - s < 1.5 && r > 0.0
    }
}

// ---- Harm to a grown tree -----------------------------------------------------------------

/// A piece of wood's ends and radii, and whether it is of the trunk.
#[derive(Clone, Copy, Debug)]
pub(super) struct Piece {
    a: [f64; 3],
    b: [f64; 3],
    ra: f64,
    rb: f64,
    trunk: bool,
}

impl Piece {
    fn of(prim: &Prim) -> Option<Piece> {
        let (a, ab, ra, rb) = match prim.shape {
            Shape::Limb { a, ab, ra, rb, .. } => (a, ab, ra, rb),
            Shape::Snag(s) => (s.a, s.ab, s.ra, s.rb),
            _ => return None,
        };
        let a = a.map(f64::from);
        Some(Piece {
            a,
            b: plus(a, ab.map(f64::from), 1.0),
            ra: f64::from(ra),
            rb: f64::from(rb),
            trunk: prim.trunk,
        })
    }

    /// How far `p` is from the piece's axis, and the radius there.
    fn off(&self, p: [f64; 3]) -> (f64, f64) {
        let ab = minus(self.b, self.a);
        let len2 = dot(ab, ab);
        let t = if len2 > 0.0 {
            (dot(minus(p, self.a), ab) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (
            distance(minus(p, plus(self.a, ab, t))),
            self.ra + (self.rb - self.ra) * t,
        )
    }

    /// The part of it past its share `t`.
    fn past(&self, t: f64) -> Piece {
        Piece {
            a: plus(self.a, minus(self.b, self.a), t),
            ra: self.ra + (self.rb - self.ra) * t,
            ..*self
        }
    }

    /// Whether wood that starts at `p` grew from this piece: on its axis, or anywhere inside a
    /// trunk.
    fn grew(&self, p: [f64; 3]) -> bool {
        let (d, r) = self.off(p);
        d <= 0.5 || (self.trunk && d <= 0.6 * r)
    }
}

/// How far `p` is from the nearest axis of `pieces`.
fn nearest(p: [f64; 3], pieces: impl Iterator<Item = Piece>) -> f64 {
    pieces.map(|q| q.off(p).0).fold(f64::INFINITY, f64::min)
}

/// The trunk of a grown tree: the pieces from its foot up, each starting where the last ended.
/// The trunk is the first wood that a species' plan makes.
pub(super) fn trunk_of(wood: &[Prim]) -> Vec<Piece> {
    let mut trunk: Vec<Piece> = Vec::new();
    for prim in wood.iter().filter(|p| p.trunk) {
        let Some(next) = Piece::of(prim) else {
            continue;
        };
        match trunk.last() {
            None => trunk.push(next),
            Some(last) if distance(minus(next.a, last.b)) < 0.5 && next.b[2] > next.a[2] => {
                trunk.push(next);
            }
            Some(_) => break,
        }
    }
    trunk
}

/// The trunk's middle and radius at the height `z`.
fn axis_at(trunk: &[Piece], z: f64) -> ([f64; 2], f64) {
    let Some(p) = trunk.iter().find(|p| z <= p.b[2]).or(trunk.last()) else {
        return ([0.0; 2], 0.0);
    };
    let t = ((z - p.a[2]) / (p.b[2] - p.a[2]).max(1e-9)).clamp(0.0, 1.0);
    (
        [
            p.a[0] + (p.b[0] - p.a[0]) * t,
            p.a[1] + (p.b[1] - p.a[1]) * t,
        ],
        p.ra + (p.rb - p.ra) * t,
    )
}

/// The piece broken off at its share `t`.
fn snapped(prim: &Prim, t: f64) -> Prim {
    let Shape::Limb {
        a,
        ab,
        ra,
        rb,
        rooted,
    } = prim.shape
    else {
        return *prim;
    };
    let cut = t as f32;
    Prim {
        shape: Shape::Snag(Snag {
            a,
            ab: ab.map(|c| c * cut),
            ra,
            rb: ra + (rb - ra) * cut,
            rooted,
        }),
        ..*prim
    }
}

/// Breaks the trunk at the height `z`: what of it (and of the other wood of the foot) is above
/// is gone, and the piece that crosses it has a torn end there. Returns what is gone; what grew
/// from that is left for [`prune`].
pub(super) fn break_at(wood: &mut Vec<Prim>, z: f64) -> Vec<Piece> {
    let mut gone = Vec::new();
    wood.retain_mut(|prim| {
        if !prim.trunk {
            return true;
        }
        // A buttress is no higher than the break.
        if let Shape::Fin { height, .. } = &mut prim.shape {
            *height = height.min((z + EMBED * M) as f32);
        }
        let Some(p) = Piece::of(prim) else {
            return true;
        };
        if p.a[2].min(p.b[2]) >= z {
            gone.push(p);
            return false;
        }
        // A piece that rises through the break is torn there; one that comes down to it (a root)
        // is left whole.
        if p.b[2] > z && p.b[2] > p.a[2] {
            let t = (z - p.a[2]) / (p.b[2] - p.a[2]);
            *prim = snapped(prim, t);
            gone.push(p.past(t));
        }
        true
    });
    gone
}

/// Drops the wood that grew from what is `gone`, and what grew from that. A builder makes a
/// branch before what grows from it, so one pass in order finds all of it.
fn prune(wood: &mut Vec<Prim>, gone: &mut Vec<Piece>) {
    if gone.is_empty() {
        return;
    }
    wood.retain(|prim| {
        let Some(p) = Piece::of(prim) else {
            return true;
        };
        // A stub, whose limb is gone, starts on the trunk and not on its own lost end.
        let grew = gone.iter().any(|g| g.grew(p.a));
        if grew {
            gone.push(p);
        }
        !grew
    });
}

/// Whether `prim` is the first piece of a limb that leaves the trunk.
fn leaves_the_trunk(prim: &Prim, trunk: &[Piece]) -> bool {
    let Some(p) = Piece::of(prim) else {
        return false;
    };
    let (mid, r) = axis_at(trunk, p.a[2]);
    let out = |q: [f64; 3]| ((q[0] - mid[0]).powi(2) + (q[1] - mid[1]).powi(2)).sqrt();
    !p.trunk && p.a[2] > 6.0 && out(p.a) <= r + 1.0 && out(p.b) > r
}

/// Cuts the limb whose first piece is `prim` down to a stub of about `long` Voxels: the stub,
/// and what of the piece is gone.
fn stub(prim: &Prim, long: f64) -> Option<(Prim, Piece)> {
    let p = Piece::of(prim)?;
    let len = distance(minus(p.b, p.a));
    let t = (long / len.max(1e-9)).min(0.6);
    Some((snapped(prim, t), p.past(t)))
}

/// What a very old living tree has suffered, drawn from the tree's `seed`: its broken top, its
/// lost limbs and its hollow. Parts are taken away from the grown `wood` and `leaf`.
pub(super) fn age(
    wood: &mut Vec<Prim>,
    leaf: &mut Vec<Prim>,
    seed: u64,
    cube: [i32; 3],
) -> (Option<Hollow>, bool) {
    let mut draws = Draws {
        seed: seed ^ OLD_SALT,
        cube,
        drawn: 0,
    };
    // Every draw is made whatever the others say, so that one share does not move another.
    let (broken, losing, hollows) = (draws.next(), draws.next(), draws.next());
    let top_at = draws.between(TOP_AT);
    let trunk = trunk_of(wood);
    let top = trunk.last().map_or(0.0, |p| p.b[2]);
    let hollow = (hollows < HOLLOW)
        .then(|| hollow(&trunk, &mut draws))
        .flatten();
    let cut = (broken < BROKEN_TOP).then_some(top_at * top);
    let mut gone = Vec::new();
    if losing < LOST_LIMBS {
        for prim in wood.iter_mut() {
            if leaves_the_trunk(prim, &trunk)
                && draws.next() < LIMBS_LOST
                && let Some((short, lost)) = stub(prim, draws.between(STUB))
            {
                *prim = short;
                gone.push(lost);
            }
        }
    }
    if let Some(cut) = cut {
        gone.extend(break_at(wood, cut));
    }
    if gone.is_empty() {
        return (hollow, false);
    }
    prune(wood, &mut gone);
    leaf.retain_mut(|prim| {
        // A mass of the coarse levels stands for a part of the crown, and a far tree has no
        // other: it stays, and is no higher than the break.
        if prim.lo & !CENTER_CLAIM >= 5 {
            if let Some(cut) = cut {
                lower(prim, cut + 10.0);
            }
            return true;
        }
        // A clump of leaves goes with the wood it is nearest to; a hanging strand by where it
        // starts.
        let c = match prim.center_local() {
            Some(c) => c,
            None => Piece::of(prim).map_or([0.0; 3], |p| p.a),
        };
        if cut.is_some_and(|cut| c[2] > cut + 10.0) {
            return false;
        }
        let r = prim.sphere().1;
        let lost = nearest(c, gone.iter().copied());
        lost > 2.0 * r + 10.0 || nearest(c, wood.iter().filter_map(Piece::of)) <= lost + 0.5 * r
    });
    (hollow, true)
}

/// Makes a mass of leaves end no higher than `top`.
fn lower(prim: &mut Prim, top: f64) {
    let top = top as f32;
    match &mut prim.shape {
        Shape::Blob { c, r } if c[2] + r[2] > top => {
            let bottom = (c[2] - r[2]).min(top - 4.0);
            r[2] = 0.5 * (top - bottom);
            c[2] = bottom + r[2];
        }
        Shape::Cone { base, height, .. } if base[2] + *height > top => {
            base[2] = base[2].min(top - 4.0);
            *height = top - base[2];
        }
        _ => {}
    }
}

/// Strips a grown tree down to the dead wood that it is: no leaf, no twig, grey wood, and
/// standing, broken to a stump or lying.
pub(super) fn strip(
    wood: &mut Vec<Prim>,
    leaf: &mut Vec<Prim>,
    dead: Dead,
    seed: u64,
    cube: [i32; 3],
) {
    let mut draws = Draws {
        seed: seed ^ OLD_SALT,
        cube,
        drawn: 0,
    };
    leaf.clear();
    wood.retain(|prim| prim.trunk || Piece::of(prim).is_none_or(|p| p.ra.max(p.rb) >= TWIG));
    for prim in wood.iter_mut() {
        // A birch's dead wood stays white.
        if prim.material != species::BIRCH_BARK {
            prim.material = bark::GREY_WOOD;
        }
        // No crown hides the upper trunk of dead wood: it is seen as wide as it is.
        if prim.trunk
            && let Some(p) = Piece::of(prim)
        {
            prim.width = (p.ra + p.rb) as f32;
        }
    }
    let trunk = trunk_of(wood);
    let top = trunk.last().map_or(0.0, |p| p.b[2]);
    match dead {
        Dead::Standing => {
            if draws.next() < SNAPPED {
                let mut gone = break_at(wood, draws.between(SNAPPED_AT) * top);
                prune(wood, &mut gone);
            }
        }
        Dead::Stump => {
            let cut = draws.between(STUMP_HIGH).min(0.6 * top);
            let mut gone = break_at(wood, cut);
            prune(wood, &mut gone);
        }
        Dead::Fallen(lie) => {
            // Limbs are broken short.
            let mut gone = Vec::new();
            for prim in wood.iter_mut() {
                if leaves_the_trunk(prim, &trunk)
                    && let Some((short, lost)) = stub(prim, draws.between(STUB))
                {
                    *prim = short;
                    gone.push(lost);
                }
            }
            gone.extend(break_at(wood, lie.long.min(0.9 * top)));
            prune(wood, &mut gone);
            // Only the trunk and its stubs lie: the flare, the knees and the walls of a
            // buttress are left out.
            let chain = trunk_of(wood).len();
            let mut at = 0;
            wood.retain(|prim| {
                if !prim.trunk {
                    return Piece::of(prim).is_some();
                }
                if Piece::of(prim).is_none() {
                    return false;
                }
                at += 1;
                at <= chain
            });
            lay(wood, &trunk_of(wood), lie);
        }
    }
}

/// Lays the standing `wood` down along the lie: its height runs along the ground, its trunk
/// straightened, resting on the ground with its middle over the anchor.
fn lay(wood: &mut Vec<Prim>, trunk: &[Piece], lie: Lie) {
    let top = trunk.last().map_or(1.0, |p| p.b[2]).max(1.0);
    let foot = -EMBED * M;
    let way = lie.way;
    let across = [-way[1], way[0]];
    // The ground's height over the anchor's, `s` along the trunk from its middle.
    let ground = |s: f64| {
        let t = ((s + 0.5 * lie.long) / lie.long).clamp(0.0, 1.0);
        lie.ends[0] + (lie.ends[1] - lie.ends[0]) * t
    };
    // The trunk rests on the line between the ends' heights, sunk a little into it.
    let at = |p: [f64; 3]| -> [f64; 3] {
        let z = p[2].clamp(foot, top);
        let (mid, r) = axis_at(trunk, z);
        let (out, up) = (p[0] - mid[0], p[1] - mid[1]);
        let s = p[2] - 0.5 * top;
        [
            way[0] * s + across[0] * out,
            way[1] * s + across[1] * out,
            ground(s) + (1.0 - SUNK) * r + up,
        ]
    };
    let mut first = true;
    wood.retain_mut(|prim| {
        let Some(p) = Piece::of(prim) else {
            return false;
        };
        let (a, b) = (at(p.a), at(p.b));
        // A stub that would go into the ground is left out.
        if !p.trunk && b[2] < ground(p.b[2] - 0.5 * top) {
            return false;
        }
        let ab = as_f32(minus(b, a));
        match &mut prim.shape {
            Shape::Limb {
                a: from,
                ab: to,
                rooted,
                ..
            } => {
                (*from, *to, *rooted) = (as_f32(a), ab, false);
            }
            Shape::Snag(s) => (s.a, s.ab, s.rooted) = (as_f32(a), ab, false),
            _ => {}
        }
        // The foot tore from the ground: its end is torn too, where the trunk goes on past the
        // first piece.
        if first && let Shape::Limb { ra, rb, .. } = prim.shape {
            prim.shape = Shape::Snag(Snag {
                a: as_f32(b),
                ab: as_f32(minus(a, b)),
                ra: rb,
                rb: ra,
                rooted: false,
            });
        }
        first = false;
        true
    });
}

/// The extents of a dead tree's wood, which has been broken and moved.
pub(super) fn extents_of(wood: &[Prim]) -> Extents {
    let mut e = Extents {
        bound: 0.0,
        low: 0.0,
        high: 0.0,
        side: 0.0,
    };
    for prim in wood {
        let (c, r) = prim.sphere();
        e.bound = e.bound.max(distance(c) + r);
        e.high = e.high.max(c[2] + r);
        e.side = e.side.max((c[0] * c[0] + c[1] * c[1]).sqrt() + r);
        // A sphere round a lying trunk reaches far under it: its ends say how low it is.
        e.low = e
            .low
            .min(Piece::of(prim).map_or(-EMBED * M - r.min(3.0), |p| {
                (p.a[2] - p.ra).min(p.b[2] - p.rb)
            }));
    }
    e
}

// ---- Hollows ------------------------------------------------------------------------------

/// A cavity in a trunk, with a door to it at its foot. In Voxels, in the tree's frame.
#[derive(Clone, Copy, Debug)]
pub(super) struct Hollow {
    floor: f32,
    roof: f32,
    door_top: f32,
    /// The trunk's middle at the floor and at the roof.
    mid: [[f32; 2]; 2],
    /// The cavity's radius, and how far out the door is cut.
    inner: f32,
    outer: f32,
    /// The way the door faces.
    door: [f32; 2],
}

/// The hollow of a `trunk` whose foot is thick enough to keep a wall, drawn from `draws`.
fn hollow(trunk: &[Piece], draws: &mut Draws) -> Option<Hollow> {
    let top = trunk.last()?.b[2];
    let floor = 1.0;
    let (_, at_floor) = axis_at(trunk, floor);
    let roof = draws
        .between((14.0, 28.0))
        .min(floor + 2.2 * at_floor)
        .min(0.5 * top);
    let (_, at_roof) = axis_at(trunk, roof);
    let thin = at_floor.min(at_roof);
    let inner = thin - (WALL_SHARE * thin).max(WALL);
    let (x, y) = (draws.between((-1.0, 1.0)), draws.between((-1.0, 1.0)));
    let n = (x * x + y * y).sqrt().max(1e-6);
    (at_floor >= HOLLOW_FROM && inner >= WALL && roof > floor + 6.0).then(|| Hollow {
        floor: floor as f32,
        roof: roof as f32,
        door_top: (floor + draws.between((9.0, 16.0))).min(roof) as f32,
        mid: [floor, roof].map(|z| axis_at(trunk, z).0.map(|c| c as f32)),
        inner: inner as f32,
        outer: (2.5 * at_floor) as f32,
        door: [(x / n) as f32, (y / n) as f32],
    })
}

impl Hollow {
    /// What a hash of the Plants takes of it.
    pub(super) fn numbers(&self) -> [f64; 4] {
        [self.floor, self.roof, self.inner, self.door_top].map(f64::from)
    }

    /// Whether the point `p` of the tree's frame is air that the hollow has left, for Voxels
    /// `size` wide.
    pub(super) fn holds(&self, p: [f64; 3], size: f64) -> bool {
        let (floor, roof) = (f64::from(self.floor), f64::from(self.roof));
        if size > HOLLOW_UP_TO || p[2] < floor || p[2] > roof {
            return false;
        }
        let t = (p[2] - floor) / (roof - floor);
        let [x, y]: [f64; 2] = std::array::from_fn(|i| {
            let (a, b) = (f64::from(self.mid[0][i]), f64::from(self.mid[1][i]));
            p[i] - (a + (b - a) * t)
        });
        let q = (x * x + y * y).sqrt();
        let inner = f64::from(self.inner);
        if q <= inner {
            return true;
        }
        if p[2] > f64::from(self.door_top) || q > f64::from(self.outer) {
            return false;
        }
        let [dx, dy] = self.door.map(f64::from);
        x * dx + y * dy > 0.0 && (x * dy - y * dx).abs() <= inner.min(4.5)
    }

    /// Whether the wood at `p` is the hollow's wall, whose inner face is dark.
    pub(super) fn lines(&self, p: [f64; 3], size: f64) -> bool {
        let wider = Hollow {
            floor: self.floor - 1.5,
            roof: self.roof + 1.5,
            inner: self.inner + 1.5,
            ..*self
        };
        wider.holds(p, size)
    }

    /// Whether it is a room: in a trunk over 2.5 m across.
    pub(super) fn is_room(&self) -> bool {
        let inner = f64::from(self.inner);
        2.0 * (inner + (WALL_SHARE * inner / (1.0 - WALL_SHARE)).max(WALL)) > ROOM_ACROSS
    }
}

/// A hollow room in a trunk, as the generator lists it for the game.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HollowRoom {
    /// The middle of its floor, on the Planet, in Voxels.
    pub floor: [f64; 3],
    pub up: [f64; 3],
    /// Its radius and its height, in Voxels.
    pub radius: f64,
    pub height: f64,
    /// The way its door faces, a unit vector along the ground.
    pub door: [f64; 3],
}

impl Planet {
    /// The hollow rooms of the trees anchored in the box from `low` to `high` (Voxels from the
    /// Planet's centre): a pure function of their sites, in the order of
    /// [`Planet::plant_sites`]. Nothing in play uses them yet.
    pub fn hollow_rooms(&self, low: [f64; 3], high: [f64; 3]) -> Vec<HollowRoom> {
        let mut rooms = Vec::new();
        for cube in self.plants_in_box(Layer::Trees, low, high) {
            for tree in cube.iter() {
                if (0..3).any(|a| tree.anchor[a] < low[a] || tree.anchor[a] >= high[a]) {
                    continue;
                }
                if let Some(room) = tree.room() {
                    rooms.push(room);
                }
            }
        }
        rooms
    }
}

impl Tree {
    /// Its hollow room, if it has one.
    pub(super) fn room(&self) -> Option<HollowRoom> {
        let h = self.hollow.filter(Hollow::is_room)?;
        let [ahead, aside, up] = self.frame;
        let floor = f64::from(h.floor);
        Some(HollowRoom {
            floor: self.world_of_local([f64::from(h.mid[0][0]), f64::from(h.mid[0][1]), floor]),
            up,
            radius: f64::from(h.inner),
            height: f64::from(h.roof) - floor,
            door: std::array::from_fn(|i| {
                ahead[i] * f64::from(h.door[0]) + aside[i] * f64::from(h.door[1])
            }),
        })
    }
}

/// The tree's shaping as a fallen trunk takes it: it grew as crowded as it was, but its wind's
/// bend and its lean are left out, as they would be across the ground.
pub(super) fn straight(shaping: &Shaping) -> Shaping {
    Shaping::even(shaping.mean_crowd())
}
