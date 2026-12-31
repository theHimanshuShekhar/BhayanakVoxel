//! Strata (#418, `docs/terrain.md` "Strata steps"): beds of hard and soft rock that step the
//! Relief, so that canyon country has mesas and benched walls and badlands banded slopes.
//!
//! * **Each Province has its own beds**, and nothing of them is blended between Provinces (a
//!   thickness or a dip that varied with the place would sweep the beds through it, as #511's
//!   valley spacing did): a thickness, a dip towards a direction drawn from its site, and layers
//!   whose boundaries and hard share are hashed from their index. Only the **strength** of the
//!   step varies with the place, and it falls to nothing at the Province's border.
//! * **The layer coordinate** `w` is the height above the sea less a plane that dips through the
//!   Province's site ([`Bed::plane`]).
//! * **The step** is a continuous, rising remap of the height within each pair of layers
//!   ([`Bed::shift`]): the ground is steep through the hard layer and flat through the soft, the
//!   ends of the pair stay where they are, and the ground moves by at most [`STEP_REACH`].
//! * **It fades** at the Province's border, on gentle ground (the map's `rough`), where the layers
//!   are too thin for the Voxels, and near the sea, where no land becomes sea or the reverse.
//!
//! **Which Province a point is in** is read from the warped position of the Provinces' own noise
//! ([`Provinces::warped`]), which is dear, so it is interpolated between the corners of cells of
//! a few hundred metres. Each cell knows which sites can be the nearest, or near enough the
//! nearest to matter, at any point of it, so most points do not compare anything.
//!
//! [`Strata::range`] bounds [`Strata::shift`] over a box. A bound that was too tight would make
//! holes in the ground.

pub(crate) mod whole;

use std::cell::RefCell;
use std::rc::Rc;

use brick_store::VOXELS_PER_METRE;

use crate::provinces::PROVINCE_BLEND_KM;
use crate::world_map::{VOXELS_PER_POINT, WorldMap};
use crate::{corner_value, floor_i32};

/// The most the step moves the ground, up or down, in metres: the table is refused if a row could
/// move it further ([`most_shift_m`]).
pub const STEP_REACH_M: f64 = 40.0;
/// [`STEP_REACH_M`] in Voxels.
pub(crate) const STEP_REACH: f64 = STEP_REACH_M * VOXELS_PER_METRE;
/// The most a row's `step` can be: beyond it the remap would not rise everywhere (see
/// `the_remap_rises_and_stays_within_its_reach`).
pub const MOST_STRENGTH: f64 = 1.5;

/// How much of the way from "no change" to "the whole hard layer is a wall" a step of strength 1
/// goes.
const RISER: f64 = 0.85;
/// How far a boundary between two pairs of layers is moved from its even place, in pairs.
const JITTER: f64 = 0.3;
/// The soft layer's share of a pair: from this to [`SOFT_MOST`].
const SOFT_LEAST: f64 = 0.3;
const SOFT_MOST: f64 = 0.5;
/// The most the height can move, as a share of a pair's mean thickness, at strength 1: the hard
/// share of the longest pair, half of it times [`RISER`].
const MOST_SHARE: f64 = (1.0 - SOFT_LEAST) * RISER / 2.0 * (1.0 + 2.0 * JITTER);
/// The strength falls to nothing where the nearest site and the next are this close to being
/// equally near (km), and is whole where they differ by this much.
const RAMP_KM: f64 = PROVINCE_BLEND_KM;
/// The side of the cells that the Province of a point is found in, in lattice points (10 cm), on a
/// Planet big enough; a smaller Planet has cells of a sixteenth of its radius.
const CELL: f64 = 8192.0;
/// Land lower than this above the sea (Voxels) is not stepped, and above it the step moves the
/// ground by at most half of the height over it: no land becomes sea, or sea land.
const SEA_GUARD: f64 = 2.0 * VOXELS_PER_METRE;
/// The map's `rough` below which the ground is gentle and is not stepped, and from which it has
/// the whole step. `rough` rises with the slope, so plains do not become stairs.
const GENTLE: (f64, f64) = (0.30, 0.50);
/// A pair of layers is stepped whole where it is at least this many Voxels thick, in the Voxels
/// of the brick, and not at all at half of it (a layer thinner than about two Voxels).
const WHOLE_FROM_VOXELS: f64 = 8.0;

/// The most, in metres, that a row with this `step` and pairs this thick at most can move the
/// ground.
pub fn most_shift_m(step: f64, thickness_m: f64) -> f64 {
    step * thickness_m * MOST_SHARE
}

/// How many times as steep as the ground without the step a hard layer's face is, for a step of
/// `strength`: the remap's slope between its knots, `1 / (1 - RISER)` at strength 1.
fn riser(strength: f64) -> f64 {
    1.0 + strength * (1.0 / (1.0 - RISER) - 1.0)
}

fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn gentle(rough: f64) -> f64 {
    smoothstep((rough - GENTLE.0) / (GENTLE.1 - GENTLE.0))
}

/// How far the ground at `height` above the sea may be moved.
fn margin(height: f64) -> f64 {
    0.5 * (height - SEA_GUARD).max(0.0)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The tangent of an angle of at most 0.8 radians, by its series (no transcendentals).
fn tangent_of(x: f64) -> f64 {
    let x2 = x * x;
    x * (1.0 + x2 * (1.0 / 3.0 + x2 * (2.0 / 15.0 + x2 * (17.0 / 315.0 + x2 * (62.0 / 2835.0)))))
}

/// The beds of one Province.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bed {
    /// The mean thickness of a pair of layers, one hard and one soft, in Voxels.
    pub thickness: f64,
    /// How strongly they step the Relief: 0 (not at all) to [`MOST_STRENGTH`].
    pub strength: f64,
    /// Whether the rock's colour bands follow these beds' layers (#418).
    pub bands: bool,
    /// The dip: the plane's height at the unit direction `up` is `dot(up, tilt)` Voxels.
    tilt: [f64; 3],
    /// The hash the layers are drawn from.
    key: u64,
}

/// One pair of layers: half a soft layer, a hard one, half a soft one.
#[derive(Clone, Copy, Debug)]
struct Pair {
    /// Its index: the hash picks its colour bands from the Biome row's list (#418).
    index: i32,
    /// Its bottom and top, in pairs ([`Bed::thickness`]).
    from: f64,
    to: f64,
    /// The soft layer's share of it.
    soft: f64,
}

impl Pair {
    /// The knots of the remap: the input shares of the pair that the hard layer is made from.
    fn knots(&self) -> (f64, f64) {
        let p = self.soft / 2.0 + (1.0 - self.soft) * RISER / 2.0;
        (p, 1.0 - p)
    }

    /// The share of the pair that the share `u` of it is moved to, at strength 1: continuous and
    /// rising, 0 at 0 and 1 at 1, the hard layer's part (`soft / 2` to `1 - soft / 2`) made from
    /// the narrow part between the knots.
    fn remap(&self, u: f64) -> f64 {
        let half = self.soft / 2.0;
        let (p1, p2) = self.knots();
        if u < p1 {
            u * half / p1
        } else if u > p2 {
            1.0 - (1.0 - u) * half / p1
        } else {
            half + (u - p1) * (1.0 - self.soft) / (p2 - p1)
        }
    }
}

impl Bed {
    /// The height of the dipping plane at the unit direction `up`, in Voxels: the layer
    /// coordinate of a point `height` above the sea is `height - plane(up)`.
    pub fn plane(&self, up: [f64; 3]) -> f64 {
        dot(up, self.tilt)
    }

    /// The boundary under pair `index`, in pairs.
    fn boundary(&self, index: i32) -> f64 {
        f64::from(index) + JITTER * (2.0 * corner_value(self.key, [index, 0, 0]) - 1.0)
    }

    /// The pair that the layer coordinate `t`, in pairs, is in.
    fn pair(&self, t: f64) -> Pair {
        let mut index = floor_i32(t);
        let mut from = self.boundary(index);
        let to = if t < from {
            index -= 1;
            let to = from;
            from = self.boundary(index);
            to
        } else {
            let mut to = self.boundary(index + 1);
            if t >= to {
                index += 1;
                from = to;
                to = self.boundary(index + 1);
            }
            to
        };
        Pair {
            index,
            from,
            to,
            soft: SOFT_LEAST + (SOFT_MOST - SOFT_LEAST) * corner_value(self.key, [index, 1, 0]),
        }
    }

    /// How far the step of strength 1 moves the layer coordinate `w` (Voxels), in Voxels.
    pub fn shift(&self, w: f64) -> f64 {
        self.shift_and_face(w).0
    }

    /// [`Bed::shift`], and whether the ground that the step finds at the layer coordinate `w`
    /// becomes a hard layer's face (`w` is between the knots of its pair's remap), from one
    /// reading of the pair.
    #[inline]
    fn shift_and_face(&self, w: f64) -> (f64, bool) {
        let t = w / self.thickness;
        let pair = self.pair(t);
        let length = pair.to - pair.from;
        let u = (t - pair.from) / length;
        let (p1, p2) = pair.knots();
        (
            (pair.remap(u) - u) * length * self.thickness,
            (p1..=p2).contains(&u),
        )
    }

    /// The least and the most of [`Bed::shift`] over `from..=to`.
    fn shift_range(&self, from: f64, to: f64) -> (f64, f64) {
        if to - from > 4.0 * self.thickness {
            let most = MOST_SHARE * self.thickness;
            return (-most, most);
        }
        // Piecewise linear: its extremes are at the ends and the knots between them.
        let (mut least, mut most) = (self.shift(from), self.shift(from));
        let mut take = |w: f64| {
            let s = self.shift(w);
            least = least.min(s);
            most = most.max(s);
        };
        take(to);
        let mut t = from / self.thickness;
        loop {
            let pair = self.pair(t);
            let length = pair.to - pair.from;
            let (p1, p2) = pair.knots();
            for knot in [p1, p2] {
                let w = (pair.from + knot * length) * self.thickness;
                if w > from && w < to {
                    take(w);
                }
            }
            if pair.to * self.thickness >= to {
                break;
            }
            t = pair.to;
        }
        // A knot's value is worked out from its place again, which rounding can put a hair to
        // the side of it.
        (least - ROUNDING, most + ROUNDING)
    }

    /// How much of the step Voxels `size` wide have: nothing where the layers are too thin for
    /// them.
    fn size_fade(&self, size: f64) -> f64 {
        (2.0 * self.thickness / (WHOLE_FROM_VOXELS * size) - 1.0).clamp(0.0, 1.0)
    }

    /// Whether the layers are thick enough for Voxels `size` wide to show them (#418): the same
    /// threshold as the step's fade, so the colour bands and the step agree at every level.
    pub(crate) fn layers_visible(&self, size: f64) -> bool {
        self.size_fade(size) > 0.0
    }

    /// The layer at the final layer coordinate `w` (Voxels above the sea less [`Bed::plane`]):
    /// `(pair index, is the layer hard)` (#418). In stepped space the hard layer is
    /// `soft / 2 .. 1 - soft / 2` of its pair, which is where the remap ([`Pair::remap`]) takes
    /// the ground inside it.
    pub(crate) fn layer(&self, w: f64) -> (i32, bool) {
        let t = w / self.thickness;
        let pair = self.pair(t);
        let u = (t - pair.from) / (pair.to - pair.from);
        let half = pair.soft / 2.0;
        (pair.index, u >= half && u <= 1.0 - half)
    }

    /// The one layer that includes every layer coordinate in `from..=to`, if one does: the pair
    /// and whether it is hard (#418). Used to decide a brick or Voxel in one Material.
    pub(crate) fn one_layer(&self, from: f64, to: f64) -> Option<(i32, bool)> {
        let (pair, hard) = self.layer(from);
        if self.layer(to) != (pair, hard) {
            return None;
        }
        if hard {
            // The hard part of a pair is one interval, so both ends in it bound the whole of it.
            return Some((pair, true));
        }
        let p = self.pair(from / self.thickness);
        let length = p.to - p.from;
        let u0 = (from / self.thickness - p.from) / length;
        let u1 = (to / self.thickness - p.from) / length;
        let half = p.soft / 2.0;
        // Both ends soft in the same pair: either both below or both above the hard interval.
        (u1 < half || u0 > 1.0 - half).then_some((pair, false))
    }

    /// The index of the colour band pair that pair `pair` takes from a row's list of `count`
    /// pairs (#418): a hash of the bed's key and the pair's index, so it is not a ruler of two
    /// colours.
    pub(crate) fn band_pick(&self, pair: i32, count: usize) -> usize {
        debug_assert!(count > 0);
        (crate::hash(self.key ^ 0x6261_6e64_5f70_6169, [pair, 0, 0]) % count as u64) as usize
    }
}

/// Room for rounding in the bounds, in Voxels.
const ROUNDING: f64 = 1e-3;

/// What a cell of lattice points knows of the Provinces over it.
struct Cell {
    /// The warped positions (km) of its corners, at `x + 2 y + 4 z`.
    q: [[f64; 3]; 8],
    /// The most the warped position changes per lattice point along each axis, in km.
    slope: [f64; 3],
    /// The sites that can be the nearest, or within [`RAMP_KM`] of the nearest, at some point of
    /// the cell, in their order.
    near: Vec<u16>,
}

impl Cell {
    /// The warped position at the fractions `t` of the cell.
    fn at(&self, t: [f64; 3]) -> [f64; 3] {
        let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
        std::array::from_fn(|a| {
            let x = |i: usize| lerp(self.q[i][a], self.q[i + 1][a], t[0]);
            let y = |i: usize| lerp(x(i), x(i + 2), t[1]);
            lerp(y(0), y(4), t[2])
        })
    }
}

/// The last cell a [`Strata`] read for a brick.
#[derive(Default)]
pub(crate) struct Cache(Option<(u64, [i32; 3], Rc<Cell>)>);

/// Where a point is among the Provinces.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    /// The nearest site.
    pub site: usize,
    /// How far inside its Province the point is: 0 on the border, 1 from a few km inside it.
    pub inside: f64,
}

/// What [`Strata::range`] finds over a box and a range of heights.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stepped {
    /// The least and the most height after the step.
    pub low: f64,
    pub high: f64,
    /// The least and the most the step moves the ground.
    pub down: f64,
    pub up: f64,
}

/// What [`Strata::layered_over`] finds over a box: whether the Beds' colour bands (#418) can
/// apply, whether they apply at every point, and, if all of them are in one layer, which.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct LayerOver {
    /// Whether some point of the box can take its rock's colour bands from its Bed.
    pub possible: bool,
    /// Whether every point of the box takes them from a Bed with bands.
    pub certain: bool,
    /// If every point where they can apply is in one layer of one Bed: `(site, pair, hard)`.
    pub one: Option<(usize, i32, bool)>,
}

/// The least and greatest distance from the centre of the box from `low` to `high`.
fn box_radii(low: [f64; 3], high: [f64; 3]) -> (f64, f64) {
    let near = length(std::array::from_fn(|a| 0f64.clamp(low[a], high[a])));
    let far = length(std::array::from_fn(|a| low[a].abs().max(high[a].abs())));
    (near, far)
}

/// The step of the beds at one direction ([`Strata::at`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Steps<'a> {
    bed: &'a Bed,
    strength: f64,
    /// The dipping plane's height there, in Voxels.
    plane: f64,
}

impl Steps<'_> {
    /// How far the step moves the ground that is `height` Voxels above the sea. `height + shift`
    /// never falls as `height` rises (the remap rises, and so does what the sea's guard allows),
    /// so the moved ends of a range of heights bound all of it moved.
    pub fn shift(&self, height: f64) -> f64 {
        let margin = margin(height);
        if margin == 0.0 {
            return 0.0;
        }
        (self.strength * self.bed.shift(height - self.plane)).clamp(-margin, margin)
    }

    /// [`Steps::shift`], and how many times as steep the step makes the ground that is `height`
    /// Voxels above the sea before it, where that is steeper: more than 1 on a hard layer's
    /// face, 1 on a bench and where the sea's guard holds the step back.
    pub fn shift_and_steepening(&self, height: f64) -> (f64, f64) {
        let margin = margin(height);
        if margin == 0.0 {
            return (0.0, 1.0);
        }
        let (shift, on_face) = self.bed.shift_and_face(height - self.plane);
        let moved = self.strength * shift;
        let steepening = if moved.abs() >= margin || !on_face {
            1.0
        } else {
            riser(self.strength)
        };
        (moved.clamp(-margin, margin), steepening)
    }
}

/// The steepest face any of `beds` makes, as [`riser`] says it.
fn steepest(beds: &[Bed]) -> f64 {
    riser(beds.iter().map(|b| b.strength).fold(0.0, f64::max))
}

/// The strata of a Planet: the beds of each of its Provinces.
#[derive(Clone)]
pub(crate) struct Strata {
    /// The map's uid, so that a kept cell is not another map's.
    uid: u64,
    /// The radius of sea level, in lattice points.
    lattice: f64,
    cell: f64,
    beds: Vec<Bed>,
    /// Voxels this wide or wider have no step anywhere.
    none_from: f64,
    /// Voxels this wide or wider see no layered rock bands anywhere (#418).
    bands_none_from: f64,
    /// The most the step moves the ground anywhere on the Planet, in Voxels.
    most: f64,
    /// The most times as steep the step makes the ground anywhere on the Planet.
    steepest: f64,
}

impl Strata {
    pub fn new(map: &WorldMap) -> Strata {
        let table = crate::provinces::ProvinceTable::built_in();
        let sea = f64::from(map.radius());
        let lattice = sea / VOXELS_PER_POINT;
        let mut cell = CELL;
        while cell > 1.0 && cell > lattice / 16.0 {
            cell /= 2.0;
        }
        let salt = crate::noise::salt(map.seed(), 0x5354_5241);
        let beds: Vec<Bed> = map
            .provinces()
            .sites()
            .iter()
            .enumerate()
            .map(|(i, site)| {
                let [thickness_m, hard, soft, dip] = site.strata();
                let key = crate::noise::salt(salt, i as u64);
                // The direction the beds dip towards: a unit tangent at the site.
                let up = site.direction;
                let axis = if up[0].abs() < 0.9 {
                    [1.0, 0.0, 0.0]
                } else {
                    [0.0, 1.0, 0.0]
                };
                let e1 = cross(up, axis);
                let e1 = e1.map(|c| c / length(e1));
                let e2 = cross(up, e1);
                let mut tries = 0;
                let (a, b) = loop {
                    let a = 2.0 * corner_value(key, [tries, 2, 0]) - 1.0;
                    let b = 2.0 * corner_value(key, [tries, 3, 0]) - 1.0;
                    if (0.01..=1.0).contains(&(a * a + b * b)) {
                        break (a, b);
                    }
                    tries += 1;
                };
                let l = (a * a + b * b).sqrt();
                let slope = tangent_of(dip * (std::f64::consts::PI / 180.0));
                let tilt = std::array::from_fn(|k| (a * e1[k] + b * e2[k]) / l * slope * sea);
                let contrast = ((hard - soft) / 0.5).clamp(0.0, 1.0);
                let row = table.get(site.kind);
                Bed {
                    thickness: thickness_m * VOXELS_PER_METRE,
                    strength: row.step * contrast,
                    bands: row.bands,
                    tilt,
                    key,
                }
            })
            .collect();
        let none_from = beds
            .iter()
            .filter(|b| b.strength > 0.0)
            .map(|b| 2.0 * b.thickness / WHOLE_FROM_VOXELS)
            .fold(0.0, f64::max);
        let bands_none_from = beds
            .iter()
            .filter(|b| b.bands)
            .map(|b| 2.0 * b.thickness / WHOLE_FROM_VOXELS)
            .fold(0.0, f64::max);
        let most = beds
            .iter()
            .map(|b| b.strength * b.thickness * MOST_SHARE + ROUNDING)
            .fold(0.0, f64::max);
        Strata {
            uid: map.uid(),
            lattice,
            cell,
            none_from,
            bands_none_from,
            most,
            steepest: steepest(&beds),
            beds,
        }
    }

    /// The most the step moves the ground anywhere on this Planet, in Voxels.
    pub fn most(&self) -> f64 {
        self.most
    }

    /// A hash of the beds and their strengths, for the test Planet cache (`crate::test_cache`).
    /// The map's `uid` is a process-local identity and is not in it.
    pub(crate) fn cache_key(&self) -> u64 {
        let mut hash = crate::test_cache::FNV_OFFSET;
        hash = crate::test_cache::mix_bytes(hash, b"strata-v1");
        for word in [
            self.lattice.to_bits(),
            self.cell.to_bits(),
            self.none_from.to_bits(),
            self.bands_none_from.to_bits(),
            self.most.to_bits(),
            self.steepest.to_bits(),
        ] {
            hash = crate::test_cache::mix(hash, word);
        }
        hash = crate::test_cache::mix(hash, self.beds.len() as u64);
        for bed in &self.beds {
            hash = crate::test_cache::mix(hash, bed.thickness.to_bits());
            hash = crate::test_cache::mix(hash, bed.strength.to_bits());
            hash = crate::test_cache::mix(hash, u64::from(bed.bands));
            for axis in bed.tilt {
                hash = crate::test_cache::mix(hash, axis.to_bits());
            }
            hash = crate::test_cache::mix(hash, bed.key);
        }
        hash
    }

    /// The most times as steep the step can make the ground for Voxels `size` wide where the map's
    /// `rough` is at most `rough`: a bound on [`Steps::shift_and_steepening`].
    pub fn most_steepening(&self, rough: f64, size: f64) -> f64 {
        if gentle(rough) == 0.0 || size >= self.none_from {
            1.0
        } else {
            self.steepest
        }
    }

    /// This Strata with every bed's strength multiplied by `scale`, clamped so that no bed exceeds
    /// [`MOST_STRENGTH`] or moves the ground further than [`STEP_REACH_M`]. Picture-only
    /// ([`crate::planet::Planet::with_strata_scale`]): never part of generator output.
    pub(crate) fn scaled(&self, scale: f64) -> Strata {
        let scale = if scale > 0.0 { scale } else { 0.0 };
        let mut out = self.clone();
        for bed in &mut out.beds {
            let thickness_m = bed.thickness / VOXELS_PER_METRE;
            let reach_cap = if thickness_m > 0.0 {
                STEP_REACH_M / (thickness_m * MOST_SHARE)
            } else {
                0.0
            };
            bed.strength = (bed.strength * scale).min(MOST_STRENGTH.min(reach_cap));
        }
        out.none_from = out
            .beds
            .iter()
            .filter(|b| b.strength > 0.0)
            .map(|b| 2.0 * b.thickness / WHOLE_FROM_VOXELS)
            .fold(0.0, f64::max);
        out.most = out
            .beds
            .iter()
            .map(|b| b.strength * b.thickness * MOST_SHARE + ROUNDING)
            .fold(0.0, f64::max);
        out.steepest = steepest(&out.beds);
        out
    }

    /// Whether Voxels `size` wide can show layered rock bands anywhere on this Planet (#418).
    pub fn bands_visible(&self, size: f64) -> bool {
        size < self.bands_none_from
    }

    /// The bed of the Province `site`.
    pub(crate) fn bed(&self, site: usize) -> &Bed {
        &self.beds[site]
    }

    /// The cell at `index`, from the brick's cache, the thread's, or worked out.
    fn cell(&self, map: &WorldMap, index: [i32; 3], cache: &mut Cache) -> Rc<Cell> {
        if let Some((uid, at, cell)) = &cache.0
            && *uid == self.uid
            && *at == index
        {
            return cell.clone();
        }
        /// How many cells a thread keeps.
        const KEPT: usize = 64;
        type Entry = Option<(u64, [i32; 3], Rc<Cell>)>;
        thread_local! {
            static CELLS: RefCell<Vec<Entry>> = RefCell::new(vec![None; KEPT]);
        }
        let slot = (index[0].wrapping_mul(73_856_093)
            ^ index[1].wrapping_mul(19_349_663)
            ^ index[2].wrapping_mul(83_492_791)) as u32 as usize
            % KEPT;
        let cell = CELLS.with(|cells| {
            let mut cells = cells.borrow_mut();
            match &cells[slot] {
                Some((uid, at, cell)) if *uid == self.uid && *at == index => cell.clone(),
                _ => {
                    let cell = Rc::new(self.cell_made(map, index));
                    cells[slot] = Some((self.uid, index, cell.clone()));
                    cell
                }
            }
        });
        cache.0 = Some((self.uid, index, cell.clone()));
        cell
    }

    fn cell_made(&self, map: &WorldMap, index: [i32; 3]) -> Cell {
        let provinces = map.provinces();
        let q: [[f64; 3]; 8] = std::array::from_fn(|i| {
            let corner: [f64; 3] = std::array::from_fn(|a| {
                (f64::from(index[a]) + f64::from((i >> a & 1) as u8)) * self.cell
            });
            let l = length(corner);
            let up = if l > 0.0 {
                corner.map(|c| c / l)
            } else {
                [0.0, 1.0, 0.0]
            };
            provinces.warped(up)
        });
        let slope = std::array::from_fn(|a| {
            (0..8)
                .filter(|i| i >> a & 1 == 0)
                .map(|i| {
                    let j = i | 1 << a;
                    length(std::array::from_fn(|k| q[j][k] - q[i][k]))
                })
                .fold(0.0, f64::max)
                / self.cell
        });
        let mid: [f64; 3] = std::array::from_fn(|k| q.iter().map(|q| q[k]).sum::<f64>() / 8.0);
        let apart = |a: [f64; 3], b: [f64; 3]| length(std::array::from_fn(|k| a[k] - b[k]));
        let reach = q.iter().map(|&q| apart(q, mid)).fold(0.0, f64::max);
        let distances: Vec<f64> = provinces
            .sites()
            .iter()
            .map(|s| apart(mid, s.at()))
            .collect();
        let nearest = distances.iter().copied().fold(f64::INFINITY, f64::min);
        let near = (0u16..)
            .zip(&distances)
            .filter(|&(_, &d)| d <= nearest + RAMP_KM + 2.0 * reach)
            .map(|(i, _)| i)
            .collect();
        Cell { q, slope, near }
    }

    /// The nearest of `near` to `q`, and the distances to it and to the next.
    fn nearest(&self, map: &WorldMap, near: &[u16], q: [f64; 3]) -> (usize, f64, f64) {
        let sites = map.provinces().sites();
        let (mut best, mut first, mut second) = (0, f64::INFINITY, f64::INFINITY);
        for &i in near {
            let at = sites[usize::from(i)].at();
            let d = length(std::array::from_fn(|k| q[k] - at[k]));
            if d < first {
                (best, first, second) = (usize::from(i), d, first);
            } else if d < second {
                second = d;
            }
        }
        (best, first, second)
    }

    /// Where the unit direction `up` is among the Provinces.
    pub fn place(&self, map: &WorldMap, up: [f64; 3], cache: &mut Cache) -> Place {
        let at = up.map(|c| c * self.lattice / self.cell);
        let index = at.map(floor_i32);
        let cell = self.cell(map, index, cache);
        if let [only] = cell.near[..] {
            return Place {
                site: usize::from(only),
                inside: 1.0,
            };
        }
        let t = std::array::from_fn(|a| at[a] - f64::from(index[a]));
        let (site, first, second) = self.nearest(map, &cell.near, cell.at(t));
        Place {
            site,
            inside: smoothstep((second - first) / RAMP_KM),
        }
    }

    /// The step at the unit direction `up`, where the map's `rough` is as given, for Voxels
    /// `size` wide: none where the ground is not stepped there at any height.
    pub fn at<'a>(
        &'a self,
        map: &WorldMap,
        up: [f64; 3],
        rough: f64,
        size: f64,
        cache: &mut Cache,
    ) -> Option<Steps<'a>> {
        let gentle = gentle(rough);
        if gentle == 0.0 || size >= self.none_from {
            return None;
        }
        let place = self.place(map, up, cache);
        let bed = &self.beds[place.site];
        let strength = bed.strength * place.inside * gentle * bed.size_fade(size);
        (strength != 0.0).then(|| Steps {
            bed,
            strength,
            plane: bed.plane(up),
        })
    }

    /// How far the step moves the ground ([`Steps::shift`]) at the unit direction `up`, where it is `height` Voxels
    /// above the sea and the map's `rough` is as given, for Voxels `size` wide, and how many times
    /// as steep it makes it ([`Steps::shift_and_steepening`]).
    pub fn step(
        &self,
        map: &WorldMap,
        up: [f64; 3],
        rough: f64,
        height: f64,
        size: f64,
        cache: &mut Cache,
    ) -> (f64, f64) {
        if margin(height) == 0.0 {
            return (0.0, 1.0);
        }
        self.at(map, up, rough, size, cache)
            .map_or((0.0, 1.0), |steps| steps.shift_and_steepening(height))
    }

    /// What [`Strata::step`] moves the ground by.
    #[cfg(test)]
    pub fn shift(
        &self,
        map: &WorldMap,
        up: [f64; 3],
        rough: f64,
        height: f64,
        size: f64,
        cache: &mut Cache,
    ) -> f64 {
        self.step(map, up, rough, height, size, cache).0
    }

    /// Bounds on the step at every point of the hull of `corners` (Voxels from the centre), for
    /// Voxels `size` wide, where the map's `rough` is within `rough` and the height above the sea
    /// before the step is within `heights`: what [`Strata::shift`] moves such a point by is within
    /// `down..=up`, and where it moves it to is within `low..=high`.
    pub fn range(
        &self,
        map: &WorldMap,
        corners: &[[f64; 3]],
        size: f64,
        rough: (f64, f64),
        heights: (f64, f64),
        cache: &mut Cache,
    ) -> Stepped {
        let (from, to) = heights;
        let still = Stepped {
            low: from,
            high: to,
            down: 0.0,
            up: 0.0,
        };
        let (gentle_lo, gentle_hi) = (gentle(rough.0), gentle(rough.1));
        if gentle_hi == 0.0 || margin(to) == 0.0 || size >= self.none_from {
            return still;
        }
        // Whatever the box: the step moves no point further than this.
        let wide = Stepped {
            low: from - STEP_REACH.min(margin(from)),
            high: to + STEP_REACH.min(margin(to)),
            down: -STEP_REACH.min(margin(to)),
            up: STEP_REACH.min(margin(to)),
        };
        // The directions of the box's points are within `spread` of their middle's.
        let ups: Vec<[f64; 3]> = corners
            .iter()
            .map(|&c| {
                let l = length(c);
                c.map(|c| c / l)
            })
            .collect();
        let sum: [f64; 3] = std::array::from_fn(|a| ups.iter().map(|u| u[a]).sum());
        let l = length(sum);
        if l.is_nan() || l <= 0.0 {
            return wide;
        }
        let middle = sum.map(|c| c / l);
        let spread = ups
            .iter()
            .map(|u| length(std::array::from_fn(|a| u[a] - middle[a])))
            .fold(0.0, f64::max);
        if spread.is_nan() || spread >= 0.5 {
            return wide;
        }
        // And each part of them within this of the corners', for the sphere's curve.
        let bulge = spread * spread;
        let scale = self.lattice / self.cell;
        let low: [f64; 3] = std::array::from_fn(|a| {
            (ups.iter().map(|u| u[a]).fold(f64::INFINITY, f64::min) - bulge) * scale
        });
        let high: [f64; 3] = std::array::from_fn(|a| {
            (ups.iter().map(|u| u[a]).fold(f64::NEG_INFINITY, f64::max) + bulge) * scale
        });
        let (first, last) = (low.map(floor_i32), high.map(floor_i32));
        if (0..3).any(|a| last[a] - first[a] > 1) {
            return wide;
        }
        let mut found: Option<Stepped> = None;
        for x in first[0]..=last[0] {
            for y in first[1]..=last[1] {
                for z in first[2]..=last[2] {
                    let index = [x, y, z];
                    let cell = self.cell(map, index, cache);
                    // The part of the box in this cell: its middle and half widths, in cells.
                    let lo: [f64; 3] =
                        std::array::from_fn(|a| (low[a] - f64::from(index[a])).max(0.0));
                    let hi: [f64; 3] =
                        std::array::from_fn(|a| (high[a] - f64::from(index[a])).min(1.0));
                    let q = cell.at(std::array::from_fn(|a| (lo[a] + hi[a]) / 2.0));
                    // How far the warped position of a point of the part is from its middle's.
                    let moved: f64 = (0..3)
                        .map(|a| cell.slope[a] * (hi[a] - lo[a]) / 2.0 * self.cell)
                        .sum();
                    let (_, nearest, _) = self.nearest(map, &cell.near, q);
                    for &i in &cell.near {
                        let site = usize::from(i);
                        let at = map.provinces().sites()[site].at();
                        let d = length(std::array::from_fn(|k| q[k] - at[k]));
                        if d - moved > nearest + moved {
                            continue;
                        }
                        let others = cell
                            .near
                            .iter()
                            .filter(|&&j| j != i)
                            .map(|&j| {
                                let at = map.provinces().sites()[usize::from(j)].at();
                                length(std::array::from_fn(|k| q[k] - at[k]))
                            })
                            .fold(f64::INFINITY, f64::min);
                        let inside = (
                            smoothstep((others - d - 2.0 * moved) / RAMP_KM),
                            smoothstep((others - d + 2.0 * moved) / RAMP_KM),
                        );
                        let bed = &self.beds[site];
                        let fade = bed.strength * bed.size_fade(size);
                        let strength = (fade * inside.0 * gentle_lo, fade * inside.1 * gentle_hi);
                        let one = self.range_of(bed, &ups, bulge, strength, heights);
                        found = Some(found.map_or(one, |f| Stepped {
                            low: f.low.min(one.low),
                            high: f.high.max(one.high),
                            down: f.down.min(one.down),
                            up: f.up.max(one.up),
                        }));
                    }
                }
            }
        }
        found.unwrap_or(wide)
    }

    /// What the beds' colour bands (#418) can do over the box of `corners` (Voxels from the
    /// centre), for Voxels `size` wide, where the noise that fades them in at a Province border is
    /// between `fade.0` and `fade.1`: whether they can apply at some point, whether they apply at
    /// every point, and which one layer they are in if all of them are in one. A point takes them
    /// where its Bed has them, its layers are thick enough for the Voxels, and it is inside its
    /// Province enough (or the fade noise is under its inside share).
    pub fn layered_over<F: FnOnce() -> (f64, f64)>(
        &self,
        map: &WorldMap,
        corners: &[[f64; 3]; 8],
        size: f64,
        fade: F,
        cache: &mut Cache,
    ) -> LayerOver {
        let none = LayerOver::default();
        if !self.bands_visible(size) {
            return none;
        }
        // If the box is too wide to tell, or its directions spread too far, be conservative: the
        // bands may apply anywhere in it, in any layer.
        let wide = LayerOver {
            possible: true,
            certain: false,
            one: None,
        };
        let ups: Vec<[f64; 3]> = corners
            .iter()
            .map(|&c| {
                let l = length(c);
                c.map(|c| c / l)
            })
            .collect();
        let sum: [f64; 3] = std::array::from_fn(|a| ups.iter().map(|u| u[a]).sum());
        let l = length(sum);
        if l.is_nan() || l <= 0.0 {
            return wide;
        }
        let middle = sum.map(|c| c / l);
        let spread = ups
            .iter()
            .map(|u| length(std::array::from_fn(|a| u[a] - middle[a])))
            .fold(0.0, f64::max);
        if spread.is_nan() || spread >= 0.5 {
            return wide;
        }
        let bulge = spread * spread;
        let scale = self.lattice / self.cell;
        let low_dir: [f64; 3] = std::array::from_fn(|a| {
            (ups.iter().map(|u| u[a]).fold(f64::INFINITY, f64::min) - bulge) * scale
        });
        let high_dir: [f64; 3] = std::array::from_fn(|a| {
            (ups.iter().map(|u| u[a]).fold(f64::NEG_INFINITY, f64::max) + bulge) * scale
        });
        let (first, last) = (low_dir.map(floor_i32), high_dir.map(floor_i32));
        if (0..3).any(|a| last[a] - first[a] > 1) {
            return wide;
        }
        let low: [f64; 3] =
            std::array::from_fn(|a| corners.iter().map(|c| c[a]).fold(f64::INFINITY, f64::min));
        let high: [f64; 3] = std::array::from_fn(|a| {
            corners
                .iter()
                .map(|c| c[a])
                .fold(f64::NEG_INFINITY, f64::max)
        });
        let (near, far) = box_radii(low, high);
        let sea = f64::from(map.radius());
        let mut possible = false;
        let mut certain = true;
        let mut found = false;
        let mut one: Option<(usize, i32, bool)> = None;
        let mut split = false;
        // Worked out only if a candidate Bed can show its bands somewhere under the box, and
        // then only if the box is not wholly inside the Province: most bricks never ask.
        let mut fade_range: Option<(f64, f64)> = None;
        let mut fade_fn = Some(fade);
        for x in first[0]..=last[0] {
            for y in first[1]..=last[1] {
                for z in first[2]..=last[2] {
                    let index = [x, y, z];
                    let cell = self.cell(map, index, cache);
                    let lo: [f64; 3] =
                        std::array::from_fn(|a| (low_dir[a] - f64::from(index[a])).max(0.0));
                    let hi: [f64; 3] =
                        std::array::from_fn(|a| (high_dir[a] - f64::from(index[a])).min(1.0));
                    let q = cell.at(std::array::from_fn(|a| (lo[a] + hi[a]) / 2.0));
                    let moved: f64 = (0..3)
                        .map(|a| cell.slope[a] * (hi[a] - lo[a]) / 2.0 * self.cell)
                        .sum();
                    let (_, nearest, _) = self.nearest(map, &cell.near, q);
                    for &i in &cell.near {
                        let site = usize::from(i);
                        let at = map.provinces().sites()[site].at();
                        let d = length(std::array::from_fn(|k| q[k] - at[k]));
                        if d - moved > nearest + moved {
                            continue;
                        }
                        found = true;
                        let others = cell
                            .near
                            .iter()
                            .filter(|&&j| j != i)
                            .map(|&j| {
                                let at = map.provinces().sites()[usize::from(j)].at();
                                length(std::array::from_fn(|k| q[k] - at[k]))
                            })
                            .fold(f64::INFINITY, f64::min);
                        let inside = (
                            smoothstep((others - d - 2.0 * moved) / RAMP_KM),
                            smoothstep((others - d + 2.0 * moved) / RAMP_KM),
                        );
                        let bed = &self.beds[site];
                        let visible = bed.bands && bed.layers_visible(size);
                        let can = visible
                            && (inside.1 >= 1.0
                                || (inside.1 > 0.0
                                    && fade_range
                                        .get_or_insert_with(|| fade_fn.take().expect("fade once")())
                                        .0
                                        < inside.1));
                        let all = visible
                            && (inside.0 >= 1.0
                                || (inside.0 > 0.0
                                    && fade_range
                                        .get_or_insert_with(|| fade_fn.take().expect("fade once")())
                                        .1
                                        < inside.0));
                        if !all {
                            certain = false;
                        }
                        if !can {
                            continue;
                        }
                        possible = true;
                        let room = length(bed.tilt) * bulge + ROUNDING;
                        let planes = ups.iter().map(|&u| bed.plane(u));
                        let plane_lo = planes.clone().fold(f64::INFINITY, f64::min) - room;
                        let plane_hi = planes.fold(f64::NEG_INFINITY, f64::max) + room;
                        let w_from = near - sea - plane_hi - ROUNDING;
                        let w_to = far - sea - plane_lo + ROUNDING;
                        match bed.one_layer(w_from, w_to) {
                            Some((pair, hard)) => {
                                let key = (site, pair, hard);
                                if split || one.is_some_and(|old| old != key) {
                                    split = true;
                                    one = None;
                                } else if one.is_none() {
                                    one = Some(key);
                                }
                            }
                            None => {
                                split = true;
                                one = None;
                            }
                        }
                    }
                }
            }
        }
        LayerOver {
            possible,
            certain: possible && found && certain,
            one: if possible && !split { one } else { None },
        }
    }

    /// [`Strata::range`] for one bed, at a strength within `strength`.
    fn range_of(
        &self,
        bed: &Bed,
        ups: &[[f64; 3]],
        bulge: f64,
        strength: (f64, f64),
        (from, to): (f64, f64),
    ) -> Stepped {
        if strength.1 == 0.0 {
            return Stepped {
                low: from,
                high: to,
                down: 0.0,
                up: 0.0,
            };
        }
        // The dipping plane over the box.
        let room = length(bed.tilt) * bulge + ROUNDING;
        let planes = ups.iter().map(|&u| bed.plane(u));
        let lo = planes.clone().fold(f64::INFINITY, f64::min) - room;
        let hi = planes.fold(f64::NEG_INFINITY, f64::max) + room;
        // The remap rises with the layer coordinate, so where the lowest and the highest heights
        // are moved to bound where all of them are.
        let times = |s: f64| (strength.0 * s, strength.1 * s);
        let at_from = times(bed.shift(from - hi));
        let at_to = times(bed.shift(to - lo));
        let low = from - (hi - lo) + at_from.0.min(at_from.1);
        let high = to + (hi - lo) + at_to.0.max(at_to.1);
        let (least, most) = bed.shift_range(from - hi, to - lo);
        // What the sea's guard leaves of them: it allows more the higher the ground is.
        let raw_down = (strength.0 * least).min(strength.1 * least);
        let raw_up = (strength.0 * most).max(strength.1 * most);
        let down = if raw_down >= 0.0 {
            raw_down.min(margin(from))
        } else {
            raw_down.max(-margin(to))
        };
        let up = if raw_up >= 0.0 {
            raw_up.min(margin(to))
        } else {
            raw_up.max(-margin(from))
        };
        Stepped {
            low: low
                .clamp(from - margin(from), from + margin(from))
                .max(from + down)
                - ROUNDING,
            high: high.clamp(to - margin(to), to + margin(to)).min(to + up) + ROUNDING,
            down: down - ROUNDING,
            up: up + ROUNDING,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_map::{TEST_MAP_SIZE, TEST_RADIUS};
    use std::sync::OnceLock;

    fn world() -> &'static (WorldMap, Strata) {
        static WORLD: OnceLock<(WorldMap, Strata)> = OnceLock::new();
        WORLD.get_or_init(|| {
            let map = WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS);
            let strata = Strata::new(&map);
            (map, strata)
        })
    }

    struct Rng(u64);

    impl Rng {
        /// In `[0, 1)`.
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_add(1);
            corner_value(self.0, [1, 2, 3])
        }

        fn range(&mut self, from: f64, to: f64) -> f64 {
            from + (to - from) * self.next()
        }

        fn unit(&mut self) -> [f64; 3] {
            loop {
                let v: [f64; 3] = std::array::from_fn(|_| self.range(-1.0, 1.0));
                let l = length(v);
                if (0.1..=1.0).contains(&l) {
                    return v.map(|c| c / l);
                }
            }
        }
    }

    #[test]
    fn the_hard_band_is_the_riser_and_the_soft_bands_are_the_benches() {
        let mut rng = Rng(11);
        for _ in 0..80 {
            let bed = Bed {
                thickness: rng.range(5.0, 60.0) * VOXELS_PER_METRE,
                strength: 1.0,
                bands: true,
                tilt: [0.0; 3],
                key: (rng.next() * 1e15) as u64,
            };
            for index in -3..=3 {
                // The boundary jitter leaves `index + 0.5` well inside pair `index`.
                let mid = f64::from(index) + 0.5;
                let pair = bed.pair(mid);
                assert_eq!(pair.index, index);
                let (p1, p2) = pair.knots();
                let half = pair.soft / 2.0;
                // The remap takes the input knots to the hard band's ends, which are the same
                // share of each pair in the final layer coordinate.
                assert!((pair.remap(p1) - half).abs() < 1e-12);
                assert!((pair.remap(p2) - (1.0 - half)).abs() < 1e-12);
                let length = pair.to - pair.from;
                let input_w = |u: f64| (pair.from + u * length) * bed.thickness;
                let final_w = |u: f64| {
                    let w = input_w(u);
                    w + bed.shift(w)
                };
                // At strength 1 the final coordinate is the remap; where the ground is steep
                // (between the knots) the final layer coordinate is the hard layer, and outside
                // it is the soft layer, all in the same pair.
                for sample in 0..=64 {
                    let u = f64::from(sample) / 64.0;
                    let t_final = final_w(u) / bed.thickness;
                    assert!(
                        (t_final - (pair.from + pair.remap(u) * length)).abs() < 1e-10,
                        "u {u}: {t_final}"
                    );
                    let (at_pair, hard) = bed.layer(final_w(u));
                    let should_be_hard = u > p1 + 1e-9 && u < p2 - 1e-9;
                    let at_boundary = (u - p1).abs() < 1e-9 || (u - p2).abs() < 1e-9;
                    if !at_boundary {
                        // At the very top the rounding can leave the pair or cross into the
                        // next one's soft bottom; both are soft.
                        if sample > 0 && sample < 64 {
                            assert_eq!(at_pair, pair.index, "u {u} at pair {at_pair}");
                        }
                        assert_eq!(hard, should_be_hard, "u {u}");
                    }
                }
                // Just inside each knot is the hard layer; just outside is soft.
                let eps = 1e-6;
                for (u, want) in [
                    (p1 - eps, false),
                    (p1 + eps, true),
                    (p2 - eps, true),
                    (p2 + eps, false),
                ] {
                    let w = final_w(u);
                    let (_, hard) = bed.layer(w);
                    assert_eq!(hard, want, "u {u}");
                }
            }
        }
    }

    #[test]
    fn one_layer_says_whether_a_span_stays_in_one_layer() {
        let mut rng = Rng(13);
        let mut some = 0;
        let mut none = 0;
        for _ in 0..60 {
            let bed = Bed {
                thickness: rng.range(5.0, 60.0) * VOXELS_PER_METRE,
                strength: 1.0,
                bands: false,
                tilt: [0.0; 3],
                key: (rng.next() * 1e15) as u64,
            };
            for _ in 0..40 {
                let from = rng.range(-4.0, 4.0) * bed.thickness;
                let to = from + rng.range(0.0, 2.5) * bed.thickness;
                let got = bed.one_layer(from, to);
                // What the layer is at every point of the span.
                let one = bed.layer(from);
                // A span that samples one layer must be in one layer; a span whose ends are in
                // one layer is either truly in it or looks like one because the ends are on its
                // boundary (the test is conservative about the pair's top edge).
                if let Some((pair, hard)) = got {
                    assert!((pair, hard) == one);
                    for sample in 0..=400 {
                        let w = from + (to - from) * f64::from(sample) / 400.0;
                        assert_eq!(bed.layer(w), (pair, hard), "w {w} in {from}..{to}");
                    }
                    some += 1;
                } else {
                    none += 1;
                }
            }
        }
        assert!(some > 100 && none > 100, "{some} some, {none} none");
        // A single pair's hard interval is always one layer when its ends are in it, and a span
        // from one soft side across the hard layer is not.
        let bed = Bed {
            thickness: 20.0 * VOXELS_PER_METRE,
            strength: 1.0,
            bands: false,
            tilt: [0.0; 3],
            key: 7,
        };
        let pair = bed.pair(1.5);
        let length = pair.to - pair.from;
        let at = |u: f64| (pair.from + u * length) * bed.thickness;
        let half = pair.soft / 2.0;
        assert!(
            bed.one_layer(at(half + 1e-4), at(1.0 - half - 1e-4))
                .is_some()
        );
        assert!(bed.one_layer(at(0.0), at(half - 1e-4)).is_some());
        assert!(
            bed.one_layer(at(1.0 - half + 1e-4), at(1.0 - 1e-5))
                .is_some()
        );
        // The top of a pair is the next pair's bottom: both ends there are not one layer.
        assert!(bed.one_layer(at(1.0 - half - 0.01), at(1.0)).is_none());
        assert!(bed.one_layer(at(0.1), at(0.9)).is_none());
        assert!(bed.one_layer(at(0.4), at(1.1)).is_none());
    }

    #[test]
    fn the_band_pick_is_a_hash_of_the_pair_and_stays_in_range() {
        let mut picks = std::collections::BTreeSet::new();
        for key in [0u64, 1, 0x1234_5678, u64::MAX] {
            let bed = Bed {
                thickness: 20.0 * VOXELS_PER_METRE,
                strength: 1.0,
                bands: true,
                tilt: [0.0; 3],
                key,
            };
            assert_eq!(bed.band_pick(0, 1), 0);
            for pair in -20..20 {
                let pick = bed.band_pick(pair, 3);
                assert!(pick < 3);
                picks.insert(pick);
                assert_eq!(pick, bed.band_pick(pair, 3));
            }
        }
        assert_eq!(picks.len(), 3);
    }

    #[test]
    fn the_remap_rises_and_stays_within_its_reach() {
        let mut rng = Rng(7);
        for _ in 0..400 {
            let bed = Bed {
                thickness: rng.range(2.0, 70.0) * VOXELS_PER_METRE,
                strength: MOST_STRENGTH,
                bands: false,
                tilt: [0.0; 3],
                key: (rng.next() * 1e15) as u64,
            };
            let from = rng.range(-50.0, 50.0) * bed.thickness;
            let step = bed.thickness / 997.0;
            let mut before = [0.0; 3];
            for i in 0..4000 {
                let w = from + f64::from(i) * step;
                let shift = bed.shift(w);
                assert!(
                    shift.abs() <= MOST_SHARE * bed.thickness + 1e-6,
                    "{shift} at {w} of {}",
                    bed.thickness
                );
                for (k, g) in [0.5, 1.0, MOST_STRENGTH].into_iter().enumerate() {
                    let moved = w + g * shift;
                    if i > 0 {
                        // Rising, and no jump: the steepest the remap is, is under 9.
                        assert!(moved >= before[k] - 1e-6, "falls at {w}, strength {g}");
                        assert!(
                            moved <= before[k] + 10.0 * step,
                            "jumps at {w}, strength {g}"
                        );
                    }
                    before[k] = moved;
                }
            }
            // The range over a stretch holds the shift at every place of it.
            for _ in 0..50 {
                let a = from + rng.range(0.0, 3.0) * bed.thickness;
                let b = a + rng.range(0.0, 1.0) * rng.range(0.0, 6.0) * bed.thickness;
                let (least, most) = bed.shift_range(a, b);
                for i in 0..=200 {
                    let shift = bed.shift(a + (b - a) * f64::from(i) / 200.0);
                    assert!(
                        shift >= least - 1e-6 && shift <= most + 1e-6,
                        "{shift} outside {least}..{most} over {a}..{b}"
                    );
                }
            }
        }
    }

    /// [`Strata::range`] holds [`Strata::shift`] at every point of the box, over boxes of every
    /// level inside Provinces and across their borders.
    #[test]
    fn the_range_holds_the_step_at_every_point_of_a_box() {
        let (map, strata) = world();
        let sites = map.provinces().sites();
        let stepped: Vec<usize> = (0..sites.len())
            .filter(|&i| strata.beds[i].strength > 0.5)
            .collect();
        assert!(
            !stepped.is_empty(),
            "no canyon or badlands Province to test"
        );
        let sea = f64::from(map.radius());
        let mut rng = Rng(1 << 20);
        let (mut cache, mut other) = (Cache::default(), Cache::default());
        let mut moved = 0;
        for level in 0..=13 {
            let size = f64::from(1 << level);
            // Level 0 is where the bound must be tight: how much wider than the heights and the
            // plane it is there.
            for trial in 0..600 {
                let near = sites[stepped[trial % stepped.len()]].direction;
                let up = if trial % 4 == 0 {
                    rng.unit()
                } else {
                    let d = rng.unit();
                    let away = rng.range(0.0, 0.25);
                    let v: [f64; 3] = std::array::from_fn(|a| near[a] + away * d[a]);
                    v.map(|c| c / length(v))
                };
                let height = rng.range(-200.0, 30_000.0);
                let side = 8.0 * size;
                let low: [f64; 3] = std::array::from_fn(|a| up[a] * (sea + height) - side / 2.0);
                let corners: Vec<[f64; 3]> = (0..8)
                    .map(|i| std::array::from_fn(|a| low[a] + side * f64::from((i >> a & 1) as u8)))
                    .collect();
                let from = rng.range(-100.0, 30_000.0);
                let to = from + rng.range(0.0, 1.0) * (side + 2000.0);
                let rough_from = rng.range(0.2, 0.9);
                let rough = (rough_from, rough_from + rng.range(0.0, 0.1));
                let bound = strata.range(map, &corners, size, rough, (from, to), &mut cache);
                for _ in 0..80 {
                    let p: [f64; 3] = std::array::from_fn(|a| low[a] + side * rng.next());
                    let up = p.map(|c| c / length(p));
                    let h = rng.range(from, to);
                    let r = rng.range(rough.0, rough.1);
                    let shift = strata.shift(map, up, r, h, size, &mut other);
                    moved += usize::from(shift.abs() > 1.0);
                    assert!(
                        shift >= bound.down && shift <= bound.up,
                        "level {level}: {shift} outside {bound:?}"
                    );
                    assert!(
                        h + shift >= bound.low && h + shift <= bound.high,
                        "level {level}: {h} + {shift} outside {bound:?}"
                    );
                }
            }
        }
        assert!(moved > 10_000, "the step moved only {moved} points");
    }

    /// [`Steps::shift_and_steepening`] reads the pair of layers once: it must give what reading
    /// it for the shift, for the guard and for the face each does.
    #[test]
    fn one_reading_of_the_pair_gives_the_shift_and_the_face() {
        let mut rng = Rng(11);
        let (mut steep, mut held) = (0, 0);
        for _ in 0..400 {
            let bed = Bed {
                thickness: rng.range(2.0, 70.0) * VOXELS_PER_METRE,
                strength: MOST_STRENGTH,
                bands: false,
                tilt: [0.0; 3],
                key: (rng.next() * 1e15) as u64,
            };
            let steps = Steps {
                bed: &bed,
                strength: rng.range(0.01, MOST_STRENGTH),
                plane: rng.range(-30.0, 30.0) * bed.thickness,
            };
            for i in 0..2000 {
                let h = f64::from(i) * bed.thickness / 317.0;
                let w = h - steps.plane;
                let pair = bed.pair(w / bed.thickness);
                let (p1, p2) = pair.knots();
                let on_face =
                    (p1..=p2).contains(&((w / bed.thickness - pair.from) / (pair.to - pair.from)));
                let moved = steps.strength * bed.shift(w);
                let steepening = if moved.abs() >= margin(h) || !on_face {
                    1.0
                } else {
                    riser(steps.strength)
                };
                assert_eq!(
                    steps.shift_and_steepening(h),
                    (steps.shift(h), steepening),
                    "at {h}"
                );
                steep += u32::from(steepening > 1.0);
                held += u32::from(margin(h) > 0.0 && moved.abs() >= margin(h));
            }
        }
        assert!(steep > 10_000 && held > 100, "{steep} {held}");
    }

    /// Where the nearest Province changes, the step is nothing: no jump across a border.
    #[test]
    fn a_stepped_height_never_falls_as_the_height_rises() {
        let (map, strata) = world();
        let mut cache = Cache::default();
        let mut stepped = 0;
        for site in map.provinces().sites() {
            let Some(steps) = strata.at(map, site.direction, 1.0, 1.0, &mut cache) else {
                continue;
            };
            let mut last = f64::NEG_INFINITY;
            // From the sea, through the guard, to a few pairs of layers up.
            for i in 0..4000 {
                let h = f64::from(i) * 0.73;
                let moved = h + steps.shift(h);
                assert!(moved >= last - 1e-9, "{moved} after {last} at {h}");
                assert!(steps.shift(h).abs() <= strata.most());
                last = moved;
            }
            stepped += 1;
        }
        assert!(stepped > 0);
    }

    #[test]
    fn the_step_is_nothing_at_a_provinces_border() {
        let (map, strata) = world();
        let sites = map.provinces().sites();
        let sea = f64::from(map.radius());
        let mut cache = Cache::default();
        let (mut borders, mut inside) = (0, 0.0_f64);
        let mut rng = Rng(3 << 20);
        for (i, a) in sites.iter().enumerate() {
            if strata.beds[i].strength < 0.5 {
                continue;
            }
            for b in sites {
                let apart = length(std::array::from_fn(|k| a.direction[k] - b.direction[k]));
                if apart == 0.0 || apart > 1.6 {
                    continue;
                }
                let height = rng.range(2000.0, 20_000.0);
                // Half a metre at a time from the one site towards the other.
                let steps = (apart * sea / 10.0) as i32;
                let mut before: Option<usize> = None;
                for n in 0..=steps {
                    let t = f64::from(n) / f64::from(steps);
                    let v: [f64; 3] = std::array::from_fn(|k| {
                        a.direction[k] + (b.direction[k] - a.direction[k]) * t
                    });
                    let up = v.map(|c| c / length(v));
                    let site = strata.place(map, up, &mut cache).site;
                    let shift = strata.shift(map, up, 1.0, height, 1.0, &mut cache);
                    inside = inside.max(shift.abs());
                    if before.is_some_and(|s| s != site) {
                        borders += 1;
                        assert!(shift.abs() < 1.0, "{shift} Voxels at the border");
                    }
                    before = Some(site);
                }
            }
        }
        assert!(borders > 10, "only {borders} borders crossed");
        assert!(inside > 50.0, "the step moved at most {inside} Voxels");
    }
}
