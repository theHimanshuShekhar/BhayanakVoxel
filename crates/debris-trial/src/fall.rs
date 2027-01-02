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
    /// The same for the contacts with the ground alone, and with a stump alone.
    pub overlap_ground: f32,
    pub overlap_stump: f32,
    /// The most that an end or corner of a shape was under the ground straight below it, after
    /// any step, in metres, and when.
    pub under: f32,
    pub under_at: f32,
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
            "tipped {:.0}° to {:.0}°; {} steps: median {:.2} ms, p95 {:.2}, max {:.2}, {} over 8 ms; rest {}; last second {:.1} mm and {:.2}°; contact points {}, deepest overlap at any step {:.2} m (ground {:.2}, stump {:.2}); most under the ground at any step {:.2} m at {:.1} s",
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
            self.overlap_ground,
            self.overlap_stump,
            self.under,
            self.under_at,
        )
    }
}

/// Runs for up to `seconds` of game time or `wall` seconds of real time, and stops two seconds
/// after rest. Sleeping is off, so that jitter shows.
pub fn fall(field: &Field, bodies: &[Falling], frame: &Frame, seconds: f32, wall: f64) -> Fell {
    let mut world = PhysicsWorld::new();
    world.gravity = -Vector::Y * 9.81;
    let ground = world.insert_collider(field.collider(), None);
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
    let (mut overlap_ground, mut overlap_stump) = (0.0f32, 0.0f32);
    let (mut under, mut under_at) = (0.0f32, 0.0f32);
    let tips: Vec<Vec<(Vector, f32)>> = bodies
        .iter()
        .map(|b| b.parts.iter().flat_map(|p| spheres(p, false)).collect())
        .collect();
    let mut rest_at = None;
    let mut half = Vec::new();
    while (times.len() as f32) * dt < seconds && begin.elapsed().as_secs_f64() < wall {
        let t = Instant::now();
        world.step();
        times.push(t.elapsed().as_secs_f64() * 1e3);
        let mut points = 0;
        for pair in world.contact_pairs() {
            let with_ground = pair.collider1 == ground || pair.collider2 == ground;
            // A contact with no body's collider on one side is a body against a stump.
            let fixed = |h: ColliderHandle| world.colliders[h].parent().is_none();
            let with_stump = !with_ground && (fixed(pair.collider1) || fixed(pair.collider2));
            for manifold in pair.manifolds() {
                for p in &manifold.points {
                    overlap = overlap.max(-p.dist);
                    if with_ground {
                        overlap_ground = overlap_ground.max(-p.dist);
                    }
                    if with_stump {
                        overlap_stump = overlap_stump.max(-p.dist);
                    }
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
            for &(p, r) in &tips[k] {
                let depth = depth_under(field, pose.rotation * p + pose.translation, r);
                if depth > under {
                    (under, under_at) = (depth, times.len() as f32 * dt);
                }
            }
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
        overlap_ground,
        overlap_stump,
        under,
        under_at,
        contacts,
        tipped,
        half: if half.is_empty() { end.clone() } else { half },
        end,
    }
}

/// A shape as balls (a centre and a radius): with `fine` all through it, without only its ends
/// or corners.
fn spheres(part: &Part, fine: bool) -> Vec<(Vector, f32)> {
    match part {
        Part::Capsule { a, b, r } => {
            let n = if fine {
                ((*b - *a).length() / r.max(0.05)).ceil().clamp(1.0, 256.0) as usize
            } else {
                1
            };
            (0..=n)
                .map(|i| (a.lerp(*b, i as f32 / n as f32), *r))
                .collect()
        }
        Part::Box { centre, turn, half } => {
            let n = if fine { 8 } else { 1 };
            let at = |i: usize| 2.0 * i as f32 / n as f32 - 1.0;
            let mut out = Vec::new();
            for x in 0..=n {
                for y in 0..=n {
                    for z in 0..=n {
                        let corner = *half * Vector::new(at(x), at(y), at(z));
                        out.push((*centre + *turn * corner, 0.0));
                    }
                }
            }
            out
        }
        Part::Hull { points } => points.iter().map(|&p| (p, 0.0)).collect(),
    }
}

/// How far the bottom of a ball is under the height-map straight below it: above zero is under.
fn depth_under(field: &Field, centre: Vector, radius: f32) -> f32 {
    field.height(centre.x, centre.z) - (centre.y - radius)
}

/// How each part of a shape lies against the ground at one pose. Depths are in metres, above
/// zero under the ground.
pub struct Under {
    /// For each part: at its lowest point, against the height-map straight below.
    pub lowest: Vec<f32>,
    /// For each part: the deepest of any of its points.
    pub deepest: Vec<f32>,
    /// For each part: how far its lowest point is inside the real ground's Voxels, straight up.
    pub in_voxels: Vec<f32>,
}

/// A limb deeper than this is counted.
pub const UNDER: f32 = 0.2;

impl Under {
    pub fn median_lowest(&self) -> f32 {
        let mut v = self.lowest.clone();
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    }

    pub fn worst(depths: &[f32]) -> f32 {
        depths.iter().copied().fold(f32::MIN, f32::max)
    }

    pub fn over(depths: &[f32]) -> usize {
        depths.iter().filter(|&&d| d > UNDER).count()
    }
}

impl std::fmt::Display for Under {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let median = self.median_lowest();
        write!(
            f,
            "{} parts; lowest point of each against the ground straight below (+ is under): median {:+.2} m, worst {:+.2} m, {} more than {:.0} cm under; any point of a part: worst {:+.2} m, {} more than {:.0} cm under; lowest point inside the real ground's Voxels: worst {:.2} m, {} more than {:.0} cm in",
            self.lowest.len(),
            median,
            Self::worst(&self.lowest),
            Self::over(&self.lowest),
            UNDER * 100.0,
            Self::worst(&self.deepest),
            Self::over(&self.deepest),
            UNDER * 100.0,
            Self::worst(&self.in_voxels),
            Self::over(&self.in_voxels),
            UNDER * 100.0,
        )
    }
}

pub fn under(ground: &Planet, frame: &Frame, field: &Field, parts: &[Part], pose: Pose) -> Under {
    let mut lazy = Lazy::new(ground);
    let mut out = Under {
        lowest: Vec::new(),
        deepest: Vec::new(),
        in_voxels: Vec::new(),
    };
    for part in parts {
        let balls: Vec<(Vector, f32)> = spheres(part, true)
            .into_iter()
            .map(|(p, r)| (pose.rotation * p + pose.translation, r))
            .collect();
        let (low, r) = balls
            .iter()
            .copied()
            .min_by(|a, b| (a.0.y - a.1).total_cmp(&(b.0.y - b.1)))
            .expect("a point");
        out.lowest.push(depth_under(field, low, r));
        out.deepest.push(
            balls
                .iter()
                .map(|&(p, r)| depth_under(field, p, r))
                .fold(f32::MIN, f32::max),
        );
        let q = to_world(frame, low - Vector::Y * r);
        let mut deep = 0u32;
        while deep < 200 {
            let v: [i32; 3] =
                std::array::from_fn(|a| (q[a] + frame.up[a] * f64::from(deep)).floor() as i32);
            let l = v.map(|c| c.rem_euclid(8) as usize);
            if !get(
                &lazy.mask(BrickCoord(v.map(|c| c.div_euclid(8)))),
                l[0] + 8 * l[1] + 64 * l[2],
            ) {
                break;
            }
            deep += 1;
        }
        out.in_voxels.push((f64::from(deep) / M) as f32);
    }
    out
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
    /// Where the wood that is more than [`UNDER`] in the ground was on the standing tree: how
    /// many points, their heights over the anchor, and their distance from the trunk's axis.
    pub deep_wood: usize,
    pub deep_height: (f32, f32),
    pub deep_out: f32,
}

impl std::fmt::Display for Sink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "wood over {} cm in: {} points, from {:.1} to {:.1} m up the standing tree, at most {:.1} m from the trunk's axis; wood in the ground {:.1} % (median {:.0} cm, worst {:.0} cm); leaves in the ground {:.1} % (worst {:.0} cm); crown's lowest wood {:+.2} m over the ground, lowest Voxel of any kind {:+.2} m",
            (UNDER * 100.0).round(),
            self.deep_wood,
            if self.deep_wood == 0 {
                0.0
            } else {
                self.deep_height.0
            },
            if self.deep_wood == 0 {
                0.0
            } else {
                self.deep_height.1
            },
            self.deep_out,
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
    let (mut deep_wood, mut deep_height, mut deep_out) = (0, (f32::MAX, f32::MIN), 0.0f32);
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
            if f64::from(deep) / M > f64::from(UNDER) {
                deep_wood += 1;
                deep_height = (deep_height.0.min(point.at.y), deep_height.1.max(point.at.y));
                deep_out = deep_out.max(point.at.x.hypot(point.at.z));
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
        deep_wood,
        deep_height,
        deep_out,
    }
}
