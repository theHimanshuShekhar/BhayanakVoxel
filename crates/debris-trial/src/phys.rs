//! The falling body in rapier: how long its collider takes to build and to step.

use crate::grid::*;
use crate::scene::M;
use rapier3d::prelude::*;
use std::time::Instant;

const VOXEL_M: f32 = 1.0 / M as f32;

/// Voxels (in cells of `factor` Voxels) relative to `origin`, as parry wants them.
pub fn cells(voxels: &[[i32; 3]], origin: [i32; 3], factor: i32) -> Vec<IVector> {
    let mut out: Vec<[i32; 3]> = voxels
        .iter()
        .map(|v| std::array::from_fn(|a| (v[a] - origin[a]).div_euclid(factor)))
        .collect();
    out.sort_unstable();
    out.dedup();
    out.into_iter()
        .map(|c| IVector::new(c[0], c[1], c[2]))
        .collect()
}

pub fn voxel_collider(cells: &[IVector], factor: i32) -> Collider {
    let size = VOXEL_M * factor as f32;
    ColliderBuilder::voxels(Vector::new(size, size, size), cells)
        .density(500.0)
        .build()
}

pub struct Run {
    pub steps: usize,
    pub median: f64,
    pub p95: f64,
    pub max: f64,
    pub penetration: f32,
    pub speed: f32,
    pub rest_at: Option<f32>,
    /// How far the body's up has turned from the world's, in degrees.
    pub tilt: f32,
    pub mass: f32,
    pub contacts: usize,
}

impl std::fmt::Display for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} steps: median {:.2} ms, p95 {:.2}, max {:.2}; mass {:.0} kg, tilt {:.0}°, top speed {:.1} m/s, deepest overlap {:.3} m, rest {}, most contact points {}",
            self.steps,
            self.median,
            self.p95,
            self.max,
            self.mass,
            self.tilt,
            self.speed,
            self.penetration,
            self.rest_at
                .map_or("not in the run".to_string(), |t| format!("at {t:.1} s")),
            self.contacts
        )
    }
}

/// Drops `body` with a tipping turn of `turn` radians a second round `pivot` on to `ground`, for
/// up to `seconds` of game time or `wall` seconds of real time.
pub fn run(
    body: Vec<Collider>,
    ground: Collider,
    up: Vector,
    pivot: Vector,
    turn: f32,
    seconds: f32,
    wall: f64,
) -> Run {
    let mut world = PhysicsWorld::new();
    world.gravity = -up * 9.81;
    world.insert_collider(ground, None);
    let handle = world.insert_body(RigidBodyBuilder::dynamic());
    for c in body {
        world.insert_collider(c, Some(handle));
    }
    let side = if up.x.abs() < 0.9 {
        up.cross(Vector::X)
    } else {
        up.cross(Vector::Y)
    }
    .normalize();
    let mass;
    {
        let b = &mut world.bodies[handle];
        b.recompute_mass_properties_from_colliders(&world.colliders);
        mass = b.mass();
        let com = b.center_of_mass();
        let spin = side * turn;
        b.set_angvel(spin, true);
        b.set_linvel(spin.cross(com - pivot), true);
    }
    let dt = world.integration_parameters.dt;
    let start = Instant::now();
    let mut times = Vec::new();
    let (mut penetration, mut speed, mut contacts) = (0.0f32, 0.0f32, 0usize);
    let mut rest_at = None;
    let mut still = 0;
    while (times.len() as f32) * dt < seconds && start.elapsed().as_secs_f64() < wall {
        let t = Instant::now();
        world.step();
        times.push(t.elapsed().as_secs_f64() * 1e3);
        let mut points = 0;
        for pair in world.contact_pairs() {
            for manifold in pair.manifolds() {
                for p in &manifold.points {
                    penetration = penetration.max(-p.dist);
                    points += 1;
                }
            }
        }
        contacts = contacts.max(points);
        let b = &world.bodies[handle];
        speed = speed.max(b.linvel().length());
        if b.linvel().length() < 0.05 && b.angvel().length() < 0.05 {
            still += 1;
        } else {
            still = 0;
        }
        if rest_at.is_none() && still as f32 * dt >= 0.5 {
            rest_at = Some(times.len() as f32 * dt);
        }
    }
    let tilt = (world.bodies[handle].rotation() * up)
        .dot(up)
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees();
    let steps = times.len();
    times.sort_by(f64::total_cmp);
    Run {
        steps,
        median: times[steps / 2],
        p95: times[steps * 95 / 100],
        max: times[steps - 1],
        penetration,
        speed,
        rest_at,
        tilt,
        mass,
        contacts,
    }
}

/// The ground under a falling thing: the top two Voxels of what is left, as cells.
pub fn ground_shell(
    masks: &Masks,
    frame: &Frame,
    origin: [i32; 3],
    radius: f64,
    below: f64,
    above: f64,
) -> Vec<IVector> {
    let mut out = Vec::new();
    let up = frame.up;
    // Two Voxels along the world axis nearest to up.
    let axis = (0..3)
        .max_by(|&a, &b| up[a].abs().total_cmp(&up[b].abs()))
        .expect("an axis");
    let sign = up[axis].signum() as i32;
    for c in masks.sorted_coords() {
        for i in bits(&masks.0[&c]) {
            let v = crate::scene::voxel(c, i);
            let l = frame.local(v);
            if l[0].hypot(l[1]) > radius || l[2] < -below || l[2] > above {
                continue;
            }
            let mut over = v;
            over[axis] += 2 * sign;
            if !masks.has(over) {
                out.push(IVector::new(
                    v[0] - origin[0],
                    v[1] - origin[1],
                    v[2] - origin[2],
                ));
            }
        }
    }
    out
}
