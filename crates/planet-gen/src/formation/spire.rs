//! Spires and sea stacks (#302, docs/terrain.md, "Formations and Landmarks"): banded columns, an
//! added Formation kind (`Effect::Add`).
//!
//! - **A spire** is a column that tapers, with a flat top, 15 to 120 m tall (rarely, 3 in 100, up
//!   to 250 m) and 4 to 8 times taller than it is wide at its foot. Its sides **step along the
//!   Biome's strata**: the radius at a depth below the top is the nominal one plus or minus a
//!   few percent that a hash of the layer decides (a hard layer stands out, a soft one is cut
//!   back), the layers being the Biome's own bands (`Layers`). The wall is roughened by a noise of
//!   3.2 m cells. A spire is a Formation shape with a value that is an **upper bound** (the radius
//!   at its largest), a slope of at most `1 + (foot - top) / height`, and a `covers_sized` that
//!   has the layers, the noise and the thickening: the bound's slope times the box's half
//!   diagonal is what makes a brick's bound, as the module `formation` has it.
//! - **Spires stand alone or in groups of 3 to 10**, a group a site of a cube of 1.4 km (one
//!   every 1 to 2 km where the allowance is 1), each a disc of up to 120 m round the site. The
//!   allowance (the Biome row's density for "spires") is the share of cubes that have a site.
//! - **A sea stack** is a spire in the shallows off a cliff coast: its foot is on the sea floor,
//!   its top 8 to 50 m above the water, alone or two or three together. Its allowance is the
//!   density of "sea stacks" of the cliff-coast row beside a shallow ocean texel.
//! - **Water.** A spire skips a site within its foot of a river or a lake; a sea stack stands in the
//!   sea.
//! - **Far away.** A spire or a stack stays at least [`stand::THICK`] of a Voxel of each level across
//!   half-width until its height is under 4 Voxels of that level ([`Shape::covers_sized`]).
//!   The brick's margin of one Voxel of its level holds the thickening in the bound.
//!
//! The reach above the ground is 250 m for a spire (its tallest) and 130 m for a stack; the
//! reach to the side is the group's 120 m and a foot's 32 m, with the wall's noise.

use std::sync::Arc;

use super::stand::{self, Anchor, Layers, dot, minus, plus};
use super::{AllowedBy, Context, Effect, Ground, Kind, Lattice, SEA_STACKS, SPIRES, Shape, cached};
use crate::caves::Dice;
use crate::planet::tangents;
use crate::world_map::{Family, SEA_LEVEL, Texel, WorldMap};
use crate::{Corners, distance, value_noise};

const fn v(metres: f64) -> f64 {
    stand::v(metres)
}

/// The cube of a site: 1.4 km, so a group every 1 to 2 km where the kind is allowed in full.
pub const SPIRE_CELL: i32 = v(1_400.0) as i32;
/// A sea stack's cube: 500 m.
pub const STACK_CELL: i32 = v(500.0) as i32;

/// The tallest spire, rare, in Voxels: 250 m. The kind's reach above the ground.
pub const TALLEST: f64 = v(250.0);
/// The tallest a spire is that is not rare: 120 m.
const USUAL_TALLEST: f64 = v(120.0);
/// The shortest: 15 m.
const SHORTEST: f64 = v(15.0);
/// The share of spires that are taller than [`USUAL_TALLEST`].
const RARE: f64 = 0.03;
/// How many times taller than wide at the foot a spire is: 4 to 8.
const SLENDER: (f64, f64) = (4.0, 8.0);
/// The top's radius as a share of the foot's.
const TAPER: (f64, f64) = (0.3, 0.5);
/// How far under the ground the column goes, which holds it to the Relief where the Relief's detail
/// is below the map's elevation: 100 m.
const SINK: f64 = v(100.0);
/// How far a layer's side stands out of or is cut back from the nominal one, as a share of the
/// foot's radius, and how far the noise moves the wall (at most).
const STEP: f64 = 0.08;
const ROUGH: f64 = 0.05;
/// The noise's cell: 3.2 m, a power of two in Voxels.
const ROUGH_CELL: i32 = 64;
/// The widest a group is, from its site, in Voxels: 120 m.
const GROUP_RADIUS: f64 = v(120.0);
/// The widest foot's radius: a 250 m spire 8 times as tall as wide, 31 m; with its steps and noise.
const WIDEST: f64 = v(32.0);
/// The share of sites that are a lone spire.
const ALONE: f64 = 0.3;
/// A sea stack stands in the shallows: from this deep to this shallow, in Voxels below the sea.
const SHALLOWS: (f64, f64) = (v(30.0), v(2.0));
/// How far above the water a stack's top is, in Voxels: 8 to 50 m.
const STACK_RISE: (f64, f64) = (v(8.0), v(50.0));
/// The tallest a sea stack is from its foot, and so its reach above the map's elevation: 30 m of
/// water and 50 m of rock, with room.
pub const STACK_REACH: f64 = v(130.0);

const SALT: u64 = 0x5b17_e5a4_9a11_0001;
const STACK_SALT: u64 = 0x5ea5_7ac4_0000_0002;
const ROUGH_SALT: u64 = 0x2545_f491_4f6c_dd1d ^ 0x5b17_e000;

/// One spire. See the module documentation.
#[derive(Clone, Copy, Debug)]
pub struct Spire {
    /// The point of the map's ground it stands on, in Voxels from the Planet's centre.
    pub anchor: [f64; 3],
    /// The direction up there.
    pub up: [f64; 3],
    /// The site of the group it is of, on the map's ground: no spire is farther from it than the
    /// kind's reach to the side.
    pub site: [f64; 3],
    /// The height of the top above the anchor.
    pub height: f64,
    /// The radius at the anchor, and at the top.
    pub foot: f64,
    pub top: f64,
    /// A hash of what grew it: the layers' steps are from it.
    salt: u64,
    layers: Layers,
}

impl Spire {
    /// How high above the anchor, and how far from the axis, `point` is.
    pub(crate) fn frame(&self, point: [f64; 3]) -> (f64, f64) {
        let from = minus(point, self.anchor);
        let along = dot(from, self.up);
        (along, distance(plus(from, self.up, -along)))
    }

    /// The radius of the nominal cone at height `t`: the foot's below the anchor, and tapering
    /// linearly to the top's.
    fn nominal(&self, t: f64) -> f64 {
        if t <= 0.0 {
            self.foot
        } else {
            self.top + (self.foot - self.top) * (1.0 - t / self.height)
        }
    }

    /// The most the nominal radius can be raised: the layers' steps and the noise.
    fn raise(&self) -> f64 {
        (STEP + ROUGH) * self.foot
    }
}

impl Shape for Spire {
    /// The distance inside the largest the wall can be, the top's and the foot's.
    fn value(&self, point: [f64; 3]) -> f64 {
        let (t, d) = self.frame(point);
        (self.nominal(t) + self.raise() - d)
            .min(self.height - t)
            .min(t + SINK)
    }

    fn slope(&self) -> f64 {
        1.0 + (self.foot - self.top) / self.height
    }

    fn covers(
        &self,
        seed: u64,
        point: [f64; 3],
        _shrink: f64,
        cache: &mut Option<Corners>,
    ) -> bool {
        self.covers_sized(seed, point, 0.0, cache)
    }

    fn covers_sized(
        &self,
        seed: u64,
        point: [f64; 3],
        size: f64,
        cache: &mut Option<Corners>,
    ) -> bool {
        let (t, d) = self.frame(point);
        if t > self.height || t < -SINK {
            return false;
        }
        let nominal = self.nominal(t);
        // Where it is thin, and far from the thickening's own width, the wall is not asked.
        let thick = stand::thickened(0.0, size, self.height);
        if d >= nominal + self.raise() && d >= thick {
            return false;
        }
        let layer = self.layers.index((self.height - t).max(0.0));
        let rough = value_noise(
            seed ^ ROUGH_SALT,
            point.map(|c| c.floor() as i32),
            ROUGH_CELL,
            cache,
        );
        let radius =
            nominal + self.foot * (STEP * stand::layer_step(self.salt, layer) + ROUGH * rough);
        d < stand::thickened(radius, size, self.height)
    }

    fn depth(&self, point: [f64; 3]) -> f64 {
        (self.height - self.frame(point).0).max(0.0)
    }
}

/// How the allowance of a kind of the module is worked out at a place.
type Rule = fn(&Ground<'_>, &'static str) -> f64;

/// What a spire's kind is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stands {
    /// On land, by the Biome row's density for "spires".
    Spire,
    /// On the shallow sea floor beside a cliff coast.
    SeaStack,
}

/// The kind of spires, or of sea stacks. See the module documentation.
pub struct Spires {
    stands: Stands,
    rule: Rule,
    /// What the rule reads of the Biome rows ([`Kind::allowed_by`]).
    allowed_by: AllowedBy,
    /// Whether a place with a river or a lake near is skipped: a spire does, a stack is in the sea.
    skip_water: bool,
}

/// The allowance of spires: the Biome row's density, on land.
fn spire_rule(ground: &Ground<'_>, _: &'static str) -> f64 {
    if ground.texel.elevation < 0 || ground.texel.family == Family::Ocean {
        return 0.0;
    }
    ground.density.unwrap_or(0.0)
}

/// The allowance of sea stacks: the greatest density that a Biome row of the texel or of one of its
/// eight neighbours gives "sea stacks", over a texel of the sea that is shallow.
fn stack_rule(ground: &Ground<'_>, name: &'static str) -> f64 {
    let t = &ground.texel;
    if t.family != Family::Ocean || !shallow_enough(f64::from(t.elevation) / 4.0) {
        return 0.0;
    }
    let (face, i, j) = ground.location;
    (0..8)
        .filter_map(|slot| ground.map.neighbour8(face, i, j, slot))
        .filter_map(|(f, a, b)| super::row_density(&ground.map.texel(f, a, b), name))
        .fold(0.0, f64::max)
}

/// Whether a texel with an elevation of `metres` can be shallows (at most 30 m deep): the cheap test
/// of its allowance.
fn shallow_enough(metres: f64) -> bool {
    metres >= -SHALLOWS.0 / v(1.0) && metres < 0.0
}

impl Spires {
    /// The spires of the Biome rows that list "spires".
    pub fn land() -> Spires {
        Spires {
            stands: Stands::Spire,
            rule: spire_rule,
            allowed_by: AllowedBy::OwnRow,
            skip_water: true,
        }
    }

    /// The sea stacks of the shallows beside the Biome rows that list "sea stacks".
    pub fn sea_stacks() -> Spires {
        Spires {
            stands: Stands::SeaStack,
            rule: stack_rule,
            allowed_by: AllowedBy::NeighbourRow,
            skip_water: false,
        }
    }

    /// This kind with its own allowance, which the tests put it where they want it with.
    pub fn with_rule(mut self, rule: Rule) -> Spires {
        self.rule = rule;
        self.allowed_by = AllowedBy::Anywhere;
        self
    }

    /// This kind that stands in water too: for the tests to hold the skipping to.
    pub fn in_water(mut self) -> Spires {
        self.skip_water = false;
        self
    }

    pub fn lattice(&self) -> Lattice {
        let edge = match self.stands {
            Stands::Spire => SPIRE_CELL,
            Stands::SeaStack => STACK_CELL,
        };
        Lattice {
            edge,
            // A shape is as far from its cube's edge as it is tall: the cube's own reach is in all
            // three directions (the lattice is of cubes), which the reach above holds, with the
            // sunk foot, and the group's reach to the side.
            overhang: self.reach_above().max(self.reach_aside()),
        }
    }

    fn salt(&self) -> u64 {
        match self.stands {
            Stands::Spire => SALT,
            Stands::SeaStack => STACK_SALT,
        }
    }

    /// The spires of the cube `cell`: none for a cube without a site.
    fn make(&self, map: &WorldMap, cell: [i32; 3]) -> Vec<Arc<Spire>> {
        let mut dice = Dice {
            seed: map.seed() ^ self.salt(),
            cube: cell,
            drawn: 0,
        };
        let Some(site) = stand::anchor_in_cube(map, &mut dice, cell, self.lattice().edge) else {
            return Vec::new();
        };
        let ground = Ground::new(map, self.name(), site.up);
        let density = self.allowance(&ground);
        // The draw is made whatever the density is, so a thinner place has a subset of a denser
        // one's sites.
        let draw = dice.next();
        if density <= 0.0 || draw >= density.min(1.0) {
            return Vec::new();
        }
        let count = match self.stands {
            Stands::Spire if dice.next() < ALONE => 1,
            Stands::Spire => 3 + dice.count((0, 7)) as usize,
            Stands::SeaStack => 1 + dice.count((0, 2)) as usize,
        };
        let radius = match self.stands {
            Stands::Spire => GROUP_RADIUS,
            Stands::SeaStack => v(60.0),
        };
        let (ahead, aside) = tangents(site.up);
        let mut found = Vec::new();
        for member in 0..count {
            let (x, y) = (dice.between((-1.0, 1.0)), dice.between((-1.0, 1.0)));
            let length = (x * x + y * y).sqrt().max(1.0);
            let at = plus(
                plus(site.point, ahead, x / length * radius),
                aside,
                y / length * radius,
            );
            let anchor = stand::ground_at(map, at.map(|c| c / distance(at)));
            // A member of a cluster may reach a Glacier that its site is beside. The member is
            // grown first, so the numbers of `dice` after it do not change.
            let iced = stand::iced(map, &anchor);
            if let Some(spire) = self
                .grow(map, (site.point, anchor), &mut dice, cell, member as u64)
                .filter(|_| !iced)
            {
                found.push(Arc::new(spire));
            }
        }
        found
    }

    /// The spire that grows at `anchor`, if it may: not in the water, and on the ground that the
    /// kind stands on. The numbers of `dice` are drawn whether it does or not.
    fn grow(
        &self,
        map: &WorldMap,
        (site, anchor): ([f64; 3], Anchor),
        dice: &mut Dice,
        cell: [i32; 3],
        member: u64,
    ) -> Option<Spire> {
        let (tall, usual, rare, slender, taper) = (
            dice.next(),
            dice.next(),
            dice.next(),
            dice.between(SLENDER),
            dice.between(TAPER),
        );
        let rise = dice.between(STACK_RISE);
        let (above, ok) = match self.stands {
            Stands::Spire => (anchor.elevation, anchor.elevation >= v(1.0)),
            Stands::SeaStack => (
                -anchor.elevation,
                (-SHALLOWS.0..=-SHALLOWS.1).contains(&anchor.elevation),
            ),
        };
        if !ok {
            return None;
        }
        let height = match self.stands {
            Stands::Spire if rare < RARE => USUAL_TALLEST + (TALLEST - USUAL_TALLEST) * tall,
            Stands::Spire => SHORTEST + (USUAL_TALLEST - SHORTEST) * usual * usual,
            Stands::SeaStack => above + rise,
        };
        let foot = height / (2.0 * slender);
        if self.skip_water && stand::near_water(map, anchor.up, foot * (1.0 + STEP + ROUGH)) {
            return None;
        }
        let texel = map.warped_texel(anchor.up);
        let salt = crate::hash(
            map.seed() ^ self.salt() ^ member.wrapping_mul(0x9e37_79b9_7f4a_7c15),
            cell,
        );
        Some(Spire {
            anchor: anchor.point,
            up: anchor.up,
            site,
            height,
            foot,
            top: foot * taper,
            salt,
            layers: Layers::of(texel.biome),
        })
    }

    fn cell(&self, at: Context<'_>, cell: [i32; 3]) -> Arc<Vec<Arc<Spire>>> {
        cached(at.planet, at.kind, cell, || self.make(at.map, cell))
    }

    /// The spires of the cube at `cell`: for the tests.
    pub fn spires_of(&self, at: Context<'_>, cell: [i32; 3]) -> Arc<Vec<Arc<Spire>>> {
        self.cell(at, cell)
    }

    /// The cube that holds `point`.
    pub fn cell_of(&self, point: [f64; 3]) -> [i32; 3] {
        let lattice = self.lattice();
        point.map(|c| lattice.index(c))
    }
}

impl Kind for Spires {
    fn name(&self) -> &'static str {
        match self.stands {
            Stands::Spire => SPIRES,
            Stands::SeaStack => SEA_STACKS,
        }
    }

    fn cache_key(&self) -> Option<u64> {
        let default = match self.stands {
            Stands::Spire => {
                std::ptr::fn_addr_eq(self.rule, spire_rule as Rule)
                    && self.allowed_by == AllowedBy::OwnRow
                    && self.skip_water
            }
            Stands::SeaStack => {
                std::ptr::fn_addr_eq(self.rule, stack_rule as Rule)
                    && self.allowed_by == AllowedBy::NeighbourRow
                    && !self.skip_water
            }
        };
        default.then_some(0x7370_6972_6573_0001)
    }

    /// Lost at a level where it stands up 4 Voxels or fewer (see [`stand::thickened`]).
    fn seen_at(&self, size: f64) -> bool {
        4.0 * size <= self.reach_above()
    }

    fn effect(&self) -> Effect {
        Effect::Add
    }

    fn reach_above(&self) -> f64 {
        match self.stands {
            Stands::Spire => TALLEST,
            Stands::SeaStack => STACK_REACH,
        }
    }

    /// The group's radius and the widest foot, with the layers' steps and the wall's noise.
    fn reach_aside(&self) -> f64 {
        let group = match self.stands {
            Stands::Spire => GROUP_RADIUS,
            Stands::SeaStack => v(60.0),
        };
        group + WIDEST * (1.0 + STEP + ROUGH)
    }

    fn allowance(&self, ground: &Ground<'_>) -> f64 {
        (self.rule)(ground, self.name())
    }

    fn allowed_by(&self) -> AllowedBy {
        self.allowed_by
    }

    fn may_allow(&self, texel: &Texel) -> bool {
        match self.stands {
            Stands::Spire => texel.elevation >= 0 && texel.family != Family::Ocean,
            Stands::SeaStack => {
                texel.family == Family::Ocean && shallow_enough(f64::from(texel.elevation) / 4.0)
            }
        }
    }

    fn near(
        &self,
        at: Context<'_>,
        low: [f64; 3],
        high: [f64; 3],
        margin: f64,
        visit: &mut dyn FnMut(&Arc<dyn Shape>) -> bool,
    ) -> bool {
        for cell in self.lattice().cells(low, high, margin) {
            for spire in self.cell(at, cell).iter() {
                if Shape::reaches(spire.as_ref(), low, high, margin) {
                    let shape: Arc<dyn Shape> = spire.clone();
                    if visit(&shape) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// The sea level, in Voxels from the Planet's centre, of the ground of `map`: for the tests.
pub fn sea_radius(map: &WorldMap) -> f64 {
    f64::from(map.radius()) + f64::from(SEA_LEVEL)
}
