//! Leaning cliffs (#302, docs/terrain.md, "Formations and Landmarks"): a tilted slab grown out of
//! a slope steeper than about 45°, an added Formation kind (`Effect::Add`).
//!
//! - **The slab** is 30 to 200 m tall, 40 to 150 m along the slope's contour and 10 to 30 m thick,
//!   and **leans downhill** by up to 30 m (at most 0.4 of its height): its top is that far from
//!   the line up from its foot, towards the way the slope falls, so it overhangs the ground below.
//!   Its foot goes 100 m under the ground, so it is held to the Relief wherever the Relief is.
//!   The value is the least of the distances to its four walls and its ends, which each fall by
//!   at most `1 + lean / height` for a distance along the ground (the tilt shears the slab),
//!   and the wall is roughened by a noise of 3.2 m cells, so the value is an upper bound.
//! - **Where.** A site is a cube of 200 m, on a texel whose Biome row lists "leaning cliffs" and
//!   whose ground at the site is steeper than 45° (`>= 1` Voxel of rise for a Voxel of run, the
//!   map's slope there): along most steep faces. The allowance is the row's density for the texel
//!   (the texel's steepest slope or a neighbour's must be 45° at least, which the site's slope is
//!   under), and the density is the share of sites that stand. Slabs skip river channels and
//!   lakes.
//! - **Far away.** A leaning cliff keeps the normal rule: it agrees where it is 4 Voxels across
//!   and in volume (1.5×) below, and is not thickened. Bricks of level 10 and up (Voxels of 51 m
//!   and more) have none ([`COARSEST_LEVEL`]): a slab, at most 30 m thick, is under one Voxel
//!   thick there (the user's decision of 2026-12-23). This is what their content holds; the
//!   bounds that are about the Voxels of level 0 (`solid_below`, `air_below`) have the slabs at
//!   every level.
//!
//! The reach above the ground is 200 m, to the side 100 m (half the slab's length, its thickness
//! and its lean).

use std::sync::Arc;

use super::stand::{self, cross, dot, minus};
use super::{AllowedBy, Context, Effect, Ground, Kind, LEANING_CLIFFS, Lattice, Shape, cached};
use crate::caves::Dice;
use crate::world_map::{Texel, WorldMap};
use crate::{Corners, distance, value_noise};

const fn v(metres: f64) -> f64 {
    stand::v(metres)
}

/// The cube of a site: 200 m.
pub const CELL: i32 = v(200.0) as i32;
/// How far above the ground a slab reaches: 200 m.
pub const REACH_ABOVE: f64 = v(200.0);
/// How far to the side of the site: half a slab's length with its thickness and lean, 100 m.
pub const REACH_ASIDE: f64 = v(100.0);

/// The slope's steepness above which a slab grows: 1, which is 45°.
pub const STEEP: f64 = 1.0;
/// The slab's height, half length and half thickness.
const HEIGHT: (f64, f64) = (v(30.0), v(200.0));
const HALF_LENGTH: (f64, f64) = (v(20.0), v(75.0));
const HALF_THICK: (f64, f64) = (v(5.0), v(15.0));
/// The coarsest level whose bricks have leaning cliffs.
const COARSEST_LEVEL: usize = 9;
/// How far it leans, at the most (30 m), and at the most as a share of its height.
const LEAN: f64 = v(30.0);
const LEAN_SHARE: f64 = 0.4;
/// How far under the ground it goes: 100 m.
const SINK: f64 = v(100.0);
/// How far the noise moves the walls, as a share of the half thickness, and its cell (3.2 m).
const ROUGH: f64 = 0.15;
const ROUGH_CELL: i32 = 64;
/// The share of the steep sites that a row's density of 1 gives a slab.
const CHANCE: f64 = 1.0;

const SALT: u64 = 0xc11f_f5a8_0000_0005;
const ROUGH_SALT: u64 = 0xc11f_0f0f_5eed_0006;

/// One slab. See the module documentation.
#[derive(Clone, Copy, Debug)]
pub struct Slab {
    /// The point of the map's ground it grows from, and the directions up, along the contour and
    /// downhill (the way it leans).
    pub anchor: [f64; 3],
    pub up: [f64; 3],
    pub along: [f64; 3],
    pub downhill: [f64; 3],
    pub height: f64,
    pub half_length: f64,
    pub half_thick: f64,
    /// How far the top is from the line up from the foot, downhill.
    pub lean: f64,
}

impl Slab {
    /// The coordinates of `point`: up, along the contour, and across the slab (downhill of its
    /// centreline at that height).
    fn local(&self, point: [f64; 3]) -> [f64; 3] {
        let from = minus(point, self.anchor);
        let t = dot(from, self.up);
        [
            t,
            dot(from, self.along),
            dot(from, self.downhill) - self.lean * (t / self.height).max(0.0),
        ]
    }
}

impl Shape for Slab {
    fn value(&self, point: [f64; 3]) -> f64 {
        let [t, x, z] = self.local(point);
        (self.half_length - x.abs())
            .min(self.half_thick * (1.0 + ROUGH) - z.abs())
            .min(self.height - t)
            .min(t + SINK)
    }

    /// The tilt shears the slab: a step along `downhill` moves `z` by one and a step up by the
    /// lean over the height.
    fn slope(&self) -> f64 {
        1.0 + self.lean / self.height
    }

    fn covers(
        &self,
        seed: u64,
        point: [f64; 3],
        _shrink: f64,
        cache: &mut Option<Corners>,
    ) -> bool {
        let [t, x, z] = self.local(point);
        if t > self.height || t < -SINK || x.abs() >= self.half_length {
            return false;
        }
        let rough = value_noise(
            seed ^ ROUGH_SALT,
            point.map(|c| c.floor() as i32),
            ROUGH_CELL,
            cache,
        );
        z.abs() < self.half_thick * (1.0 + ROUGH * rough)
    }

    fn depth(&self, point: [f64; 3]) -> f64 {
        (self.height - self.local(point)[0]).max(0.0)
    }
}

/// How the allowance is worked out at a place.
type Rule = fn(&Ground<'_>, &'static str) -> f64;

/// The allowance of leaning cliffs: the Biome row's density where the texel, or a neighbour of it,
/// is steep enough to have a face of 45° in it.
fn cliff_rule(ground: &Ground<'_>, _: &'static str) -> f64 {
    match ground.density {
        Some(d) if ground.map.steepest_near(ground.direction) >= STEEP => d,
        _ => 0.0,
    }
}

/// The kind of leaning cliffs.
pub struct LeaningCliffs {
    rule: Rule,
    /// What the rule reads of the Biome rows ([`Kind::allowed_by`]).
    allowed_by: AllowedBy,
}

impl LeaningCliffs {
    pub fn new() -> LeaningCliffs {
        LeaningCliffs {
            rule: cliff_rule,
            allowed_by: AllowedBy::OwnRowSteep,
        }
    }

    /// This kind with its own allowance, which the tests put it where they want it with.
    pub fn with_rule(mut self, rule: Rule) -> LeaningCliffs {
        self.rule = rule;
        self.allowed_by = AllowedBy::Anywhere;
        self
    }

    pub fn lattice(&self) -> Lattice {
        Lattice {
            edge: CELL,
            // In every direction: the slab's height above its foot holds its sunk foot (100 m) and
            // its length, thickness and lean to the side.
            overhang: REACH_ABOVE.max(REACH_ASIDE),
        }
    }

    pub fn cell_of(&self, point: [f64; 3]) -> [i32; 3] {
        point.map(|c| self.lattice().index(c))
    }

    /// The slab of the cube `cell`, if it has one.
    fn make(&self, map: &WorldMap, cell: [i32; 3]) -> Vec<Arc<Slab>> {
        let mut dice = Dice {
            seed: map.seed() ^ SALT,
            cube: cell,
            drawn: 0,
        };
        let Some(site) = stand::anchor_in_cube(map, &mut dice, cell, CELL) else {
            return Vec::new();
        };
        let draw = dice.next();
        let ground = Ground::new(map, LEANING_CLIFFS, site.up);
        let density = self.allowance(&ground);
        if density <= 0.0 || draw >= (density * CHANCE).min(1.0) {
            return Vec::new();
        }
        // The slope here: steeper than 45°, and downhill is the way it falls.
        let slope = map.grain_at(site.up).slope;
        let steepness = distance(slope);
        if steepness < STEEP || site.elevation < 0.0 {
            return Vec::new();
        }
        let downhill = stand::minus([0.0; 3], slope.map(|c| c / steepness));
        let (along, height) = (cross(site.up, downhill), dice.between(HEIGHT));
        let slab = Slab {
            anchor: site.point,
            up: site.up,
            along,
            downhill,
            height,
            half_length: dice.between(HALF_LENGTH),
            half_thick: dice.between(HALF_THICK),
            lean: dice.between((0.0, LEAN)).min(LEAN_SHARE * height),
        };
        // Slabs skip river channels and lakes.
        if stand::near_water(map, site.up, slab.half_length) {
            return Vec::new();
        }
        vec![Arc::new(slab)]
    }

    fn cell(&self, at: Context<'_>, cell: [i32; 3]) -> Arc<Vec<Arc<Slab>>> {
        cached(at.planet, at.kind, cell, || self.make(at.map, cell))
    }

    /// The slabs of the cube `cell`: for the tests.
    pub fn slabs_of(&self, at: Context<'_>, cell: [i32; 3]) -> Arc<Vec<Arc<Slab>>> {
        self.cell(at, cell)
    }
}

impl Default for LeaningCliffs {
    fn default() -> LeaningCliffs {
        LeaningCliffs::new()
    }
}

impl Kind for LeaningCliffs {
    fn name(&self) -> &'static str {
        LEANING_CLIFFS
    }

    /// Up to the Voxels of [`COARSEST_LEVEL`], 25.6 m. A slab is not thickened, so from the next
    /// level, whose Voxels of 51 m are thicker than any slab, asking for it costs more than the
    /// few Voxels it would give.
    fn seen_at(&self, size: f64) -> bool {
        size <= f64::from(1u32 << COARSEST_LEVEL)
    }

    fn effect(&self) -> Effect {
        Effect::Add
    }

    fn reach_above(&self) -> f64 {
        REACH_ABOVE
    }

    fn reach_aside(&self) -> f64 {
        REACH_ASIDE
    }

    fn allowance(&self, ground: &Ground<'_>) -> f64 {
        (self.rule)(ground, LEANING_CLIFFS)
    }

    fn may_allow(&self, texel: &Texel) -> bool {
        texel.elevation >= 0
    }

    fn allowed_by(&self) -> AllowedBy {
        self.allowed_by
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
            for slab in self.cell(at, cell).iter() {
                if Shape::reaches(slab.as_ref(), low, high, margin) {
                    let shape: Arc<dyn Shape> = slab.clone();
                    if visit(&shape) {
                        return true;
                    }
                }
            }
        }
        false
    }
}
