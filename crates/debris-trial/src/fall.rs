//! Felled trees falling on the ground in rapier: the step's cost, the rest, and how far the real
//! Voxels end up in or above the real ground.

use crate::grid::*;
use crate::scene::{CUT_AT, M};
use crate::shapes::{Field, Part, Sums, collider, to_world};
use brick_store::BrickCoord;
use planet_gen::planet::Planet;
use rapier3d::prelude::*;
use std::time::Instant;

/// The first push, in radians a second round the edge of the stump.
const TURN: f32 = 0.4;

#[derive(Clone)]
pub struct Falling {
    pub parts: Vec<Part>,
    pub sums: Sums,
    /// Where its stump stands, from the field's middle.
    pub offset: Vector,
    /// The way that it is pushed, in radians round y.
    pub way: f32,
    /// The trunk's radius at the cut, in metres.
    pub trunk: f32,
}

pub fn direction(way: f32) -> Vector {
    Vector::new(way.cos(), 0.0, way.sin())
}

pub struct Fell {
    pub steps: usize,
    pub median: f64,
    pub p95: f64,
    pub max: f64,
    /// Steps over 8 ms.
    pub over: usize,
    /// Seconds of game time until all bodies were still for half a second.
    pub rest_at: Option<f32>,
    /// How far the worst body moved and turned over the last second.
    pub jitter_mm: f32,
    pub jitter_deg: f32,
    pub overlap: f32,
    pub contacts: usize,
    /// The least and most that a body ended up tipped over, in degrees.
    pub tipped: (f32, f32),
    /// The pose of each body when the first was tilted 45 degrees.
    pub half: Vec<Pose>,
    pub end: Vec<Pose>,
}

impl std::fmt::Display for Fell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "tipped {:.0}° to {:.0}°; {} steps: median {:.2} ms, p95 {:.2}, max {:.2}, {} over 8 ms; rest {}; last second {:.1} mm and {:.2}°; contact points {}, deepest overlap at any step {:.2} m",
            self.tipped.0,
            self.tipped.1,
            self.steps,
            self.median,
            self.p95,
            self.max,
            self.over,
            self.rest_at
                .map_or("NOT reached".to_string(), |t| format!("at {t:.1} s")),
            self.jitter_mm,
            self.jitter_deg,
            self.contacts,
            self.overlap,
        )
    }
}

/// Runs for up to `seconds` of game time or `wall` seconds of real time, and stops two seconds
/// after rest. Sleeping is off, so that jitter shows.
pub fn fall(field: &Field, bodies: &[Falling], frame: &Frame, seconds: f32, wall: f64) -> Fell {
    let mut world = PhysicsWorld::new();
    world.gravity = -Vector::Y * 9.81;
    world.insert_collider(field.collider(), None);
    let mut handles = Vec::new();
    let mut coms = Vec::new();
    for b in bodies {
        let stump = (CUT_AT / M) as f32;
        world.insert_collider(
            ColliderBuilder::cylinder((stump + 1.0) / 2.0, b.trunk)
                .translation(b.offset + Vector::Y * (stump - 1.0) / 2.0),
            None,
        );
        let mass = b.sums.mass(frame);
        let com = mass.local_com;
        let handle = world.insert_body(
            RigidBodyBuilder::dynamic()
                .translation(b.offset)
                .additional_mass_properties(mass)
                .can_sleep(false),
        );
        world.insert_collider(collider(&b.parts), Some(handle));
        let pivot = direction(b.way) * b.trunk + Vector::Y * stump;
        let spin = Vector::Y.cross(direction(b.way)) * TURN;
        let body = &mut world.bodies[handle];
        body.set_angvel(spin, true);
        body.set_linvel(spin.cross(com - pivot), true);
        handles.push(handle);
        coms.push(com);
    }
    let dt = world.integration_parameters.dt;
    let begin = Instant::now();
    let mut times = Vec::new();
    let mut trail: Vec<Vec<(Vector, Rotation)>> = vec![Vec::new(); bodies.len()];
    let (mut overlap, mut contacts, mut still) = (0.0f32, 0usize, 0);
    let mut rest_at = None;
    let mut half = Vec::new();
    while (times.len() as f32) * dt < seconds && begin.elapsed().as_secs_f64() < wall {
        let t = Instant::now();
        world.step();
        times.push(t.elapsed().as_secs_f64() * 1e3);
        let mut points = 0;
        for pair in world.contact_pairs() {
            for manifold in pair.manifolds() {
                for p in &manifold.points {
                    overlap = overlap.max(-p.dist);
                    points += 1;
                }
            }
        }
        contacts = contacts.max(points);
        let mut all_still = true;
        for (k, &h) in handles.iter().enumerate() {
            let b = &world.bodies[h];
            all_still &= b.linvel().length() < 0.05 && b.angvel().length() < 0.05;
            let pose = *b.position();
            trail[k].push((pose.rotation * coms[k] + pose.translation, pose.rotation));
        }
        still = if all_still { still + 1 } else { 0 };
        if rest_at.is_none() && still as f32 * dt >= 0.5 {
            rest_at = Some(times.len() as f32 * dt);
        }
        if half.is_empty() {
            let tilted = handles.iter().any(|&h| {
                (world.bodies[h].rotation() * Vector::Y).y < std::f32::consts::FRAC_1_SQRT_2
            });
            if tilted {
                half = handles
                    .iter()
                    .map(|&h| *world.bodies[h].position())
                    .collect();
            }
        }
        if rest_at.is_some_and(|r| times.len() as f32 * dt > r + 2.0) {
            break;
        }
    }
    let end: Vec<Pose> = handles
        .iter()
        .map(|&h| *world.bodies[h].position())
        .collect();
    let (mut jitter_mm, mut jitter_deg) = (0.0f32, 0.0f32);
    for t in &trail {
        let window = &t[t.len().saturating_sub(60)..];
        for (p, r) in window {
            jitter_mm = jitter_mm.max((*p - window[0].0).length() * 1000.0);
            jitter_deg = jitter_deg.max(r.angle_between(window[0].1).to_degrees());
        }
    }
    let tipped = end.iter().fold((f32::MAX, 0.0f32), |(low, high), p| {
        let angle = (p.rotation * Vector::Y)
            .y
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees();
        (low.min(angle), high.max(angle))
    });
    let steps = times.len();
    let over = times.iter().filter(|&&t| t > 8.0).count();
    times.sort_by(f64::total_cmp);
    Fell {
        steps,
        median: times[steps / 2],
        p95: times[steps * 95 / 100],
        max: times[steps - 1],
        over,
        rest_at,
        jitter_mm,
        jitter_deg,
        overlap,
        contacts,
        tipped,
        half: if half.is_empty() { end.clone() } else { half },
        end,
    }
}

/// A body's Voxel, as a point of the standing tree in the physics frame.
#[derive(Clone, Copy)]
pub struct Point {
    pub at: Vector,
    pub leaf: bool,
    /// In the upper half of the standing tree: the crown.
    pub upper: bool,
}

pub struct Sink {
    pub wood_sunk: f64,
    pub wood_median_cm: f64,
    pub wood_worst_cm: f64,
    pub leaf_sunk: f64,
    pub leaf_worst_cm: f64,
    /// The least height of the crown's wood above the ground, in metres: above zero it floats.
    pub crown_wood_gap: f32,
    /// The same for all of the crown.
    pub crown_gap: f32,
}

impl std::fmt::Display for Sink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "wood in the ground {:.1} % (median {:.0} cm, worst {:.0} cm); leaves in the ground {:.1} % (worst {:.0} cm); crown's lowest wood {:+.2} m over the ground, lowest Voxel of any kind {:+.2} m",
            self.wood_sunk * 100.0,
            self.wood_median_cm,
            self.wood_worst_cm,
            self.leaf_sunk * 100.0,
            self.leaf_worst_cm,
            self.crown_wood_gap,
            self.crown_gap,
        )
    }
}

/// How deep in the real ground's Voxels the points are with the body at `pose`.
pub fn sink(
    ground: &Planet,
    frame: &Frame,
    field: &Field,
    points: &[Point],
    pose: Pose,
    threads: usize,
) -> Sink {
    // The depth in Voxels, and the height over the height-map.
    let found = machine::par_pieces(points.len().div_ceil(4096), threads, |p| {
        let mut lazy = Lazy::new(ground);
        points[p * 4096..((p + 1) * 4096).min(points.len())]
            .iter()
            .map(|point| {
                let at = pose.rotation * point.at + pose.translation;
                let q = to_world(frame, at);
                let mut solid = |up: f64| {
                    let v: [i32; 3] =
                        std::array::from_fn(|a| (q[a] + frame.up[a] * up).floor() as i32);
                    let l = v.map(|c| c.rem_euclid(8) as usize);
                    let m = lazy.mask(BrickCoord(v.map(|c| c.div_euclid(8))));
                    get(&m, l[0] + 8 * l[1] + 64 * l[2])
                };
                let mut deep = 0u32;
                while deep < 60 && solid(f64::from(deep)) {
                    deep += 1;
                }
                (deep, at.y - field.height(at.x, at.z))
            })
            .collect::<Vec<_>>()
    });
    let (mut wood, mut leaves, mut sunk_wood, mut sunk_leaves) = (0u64, 0u64, 0u64, 0u64);
    let mut depths = [0u64; 61];
    let (mut worst_leaf, mut crown_wood, mut crown) = (0u32, f32::MAX, f32::MAX);
    for (point, (deep, gap)) in points.iter().zip(found.into_iter().flatten()) {
        if point.leaf {
            leaves += 1;
            sunk_leaves += u64::from(deep > 0);
            worst_leaf = worst_leaf.max(deep);
        } else {
            wood += 1;
            if deep > 0 {
                sunk_wood += 1;
                depths[deep as usize] += 1;
            }
        }
        if point.upper {
            crown = crown.min(gap);
            if !point.leaf {
                crown_wood = crown_wood.min(gap);
            }
        }
    }
    let cm = |voxels: u32| f64::from(voxels) * 100.0 / M;
    let mut seen = 0;
    let median = depths
        .iter()
        .position(|&n| {
            seen += n;
            seen * 2 >= sunk_wood
        })
        .unwrap_or(0) as u32;
    Sink {
        wood_sunk: sunk_wood as f64 / wood.max(1) as f64,
        wood_median_cm: if sunk_wood == 0 { 0.0 } else { cm(median) },
        wood_worst_cm: cm(depths.iter().rposition(|&n| n > 0).unwrap_or(0) as u32),
        leaf_sunk: sunk_leaves as f64 / leaves.max(1) as f64,
        leaf_worst_cm: cm(worst_leaf),
        crown_wood_gap: crown_wood,
        crown_gap: crown,
    }
}
