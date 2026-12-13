//! The test kind (#297): an added sphere and a carved sphere on a lattice. Nothing in the game's
//! Planet adds yet, so these are what the tests put a Formation in the Planet with
//! ([`Planet::with_formations`](crate::planet::Planet::with_formations)) and prove the interface
//! on: the bound, the carving rule, the sea rule and the reach in the shortcuts, each against
//! sampling.

use std::sync::Arc;

use super::{Context, Effect, Ground, Kind, Lattice, Shape, cached};
use crate::caves::Dice;
use crate::distance;
use crate::world_map::{SEA_LEVEL, Texel, WorldMap};

/// A ball: the simplest distance-like field, with a slope of 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ball {
    pub centre: [f64; 3],
    pub radius: f64,
}

impl Shape for Ball {
    fn value(&self, point: [f64; 3]) -> f64 {
        self.radius - distance(std::array::from_fn(|k| point[k] - self.centre[k]))
    }

    fn slope(&self) -> f64 {
        1.0
    }

    /// Below the top of the ball along the line from the Planet's centre through `point`.
    fn depth(&self, point: [f64; 3]) -> f64 {
        let length = distance(point);
        if length == 0.0 {
            return 0.0;
        }
        let up = point.map(|c| c / length);
        let along: f64 = (0..3).map(|k| up[k] * self.centre[k]).sum();
        let from_centre = distance(self.centre);
        let squared = along * along - from_centre * from_centre + self.radius * self.radius;
        if squared < 0.0 {
            return 0.0;
        }
        (along + squared.sqrt() - length).max(0.0)
    }
}

/// Balls on a lattice of cubes: one candidate a cube, kept if the point of the map's ground under
/// it is in the cube and the map allows the kind there.
pub(crate) struct Balls {
    pub name: &'static str,
    pub effect: Effect,
    /// The cube's edge, in Voxels.
    pub edge: i32,
    /// The greatest radius; a ball's is half to all of it.
    pub radius: f64,
    /// Where the map allows the kind: the allowance is 1 there and 0 elsewhere.
    pub allowed: fn(&Texel) -> bool,
    /// Tells this kind's balls from another's.
    pub salt: u64,
    /// For a carving kind, [`Kind::band`].
    pub band: (f64, f64),
}

impl Balls {
    /// How far a ball reaches from the point of the map's ground that its cube holds: added balls
    /// are centred a quarter of their radius above it, carved ones half a radius below.
    fn overhang(&self) -> f64 {
        1.5 * self.radius
    }

    fn lattice(&self) -> Lattice {
        Lattice {
            edge: self.edge,
            overhang: self.overhang(),
        }
    }

    /// The ball of the cube `cell`, if it has one.
    fn make(&self, map: &WorldMap, cell: [i32; 3]) -> Vec<Arc<Ball>> {
        let mut dice = Dice {
            seed: map.seed() ^ self.salt,
            cube: cell,
            drawn: 0,
        };
        let edge = f64::from(self.edge);
        let low = cell.map(|c| f64::from(c) * edge);
        let point: [f64; 3] = std::array::from_fn(|k| low[k] + dice.next() * edge);
        let length = distance(point);
        if length < edge {
            return Vec::new();
        }
        let up = point.map(|c| c / length);
        if self.allowance(&Ground::new(map, self.name, up)) <= 0.0 {
            return Vec::new();
        }
        let ground = f64::from(map.radius()) + f64::from(SEA_LEVEL) + map.elevation_at(up);
        let anchor = up.map(|c| c * ground);
        if (0..3).any(|k| anchor[k] < low[k] || anchor[k] >= low[k] + edge) {
            return Vec::new();
        }
        let radius = self.radius * (0.5 + 0.5 * dice.next());
        let lift = match self.effect {
            Effect::Add => 0.25 * radius,
            Effect::Carve => -0.5 * radius,
        };
        let centre = up.map(|c| c * (ground + lift));
        vec![Arc::new(Ball { centre, radius })]
    }

    fn cell(&self, at: Context<'_>, cell: [i32; 3]) -> Arc<Vec<Arc<Ball>>> {
        cached(at.planet, at.kind, cell, || self.make(at.map, cell))
    }

    /// The balls whose cubes the box from `low` to `high` grown by `margin` touches, the ones that
    /// may reach it only: the kind's own [`Kind::near`], with its balls as they are.
    pub(crate) fn balls_near(
        &self,
        at: Context<'_>,
        low: [f64; 3],
        high: [f64; 3],
        margin: f64,
    ) -> Vec<Arc<Ball>> {
        let mut found = Vec::new();
        for cell in self.lattice().cells(low, high, margin) {
            for ball in self.cell(at, cell).iter() {
                if Shape::reaches(ball.as_ref(), low, high, margin) {
                    found.push(ball.clone());
                }
            }
        }
        found
    }
}

impl Kind for Balls {
    fn name(&self) -> &'static str {
        self.name
    }

    fn effect(&self) -> Effect {
        self.effect
    }

    /// The top of a ball: its centre's lift and its radius, above the map's elevation.
    fn reach_above(&self) -> f64 {
        match self.effect {
            Effect::Add => 1.25 * self.radius,
            Effect::Carve => 0.0,
        }
    }

    fn reach_aside(&self) -> f64 {
        match self.effect {
            Effect::Add => 1.25 * self.radius,
            Effect::Carve => 0.0,
        }
    }

    fn band(&self) -> (f64, f64) {
        match self.effect {
            Effect::Add => (0.0, 0.0),
            Effect::Carve => self.band,
        }
    }

    fn inradius(&self) -> f64 {
        self.radius
    }

    fn allowance(&self, ground: &Ground<'_>) -> f64 {
        if (self.allowed)(&ground.texel) {
            ground.density.unwrap_or(1.0)
        } else {
            0.0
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
        self.balls_near(at, low, high, margin)
            .into_iter()
            .any(|ball| {
                let shape: Arc<dyn Shape> = ball;
                visit(&shape)
            })
    }
}
