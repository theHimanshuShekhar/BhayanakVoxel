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
use super::place::{Site, Spot, Stand, cube_of};
use super::shape::as_f32;
use super::splinter;
use super::tree::Unrolled;
use super::*;
use crate::biomes::Biome;
use crate::detail;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;
use std::rc::Rc;

// ---- The shares ---------------------------------------------------------------------------

/// The share of a forest's trees that is dead wood, times the Biome's `dead` (`biomes.toml`).
const DEAD_SHARE: f64 = 0.05;
/// The share in an old forest, and the most that any place has.
const OLD_FOREST_DEAD: f64 = 0.1;
/// Of the dead: the weights of standing, fallen and a broken stump, and the same where the
/// Biome's dead wood lies (`dead_lies`: the Jungle).
const STATES: [f64; 3] = [1.0, 1.0, 1.0];
const STATES_LIE: [f64; 3] = [1.0, 6.0, 2.0];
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
/// The limbs of dead wood that keep their first piece however thin it is.
const ARMS: usize = 16;
/// What a broken top leaves of a living crown: at least this share of its clumps of leaves.
const CROWN_LEFT: f64 = 0.4;
/// The least a mass of leaves is made of what it was: a far tree does not lose its crown.
const MASS_LEAST: f64 = 0.1;
/// The longest and the shortest fallen trunk, in Voxels: its ends stay within the trees' reach.
const LONGEST: f64 = 17.0 * M;
const SHORTEST: f64 = 4.0 * M;
/// How long the stub of a lost limb is, in Voxels.
const STUB: (f64, f64) = (5.0, 14.0);
/// The share of its radius that a fallen trunk has sunk into the ground.
const SUNK: f64 = 0.2;
/// The furthest the ground under one end of a fallen trunk is above or below the anchor, the
/// furthest it bulges over the line between the ends (and lifts the trunk), and the most air
/// left under the trunk, in Voxels.
const END_DROP: f64 = 9.0;
const BULGE: f64 = 4.0;
const DIP: f64 = 6.0;
/// The room under a wet place: the trunk stays this far, in metres, from river and lake water.
const DRY_BAND: f64 = 1.0;

/// A storm gap is where this noise is over [`STORM_FROM`]: patches some 10 to 20 m across.
const STORM_CELL: i32 = 256;
const STORM_FROM: f64 = 0.68;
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
/// How much of its foot's radius a fallen trunk has lost at its top.
const TAPER: f64 = 0.25;
/// How deep a tear goes, as a share of its longest splinter, and the Voxels of the rim that a
/// long splinter is wide.
const TEAR: f64 = 1.5;
const SPLINTER_WIDE: f64 = 3.5;
/// The deepest furrow of a weathered trunk, as a share of its radius, and the Voxels round the
/// trunk's foot that one is wide.
const FURROW: f64 = 0.1;
const FURROW_WIDE: f64 = 7.0;
/// Bark stays on where its noise is over this, and a white birch has shed it where over that.
const BARK_LEFT: f64 = 0.56;
const BARK_SHED: f64 = 0.64;
/// The half width of a hollow's opening at most, the width of the worn lip round it and how far
/// the lip stands out, in Voxels.
const OPENING: f64 = 4.5;
const LIP: f64 = 2.5;
const LIP_OUT: f64 = 1.6;
/// How far out from the outline the lip's worn wood is bare.
const LIP_BARE: f64 = 1.8;

/// Charred wood, the scar of a fire (`materials.toml`).
pub(super) const CHAR: Material = Material(235);

// ---- Clear of the great feet --------------------------------------------------------------

/// How far from the middle of its trunk, in metres, the buttresses of a redwood and of a jungle
/// giant (#528) and the stilts of a mangrove (#533) go, with a little over.
pub(super) const REDWOOD_FOOT: f64 = 9.0;
pub(super) const JUNGLE_GIANT_FOOT: f64 = 6.5;
pub(super) const MANGROVE_FOOT: f64 = 4.0;
/// Ground this far over the sea, in metres, or higher is out of every mangrove's foot.
const MANGROVE_NEAR: f64 = 4.0;
/// The most cubes of great trunks that a thread keeps.
const FEET_KEPT: usize = 512;

/// The foot of a great trunk: where it stands and how far the foot goes, in Voxels.
type Great = ([f64; 3], f64);

impl Planet {
    /// The great feet of the cube `cube` of sites of the `layer`. No giant and no mangrove ever
    /// dies, so this asks no tree's fate. A thread keeps the last cubes' answers.
    fn great_feet(&self, layer: Layer, cube: [i32; 3]) -> Rc<[Great]> {
        type Kept = BTreeMap<(u64, bool, [i32; 3]), Rc<[Great]>>;
        thread_local! {
            static KEPT: RefCell<Kept> = RefCell::default();
        }
        let key = (self.map.uid(), layer == Layer::Giants, cube);
        if let Some(hit) = KEPT.with(|k| k.borrow().get(&key).cloned()) {
            return hit;
        }
        let feet: Rc<[Great]> = self
            .plant_sites_in(layer, cube, &mut detail::Cache::default())
            .into_iter()
            .filter_map(|site| {
                let foot = match site.kind {
                    Kind::Redwood => REDWOOD_FOOT,
                    Kind::JungleGiant => JUNGLE_GIANT_FOOT,
                    Kind::Mangrove => MANGROVE_FOOT,
                    _ => return None,
                };
                Some((site.spot.anchor, foot * M))
            })
            .collect();
        KEPT.with(|k| {
            let mut kept = k.borrow_mut();
            if kept.len() >= FEET_KEPT {
                kept.clear();
            }
            kept.insert(key, feet.clone());
        });
        feet
    }

    /// Whether any of `points`, on the ground, is in the foot of a giant or of a mangrove.
    pub(super) fn in_a_foot(&self, points: &[[f64; 3]]) -> bool {
        let near_sea = points
            .iter()
            .any(|&p| distance(p) - self.shape.sea < MANGROVE_NEAR * M);
        [
            (Layer::Giants, self.giants, REDWOOD_FOOT),
            (Layer::Trees, near_sea, MANGROVE_FOOT),
        ]
        .into_iter()
        .filter(|&(_, any, _)| any)
        .any(|(layer, _, widest)| {
            let cubes: BTreeSet<[i32; 3]> = points
                .iter()
                .flat_map(|&p| {
                    let low = p.map(|c| cube_of(c - widest * M, layer.cell()));
                    let high = p.map(|c| cube_of(c + widest * M, layer.cell()));
                    (low[0]..=high[0]).flat_map(move |x| {
                        (low[1]..=high[1])
                            .flat_map(move |y| (low[2]..=high[2]).map(move |z| [x, y, z]))
                    })
                })
                .collect();
            cubes.into_iter().any(|cube| {
                self.great_feet(layer, cube)
                    .iter()
                    .any(|&(anchor, foot)| points.iter().any(|&p| beside(anchor, p) < foot))
            })
        })
    }
}

/// How far `p` is from the line up through `anchor`, along the ground.
pub(super) fn beside(anchor: [f64; 3], p: [f64; 3]) -> f64 {
    let r = distance(anchor);
    let up = anchor.map(|c| c / r);
    let off: [f64; 3] = std::array::from_fn(|i| p[i] - anchor[i]);
    let height = dot(off, up);
    distance(std::array::from_fn(|i| off[i] - up[i] * height))
}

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

/// Whether dead wood is made of the trees of a kind. A baobab does not die in this world, the
/// dead wood of a mangrove, stripped or fallen in the water, is not made yet, and a giant of
/// #528 lives (its dead are its own fallen pieces).
pub(super) fn can_die(kind: Kind) -> bool {
    kind.form().is_some()
        && !matches!(
            kind,
            Kind::Baobab | Kind::Mangrove | Kind::Redwood | Kind::JungleGiant
        )
}

#[cfg(test)]
thread_local! {
    static UNHARMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `grow` with no Plant dead and none harmed by its age: the tests that measure a species'
/// own shape grow the same sites by this, as they were before the harm, and leave none out.
#[cfg(test)]
pub(super) fn unharmed<T>(grow: impl FnOnce() -> T) -> T {
    UNHARMED.set(true);
    let grown = grow();
    UNHARMED.set(false);
    grown
}

/// Whether this thread grows inside [`unharmed`].
fn spared() -> bool {
    #[cfg(test)]
    let spared = UNHARMED.get();
    #[cfg(not(test))]
    let spared = false;
    spared
}

/// The share of the trees that are dead wood in the Biome of `row`, in an `old` forest or not,
/// at a texel of `temperature`.
pub(super) fn dead_share(row: &Biome, old: bool, temperature: f64) -> f64 {
    let mut share = DEAD_SHARE * row.dead;
    if old {
        share = (2.0 * share).min(OLD_FOREST_DEAD);
    }
    // A dry or bare row already has its dead rare: the line does not thin it twice.
    if temperature < LINE {
        share = share.min(DEAD_SHARE * LINE_DEAD);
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

    /// The fate of the tree of `site`: `None` if it lives. No dead wood stands in the foot of
    /// a giant or of a mangrove: a tree there lives.
    pub(super) fn fate(&self, site: &Site) -> Option<Fate> {
        let fate = self.drawn_fate(site)?;
        (!self.in_a_foot(&[site.spot.anchor])).then_some(fate)
    }

    /// [`Planet::fate`] as the dice and the ground give it, before the great trunks are asked.
    fn drawn_fate(&self, site: &Site) -> Option<Fate> {
        if spared() || !can_die(site.kind) {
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
    /// ground round the anchor can carry stands or is a stump instead.
    pub(super) fn dead_tree(&self, site: &Site, fate: Fate) -> Dead {
        match fate {
            Fate::Standing => Dead::Standing,
            Fate::Stump => Dead::Stump,
            // Where no ground can carry it, it stands or is broken, as likely the one as the
            // other.
            Fate::Fallen { storm } => self.lie(site, storm).map_or_else(
                || {
                    let dice = site.dice_after(0);
                    let mut draws = Draws {
                        seed: dice.seed ^ LIE_SALT.rotate_left(17),
                        cube: dice.cube,
                        drawn: 0,
                    };
                    // Where more lie than stand, one that cannot lie is broken low.
                    let lies = biomes::table().get(site.spot.biome).dead_lies;
                    if !lies && draws.next() < 0.5 {
                        Dead::Standing
                    } else {
                        Dead::Stump
                    }
                },
                Dead::Fallen,
            ),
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
            const D: f64 = std::f64::consts::FRAC_1_SQRT_2;
            &[
                [1.0, 0.0],
                [0.0, 1.0],
                [-1.0, 0.0],
                [0.0, -1.0],
                [D, D],
                [-D, D],
                [-D, -D],
                [D, -D],
            ]
        };
        [long, 0.6 * long, 0.35 * long]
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
        const PROBES: usize = 17;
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
        // It rests on the highest bump under it, if that does not hold it too high.
        let offs: [f64; PROBES] = std::array::from_fn(|i| {
            let t = i as f64 / (PROBES - 1) as f64;
            heights[i] - here - (ends[0] + (ends[1] - ends[0]) * t)
        });
        let high = offs.into_iter().fold(0.0, f64::max);
        let low = offs.into_iter().fold(high, f64::min);
        if high > BULGE || high - low > DIP || heights.iter().any(|&h| h < LAND_MIN) {
            return None;
        }
        let ends = ends.map(|e| e + high);
        let ups = at.map(|p| {
            let r = distance(p);
            p.map(|c| c / r)
        });
        if let Some(near) = Near::build(&self.map, &ups, 1.0)
            && ups.iter().any(|&up| near.within(up, DRY_BAND))
        {
            return None;
        }
        // Nor does it lie across the foot of a giant or of a mangrove.
        if self.in_a_foot(&at) {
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
}

/// The longest splinter, in Voxels.
const SPLINTER_MOST: f64 = 9.0;

impl Snag {
    /// The longest splinter over the end: thin wood breaks clean, as a splinter of it would be
    /// a lone Voxel.
    pub(super) fn splinter(&self) -> f64 {
        if self.rb < 2.5 {
            return 0.0;
        }
        (1.6 * f64::from(self.rb)).min(SPLINTER_MOST)
    }

    pub(super) fn sphere(&self) -> ([f64; 3], f64) {
        let (a, ab) = (self.a.map(f64::from), self.ab.map(f64::from));
        (
            plus(a, ab, 0.5),
            0.5 * distance(ab) + f64::from(self.ra).max(f64::from(self.rb)) + self.splinter(),
        )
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
        let longest = self.splinter();
        let mut top = len;
        // Under the deepest of the tear the rim says nothing, and is not worked out.
        if longest > 0.0 {
            top += (1.0 - TEAR) * longest;
            if s > top {
                let turn = bark::turns(dot(off, e1), dot(off, e2));
                let splinters = (TAU * rb / SPLINTER_WIDE + 0.5).floor().clamp(5.0, 13.0);
                let seed = crate::hash(
                    JAG_SALT ^ u64::from(self.ra.to_bits()),
                    self.a.map(|c| c.to_bits() as i32),
                );
                let cut = splinter::cut(seed, 1, turn, q, splinters);
                // Flat in the heart, torn to the rim.
                let rim = longest - TEAR * longest * cut;
                top = len + rim * (0.3 + 0.7 * (q / r).min(1.0));
            }
        }
        (s, q, r, top)
    }

    /// How deep inside the piece `p` is, if it is: `a` and `ab` as a coarse level of Voxels of
    /// `size` moves them, no radius under `least`, and below the tear its surface moved out by
    /// what `relief` says of a point `q` from the axis where the radius is `r`.
    pub(super) fn depth(
        &self,
        a: [f64; 3],
        ab: [f64; 3],
        p: [f64; 3],
        (least, size): (f64, f64),
        relief: impl FnOnce(f64, f64) -> f64,
    ) -> Option<f64> {
        let (s, q, r, top) = self.place(a, ab, p, least);
        if s <= 0.0 {
            // The other end is round.
            let q = distance(minus(p, a));
            let r = f64::from(self.ra).max(least);
            return (q <= r).then_some(r - q);
        }
        let len = distance(ab);
        // Over the end only the inner wood stands up: its rim would break into lone Voxels.
        let holds =
            |s: f64, q: f64, r: f64, top: f64| q <= r && s <= top && !(s > len && q > r - 1.5);
        let longest = self.splinter();
        // Where the deepest of the tear ends.
        let full = len + (1.0 - TEAR) * longest;
        if longest == 0.0 || s <= full {
            let r = (r + relief(q, r)).max(0.7 * r);
            return holds(s, q, r, top).then(|| (r - q).min(top - s));
        }
        if !holds(s, q, r, top) {
            return None;
        }
        // A splinter is kept only where it stands on its own wood: every Voxel under it, down
        // the lattice to where the tear ends, is wood too, or its tip would be a lone crumb.
        let w = ab.map(|c| c / len.max(1e-9));
        let k = (1..3).fold(0, |k, i| if w[i].abs() > w[k].abs() { i } else { k });
        let (mut under, mut at) = (p, s);
        while at > full {
            under[k] -= size * w[k].signum();
            let (s, q, r, top) = self.place(a, ab, under, least);
            if !holds(s, q, r, top) {
                return None;
            }
            at = s;
        }
        Some((r - q).min(top - s))
    }

    /// If `p`, inside the piece, is on its torn end, where the wood shows: how far out from the
    /// axis it is, as a share of the radius.
    pub(super) fn on_the_break(&self, p: [f64; 3]) -> Option<f64> {
        let (a, ab) = (self.a.map(f64::from), self.ab.map(f64::from));
        let (s, q, r, top) = self.place(a, ab, p, 0.0);
        (s > 0.0 && top - s < 1.5 && r > 0.0).then(|| q / r)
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

    /// The point of the piece's axis that is nearest `p`, and the radius there.
    fn nearest_on_axis(&self, p: [f64; 3]) -> ([f64; 3], f64) {
        let ab = minus(self.b, self.a);
        let len2 = dot(ab, ab);
        let t = if len2 > 0.0 {
            (dot(minus(p, self.a), ab) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (plus(self.a, ab, t), self.ra + (self.rb - self.ra) * t)
    }

    /// How far `p` is from the piece's axis, and the radius there.
    fn off(&self, p: [f64; 3]) -> (f64, f64) {
        let (at, r) = self.nearest_on_axis(p);
        (distance(minus(p, at)), r)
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

    /// The box from the piece's ends: it holds its axis.
    fn axis_box(&self) -> ([f64; 3], [f64; 3]) {
        (
            std::array::from_fn(|a| self.a[a].min(self.b[a])),
            std::array::from_fn(|a| self.a[a].max(self.b[a])),
        )
    }

    /// A box in the tree's frame that holds every point within [`hold`]'s reach of this piece:
    /// the segment's box widened by the greatest radius and half a Voxel, with room for rounding.
    fn reach_box(&self) -> ([f64; 3], [f64; 3]) {
        let reach = self.ra.max(self.rb) + 0.5 + 1e-4;
        (
            std::array::from_fn(|a| self.a[a].min(self.b[a]) - reach),
            std::array::from_fn(|a| self.a[a].max(self.b[a]) + reach),
        )
    }
}

/// Whether `p` is in the box `(low, high)`.
fn in_box(p: [f64; 3], (low, high): ([f64; 3], [f64; 3])) -> bool {
    (0..3).all(|a| low[a] <= p[a] && p[a] <= high[a])
}

/// How far `p` is from the box from `low` to `high`, along each axis, with `pad` of room for the
/// rounding of the points that the box holds.
fn box_gap(p: [f64; 3], low: [f64; 3], high: [f64; 3], pad: f64) -> [f64; 3] {
    std::array::from_fn(|a| (low[a] - pad - p[a]).max(p[a] - (high[a] + pad)).max(0.0))
}

/// How far `p` is from the nearest axis of `pieces`, whose axes' boxes `boxes` are. A box's gap
/// to `p` is under its distance to the axis, so the axes far past the nearest found are skipped;
/// the nearest of the squared distances has the nearest distance's root (the root never turns
/// one order into another).
fn nearest(p: [f64; 3], pieces: &[Piece], boxes: &[([f64; 3], [f64; 3])]) -> f64 {
    let mut best = f64::INFINITY;
    for (&piece, &(low, high)) in pieces.iter().zip(boxes) {
        let [gx, gy, gz] = box_gap(p, low, high, 1e-9);
        if gx * gx + gy * gy + gz * gz > best {
            continue;
        }
        let (at, _) = piece.nearest_on_axis(p);
        let d = minus(p, at);
        let d2 = dot(d, d);
        if d2 < best {
            best = d2;
        }
    }
    best.sqrt()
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

/// The height of the highest wood, which is far over the trunk's column where it forks.
fn highest(wood: &[Prim]) -> f64 {
    wood.iter()
        .filter_map(Piece::of)
        .fold(0.0, |top, p| top.max(p.a[2]).max(p.b[2]))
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
    let (a, ab, ra, rb, rooted) = match prim.shape {
        Shape::Limb {
            a,
            ab,
            ra,
            rb,
            rooted,
        } => (a, ab, ra, rb, rooted),
        Shape::Snag(s) => (s.a, s.ab, s.ra, s.rb, prim.rooted),
        _ => return *prim,
    };
    let cut = t as f32;
    let (ab, rb) = (ab.map(|c| c * cut), ra + (rb - ra) * cut);
    // Thin wood ends round, as a flat cut across it can leave a lone Voxel.
    let shape = if rb < 2.5 {
        Shape::Limb {
            a,
            ab,
            ra,
            rb,
            rooted,
        }
    } else {
        Shape::Snag(Snag { a, ab, ra, rb })
    };
    Prim {
        shape,
        rooted,
        ..*prim
    }
}

/// Breaks the tree at the height `z`: what wood is above is gone, and a piece that rises
/// through it has a torn end there. Returns what is gone; what grew from that is left for
/// [`prune`].
pub(super) fn break_at(wood: &mut Vec<Prim>, z: f64) -> Vec<Piece> {
    let mut gone = Vec::new();
    wood.retain_mut(|prim| {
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

/// Drops the wood that grew from what is `gone`, and what grew from that, pass after pass until
/// no more comes loose: a builder may make a piece before the one that it grew from.
fn prune(wood: &mut Vec<Prim>, gone: &mut Vec<Piece>) {
    if gone.is_empty() {
        return;
    }
    loop {
        let before = wood.len();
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
        if wood.len() == before {
            break;
        }
    }
}

/// Drops the wood that no other wood holds to the foot: a piece stays if one of its ends is
/// inside a piece that stays, or an end of that one is inside it. What goes is added to `gone`.
fn hold(wood: &mut Vec<Prim>, gone: &mut Vec<Piece>) {
    let pieces: Vec<Option<Piece>> = wood.iter().map(Piece::of).collect();
    let Some(foot) = wood.iter().position(|p| p.trunk && Piece::of(p).is_some()) else {
        return;
    };
    let boxes: Vec<Option<([f64; 3], [f64; 3])>> =
        pieces.iter().map(|p| p.map(|p| p.reach_box())).collect();
    // A piece that is no limb, as a buttress, stays.
    let mut held: Vec<bool> = pieces.iter().map(Option::is_none).collect();
    held[foot] = true;
    let inside = |of: &Piece, end: [f64; 3]| {
        let (d, r) = of.off(end);
        d <= r + 0.5
    };
    let mut next = vec![foot];
    while let Some(i) = next.pop() {
        let (Some(from), Some(from_box)) = (pieces[i], boxes[i]) else {
            continue;
        };
        for (j, to) in pieces.iter().enumerate() {
            let (Some(to), Some(to_box)) = (to, boxes[j]) else {
                continue;
            };
            if held[j] {
                continue;
            }
            // The ends of one piece are in the other's box only if the boxes overlap at all.
            if (0..3).any(|a| from_box.0[a] > to_box.1[a] || to_box.0[a] > from_box.1[a]) {
                continue;
            }
            // The four ends are each inside the other piece only if they are in its box first.
            if !(in_box(to.a, from_box)
                || in_box(to.b, from_box)
                || in_box(from.a, to_box)
                || in_box(from.b, to_box))
            {
                continue;
            }
            if inside(&from, to.a)
                || inside(&from, to.b)
                || inside(to, from.a)
                || inside(to, from.b)
            {
                held[j] = true;
                next.push(j);
            }
        }
    }
    let mut held = held.into_iter().zip(pieces);
    wood.retain(|_| {
        let (stays, piece) = held.next().unwrap_or((true, None));
        if !stays {
            gone.extend(piece);
        }
        stays
    });
}

/// Whether `prim` is the first piece of a limb that leaves the trunk.
fn leaves_the_trunk(prim: &Prim, trunk: &[Piece]) -> bool {
    let Some(p) = Piece::of(prim) else {
        return false;
    };
    let (mid, r) = axis_at(trunk, p.a[2]);
    let out = |q: [f64; 3]| {
        let (x, y) = (q[0] - mid[0], q[1] - mid[1]);
        (x * x + y * y).sqrt()
    };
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
    if spared() {
        return (None, false);
    }
    let mut draws = Draws {
        seed: seed ^ OLD_SALT,
        cube,
        drawn: 0,
    };
    // Every draw is made whatever the others say, so that one share does not move another.
    let (broken, losing, hollows) = (draws.next(), draws.next(), draws.next());
    let top_at = draws.between(TOP_AT);
    let trunk = trunk_of(wood);
    let top = highest(wood);
    let whole: Vec<Piece> = wood.iter().filter_map(Piece::of).collect();
    let hollow = (hollows < HOLLOW)
        .then(|| hollow(&trunk, &mut draws))
        .flatten();
    // A broken top takes no more than leaves a part of the crown to live on.
    let cut = (broken < BROKEN_TOP).then(|| (top_at * top).max(height_of_leaf(leaf, CROWN_LEFT)));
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
    hold(wood, &mut gone);
    let stays = carried(leaf, &whole, wood, cut);
    // A mass of the coarse levels stands for a part of the crown, and a far tree has no other:
    // it is made smaller by the share of the leaf inside it that is gone.
    let clumps: Vec<([f64; 3], f64, bool)> = leaf
        .iter()
        .zip(&stays)
        .filter(|(p, _)| !is_mass(p))
        .filter_map(|(p, &stays)| {
            let r = reach_of(p)?.r;
            p.center_local().map(|c| (c, r[0] * r[1] * r[2], stays))
        })
        .collect();
    let share_of = |kept: f64, all: f64, or: f64| if all > 0.0 { kept / all } else { or };
    let crown = share_of(
        clumps.iter().filter(|c| c.2).map(|c| c.1).sum(),
        clumps.iter().map(|c| c.1).sum(),
        1.0,
    );
    let mut stays = stays.into_iter();
    leaf.retain_mut(|prim| {
        let stays = stays.next().unwrap_or(true);
        if !is_mass(prim) {
            return stays;
        }
        let (c, r) = prim.sphere();
        let (mut all, mut kept) = (0.0, 0.0);
        for &(at, size, stays) in &clumps {
            if distance(minus(at, c)) <= r {
                all += size;
                kept += if stays { size } else { 0.0 };
            }
        }
        let share = share_of(kept, all, crown);
        shrink(prim, share.max(MASS_LEAST));
        if let Some(cut) = cut {
            lower(prim, cut + 10.0);
        }
        true
    });
    (hollow, true)
}

/// The points of a leaf prim that may touch: its centre for a blob or a cone, or the three points
/// of its axis; how far it reaches round them along each axis; and the box that holds the points.
#[derive(Clone, Copy)]
struct Reach {
    points: [[f64; 3]; 3],
    /// How many of `points` are used: 1 for a blob or a cone, whose points are its centre, else 3.
    count: usize,
    /// The middle point: the centre for a blob or a cone, else the axis's middle.
    mid: [f64; 3],
    r: [f64; 3],
    /// The least and greatest corners of the points used.
    low: [f64; 3],
    high: [f64; 3],
}

/// A clump or a strand of leaves as the points of it that may touch, and how far round them it
/// reaches along each axis.
fn reach_of(prim: &Prim) -> Option<Reach> {
    let (points, count, mid, r) = match prim.shape {
        Shape::Blob { c, r } => {
            let c = c.map(f64::from);
            ([c; 3], 1, c, r.map(f64::from))
        }
        Shape::Cone { height, radius, .. } => {
            let c = prim.center_local()?;
            let r = f64::from(radius);
            ([c; 3], 1, c, [r, r, 0.5 * f64::from(height)])
        }
        _ => {
            let p = Piece::of(prim)?;
            let mid = plus(p.a, minus(p.b, p.a), 0.5);
            ([p.a, mid, p.b], 3, mid, [p.ra.max(p.rb); 3])
        }
    };
    let used = &points[..count];
    let low = std::array::from_fn(|a| used.iter().map(|p| p[a]).fold(f64::INFINITY, f64::min));
    let high = std::array::from_fn(|a| used.iter().map(|p| p[a]).fold(f64::NEG_INFINITY, f64::max));
    Some(Reach {
        points,
        count,
        mid,
        r,
        low,
        high,
    })
}

/// Whether two points are within `reach` of each other, along each axis of the tree's frame.
fn within(a: [f64; 3], b: [f64; 3], reach: [f64; 3]) -> bool {
    let d = minus(a, b);
    let mut sum = 0.0;
    for i in 0..3 {
        let c = d[i] / reach[i].max(0.5);
        let c = c * c;
        // The terms are not negative: one over the whole is over the sum.
        if c > 1.0 {
            return false;
        }
        sum += c;
    }
    sum <= 1.0
}

/// Which of the leaves stay on a tree whose wood was `whole` and now is `wood`: those of which
/// the wood that was nearest is still there, and that touch the wood or a leaf that does. The
/// masses of the coarse levels are left to the caller.
fn carried(leaf: &[Prim], whole: &[Piece], wood: &[Prim], cut: Option<f64>) -> Vec<bool> {
    let kept: Vec<Piece> = wood.iter().filter_map(Piece::of).collect();
    let kept_boxes: Vec<([f64; 3], [f64; 3])> = kept.iter().map(Piece::axis_box).collect();
    let whole_boxes: Vec<([f64; 3], [f64; 3])> = whole.iter().map(Piece::axis_box).collect();
    let reaches: Vec<Option<Reach>> = leaf
        .iter()
        .map(|p| if is_mass(p) { None } else { reach_of(p) })
        .collect();
    let on: Vec<bool> = reaches
        .iter()
        .map(|reach| {
            reach.is_some_and(|reach| {
                cut.is_none_or(|cut| reach.mid[2] <= cut + 10.0)
                    && nearest(reach.points[0], &kept, &kept_boxes)
                        <= nearest(reach.points[0], whole, &whole_boxes) + 0.5
            })
        })
        .collect();
    let mut held = vec![false; leaf.len()];
    let mut next = Vec::new();
    for (i, reach) in reaches.iter().enumerate() {
        let Some(reach) = reach else { continue };
        if !on[i] {
            continue;
        }
        let touches = reach.points[..reach.count].iter().any(|&p| {
            kept.iter().zip(&kept_boxes).any(|(&piece, &(low, high))| {
                // A box's gap to `p` is under its distance to the axis, and the radius there is at
                // most the piece's widest, so a piece far enough is passed over.
                let widest = piece.ra.max(piece.rb) + 1e-9;
                let gap = box_gap(p, low, high, 1e-9);
                if (0..3).any(|a| gap[a] > (reach.r[a] + widest).max(0.5)) {
                    return false;
                }
                let (at, wide) = piece.nearest_on_axis(p);
                within(p, at, reach.r.map(|c| c + wide))
            })
        });
        if touches {
            held[i] = true;
            next.push(i);
        }
    }
    while let Some(i) = next.pop() {
        let Some(from) = reaches[i] else {
            continue;
        };
        for (j, to) in reaches.iter().enumerate() {
            let Some(to) = to else { continue };
            if !on[j] || held[j] {
                continue;
            }
            let near = [0, 1, 2].map(|a| from.r[a] + to.r[a]);
            // Points in the two boxes are at least the boxes' gap apart along that axis, and
            // `within` has no use for a gap over its reach.
            let apart = (0..3).any(|a| {
                (from.low[a] - to.high[a]).max(to.low[a] - from.high[a]) > near[a].max(0.5) + 1e-9
            });
            if apart {
                continue;
            }
            let touches = from.points[..from.count]
                .iter()
                .any(|&a| to.points[..to.count].iter().any(|&b| within(a, b, near)));
            if touches {
                held[j] = true;
                next.push(j);
            }
        }
    }
    held
}

/// Whether a leaf prim is a mass of the coarse levels, which stands for a part of the crown.
fn is_mass(prim: &Prim) -> bool {
    prim.lo & !CENTER_CLAIM >= 5
}

/// The height under which the share `under` of the clumps of leaves are.
fn height_of_leaf(leaf: &[Prim], under: f64) -> f64 {
    let mut heights: Vec<f64> = leaf
        .iter()
        .filter(|p| !is_mass(p))
        .filter_map(|p| p.center_local().map(|c| c[2]))
        .collect();
    heights.sort_unstable_by(f64::total_cmp);
    let at = (under * heights.len() as f64) as usize;
    heights.get(at).copied().unwrap_or(0.0)
}

/// Makes a mass of leaves hold the share `share` of what it held.
fn shrink(prim: &mut Prim, share: f64) {
    let by = super::crown::cube_root(share) as f32;
    match &mut prim.shape {
        Shape::Blob { r, .. } => *r = r.map(|c| c * by),
        Shape::Cone { height, radius, .. } => (*height, *radius) = (*height * by, *radius * by),
        _ => {}
    }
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

/// Takes the twigs off the `wood`: every piece thinner than [`TWIG`] that is not the trunk, but
/// for the first pieces of its [`ARMS`] thickest limbs, or a slim tree would be a bare pole.
fn shed_twigs(wood: &mut Vec<Prim>) {
    let trunk = trunk_of(wood);
    let thick = |prim: &Prim| Piece::of(prim).map_or(0.0, |p| p.ra.max(p.rb));
    let mut arms: Vec<usize> = (0..wood.len())
        .filter(|&i| leaves_the_trunk(&wood[i], &trunk))
        .collect();
    // A stable sort: of limbs as thick as each other, the first grown.
    arms.sort_by(|&a, &b| thick(&wood[b]).total_cmp(&thick(&wood[a])));
    arms.truncate(ARMS);
    let mut at = 0;
    wood.retain(|prim| {
        let arm = arms.contains(&at);
        at += 1;
        arm || prim.trunk || Piece::of(prim).is_none() || thick(prim) >= TWIG
    });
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
    shed_twigs(wood);
    // A limb does not stay in the air where the twig that it grew from has fallen.
    hold(wood, &mut Vec::new());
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
                let high = highest(wood);
                let mut gone = break_at(wood, draws.between(SNAPPED_AT) * high);
                prune(wood, &mut gone);
                hold(wood, &mut gone);
                tear_the_top(wood, &gone);
            }
        }
        Dead::Stump => {
            let cut = draws.between(STUMP_HIGH).min(0.6 * top);
            let mut gone = break_at(wood, cut);
            prune(wood, &mut gone);
            hold(wood, &mut gone);
            tear_the_top(wood, &gone);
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
            hold(wood, &mut gone);
            tear_the_top(wood, &gone);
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

/// Tears the top of a trunk that lost wood: where the break fell at a joint of two pieces, the
/// short one over it is pruned away and the one under it would end round.
fn tear_the_top(wood: &mut [Prim], gone: &[Piece]) {
    let Some(end) = trunk_of(wood).pop().filter(|_| !gone.is_empty()) else {
        return;
    };
    if let Some(prim) = wood.iter_mut().find(|p| {
        p.trunk
            && matches!(p.shape, Shape::Limb { .. })
            && Piece::of(p).is_some_and(|p| distance(minus(p.b, end.b)) < 0.5)
    }) {
        *prim = snapped(prim, 1.0);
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
    // It tapers from its foot to where it broke.
    let taper = |z: f64| 1.0 - TAPER * ((z - foot) / (top - foot).max(1.0)).clamp(0.0, 1.0);
    // The trunk rests on the line between the ends' heights, sunk a little into it.
    let at = |p: [f64; 3]| -> [f64; 3] {
        let z = p[2].clamp(foot, top);
        let (mid, r) = axis_at(trunk, z);
        let thin = taper(z);
        let (out, up) = ((p[0] - mid[0]) * thin, (p[1] - mid[1]) * thin);
        let r = r * thin;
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
                ra,
                rb,
                rooted,
            } => {
                (*from, *to, *rooted) = (as_f32(a), ab, false);
                if p.trunk {
                    (*ra, *rb) = ((p.ra * taper(p.a[2])) as f32, (p.rb * taper(p.b[2])) as f32);
                }
            }
            Shape::Snag(s) => {
                (s.a, s.ab) = (as_f32(a), ab);
                if p.trunk {
                    (s.ra, s.rb) = ((p.ra * taper(p.a[2])) as f32, (p.rb * taper(p.b[2])) as f32);
                }
            }
            _ => {}
        }
        if p.trunk {
            prim.width = (p.ra * taper(p.a[2]) + p.rb * taper(p.b[2])) as f32;
        }
        // The foot tore from the ground: its end is torn too, where the trunk goes on past the
        // first piece.
        if first && let Shape::Limb { ra, rb, .. } = prim.shape {
            prim.shape = Shape::Snag(Snag {
                a: as_f32(b),
                ab: as_f32(minus(a, b)),
                ra: rb,
                rb: ra,
            });
        }
        prim.rooted = false;
        first = false;
        true
    });
    tear_the_foot(wood);
}

/// A trunk broken so short that one torn piece is all of it: its foot's half is made a torn
/// piece of its own, the other way round.
fn tear_the_foot(wood: &mut Vec<Prim>) {
    let Some(first) = wood.first_mut() else {
        return;
    };
    let Shape::Snag(s) = first.shape else {
        return;
    };
    // The reversed foot of a longer trunk is followed by wood that goes on from its `a`.
    let goes_on = |prim: &Prim| {
        prim.trunk
            && Piece::of(prim).is_some_and(|p| distance(minus(p.a, s.a.map(f64::from))) < 0.5)
    };
    let (ra, rb) = (s.ra, s.rb);
    let half = s.ab.map(|c| 0.5 * c);
    let mid: [f32; 3] = std::array::from_fn(|i| s.a[i] + half[i]);
    let waist = 0.5 * (ra + rb);
    let foot = Prim {
        shape: Shape::Snag(Snag {
            a: mid,
            ab: half.map(|c| -c),
            ra: waist,
            rb: ra,
        }),
        ..*first
    };
    let head = Prim {
        shape: Shape::Snag(Snag {
            a: mid,
            ab: half,
            ra: waist,
            rb,
        }),
        ..*first
    };
    if !wood[1..].iter().any(goes_on) {
        wood[0] = head;
        wood.insert(1, foot);
    }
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

// ---- A weathered trunk --------------------------------------------------------------------

impl Tree {
    /// What the weather has left of a dead trunk at the place `at`: bare grey wood, streaked and
    /// cracked along its length, with patches of the kind's own bark still on it. A white
    /// birch's dead wood keeps most of its bark.
    pub(super) fn weathered(&self, at: &Unrolled, fine: bool) -> bark::Skin {
        let (w, u, v) = (at.wrap, at.u, at.v);
        let patch = w.noise(u, v, 9.0, 24.0, 181) + 0.35 * (w.noise(u, v, 3.0, 6.0, 182) - 0.5);
        let barked = if self.bark == species::BIRCH_BARK {
            patch <= BARK_SHED
        } else {
            patch > BARK_LEFT
        };
        // Not a perfect round.
        let lumps = 0.14 * at.r * (w.noise(u, v, 12.0, 22.0, 185) - 0.65);
        if barked {
            let mut skin = match bark::style(self.bark) {
                Some(style) if fine => bark::pattern(style, w, u, v, at.h),
                _ => bark::Skin {
                    relief: 0.0,
                    material: self.bark,
                },
            };
            // What is left of the bark stands proud of the bare wood.
            skin.relief = 0.5 * skin.relief.max(-0.6) + 0.3 + lumps;
            return skin;
        }
        let ridges = (TAU * f64::from(self.girth) / FURROW_WIDE + 0.5)
            .floor()
            .clamp(5.0, 22.0);
        let turn = u / w.around;
        let deep = splinter::furrow(self.seed, turn - turn.floor(), v, ridges);
        let cracked = deep > 0.7 && w.noise(u, v, 4.0, 28.0, 183) > 0.45;
        let streak = w.noise(u, v, 2.0, 20.0, 184);
        let material = match () {
            _ if !fine => bark::GREY_WOOD,
            _ if cracked => bark::OAK_FURROW,
            _ if streak > 0.68 => bark::BEECH_PLAIN,
            _ if streak < 0.3 => bark::PINE_GREY,
            _ => bark::GREY_WOOD,
        };
        let crack = if cracked { 0.8 } else { 0.0 };
        bark::Skin {
            relief: lumps - FURROW * at.r * deep - crack,
            material,
        }
    }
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
        q <= f64::from(self.outer) && self.outline([x, y], p[2], 0.0).is_some_and(|d| d <= 0.0)
    }

    /// The point `p` of the tree's frame from the trunk's middle at its height.
    fn off_middle(&self, p: [f64; 3]) -> [f64; 2] {
        let (floor, roof) = (f64::from(self.floor), f64::from(self.roof));
        let t = ((p[2] - floor) / (roof - floor)).clamp(0.0, 1.0);
        std::array::from_fn(|i| {
            let (a, b) = (f64::from(self.mid[0][i]), f64::from(self.mid[1][i]));
            p[i] - (a + (b - a) * t)
        })
    }

    /// How far outside the ragged outline of the opening `[x, y]` from the trunk's middle is at
    /// the height `z`, in Voxels and negative inside it, with the opening `grow` wider and
    /// higher: `None` on the far side of the trunk. It is narrower at the top than at the foot,
    /// each side torn its own way, and it ends in a crooked point.
    fn outline(&self, [x, y]: [f64; 2], z: f64, grow: f64) -> Option<f64> {
        let [dx, dy] = self.door.map(f64::from);
        if x * dx + y * dy <= 0.0 {
            return None;
        }
        let aside = x * dy - y * dx;
        let lat = aside.abs();
        let (floor, top) = (f64::from(self.floor), f64::from(self.door_top));
        let half = f64::from(self.inner).min(OPENING);
        let up = ((z - floor) / (top - floor).max(1.0)).clamp(0.0, 1.0);
        let jag = |cell: f64, side: i32| {
            let seed = JAG_SALT ^ u64::from(self.inner.to_bits());
            let at = [cell.floor() as i32, side, self.door[0].to_bits() as i32];
            (crate::hash(seed, at) % 1024) as f64 / 511.5 - 1.0
        };
        let side = i32::from(aside > 0.0);
        // Each side torn its own way, and the point off the middle.
        let wide = half * (1.15 - 0.6 * up * up) * (1.0 + 0.12 * jag(0.0, 3 + side))
            + 1.3 * jag(z / 2.5, side)
            + 0.5 * jag(z / 1.2, 5 + side);
        let lid = top - 1.2 * (aside - 1.5 * jag(0.0, 7)).abs() + jag(aside / 1.6, 2);
        Some((lat - wide).max(z - lid) - grow)
    }

    /// How far the thick lip round the opening stands out at `p`, in Voxels.
    pub(super) fn lip(&self, p: [f64; 3]) -> f64 {
        let (floor, top) = (f64::from(self.floor), f64::from(self.door_top));
        if p[2] < floor - LIP || p[2] > top + LIP + 1.0 {
            return 0.0;
        }
        match self.outline(self.off_middle(p), p[2], 0.0) {
            Some(d) if d < LIP => {
                let t = d.max(0.0) / LIP;
                LIP_OUT * (1.0 - t * t)
            }
            _ => 0.0,
        }
    }

    /// If the wood at `p` is the worn lip of the opening, the number from 0 to 1 of the streak
    /// that it is in.
    pub(super) fn rim(&self, p: [f64; 3]) -> Option<f64> {
        let (floor, top) = (f64::from(self.floor), f64::from(self.door_top));
        if p[2] < floor - LIP_BARE || p[2] > top + LIP_BARE + 1.0 {
            return None;
        }
        let from = self.off_middle(p);
        if !self.outline(from, p[2], 0.0).is_some_and(|d| d < LIP_BARE) {
            return None;
        }
        let [dx, dy] = self.door.map(f64::from);
        let aside = from[0] * dy - from[1] * dx;
        let cell = [aside.floor() as i32, (p[2] / 5.0).floor() as i32, 0];
        Some((crate::hash(JAG_SALT, cell) % 1024) as f64 / 1023.0)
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

#[cfg(test)]
#[path = "dead_tests.rs"]
mod tests;
