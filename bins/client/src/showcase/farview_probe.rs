//! Diagnosis only (evening sun): `client far-view probe`. No GPU. It takes ground points seen by
//! a far-view place's camera and walks each one towards the sun the renderer would use, over the
//! generator's own ground height (curvature included) and its single Voxels (Formations, Plants).

use std::error::Error;
use std::path::Path;

use brick_store::{VOXELS_PER_METRE, VoxelCoord};
use planet_gen::planet::{Planet, tangents};
use render::daylight::{DaySky, LocalFrame, PINNED_DATE, SkyFit, latitude_degrees};

use super::flight::{Flight, V3};
use super::places::PlanetPlaces;
use super::script::Script;
use crate::bench::lookdev::tour::World as TourWorld;

const M: f64 = VOXELS_PER_METRE;

fn dot(a: V3, b: V3) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}
fn add(a: V3, b: V3, s: f64) -> V3 {
    std::array::from_fn(|i| a[i] + b[i] * s)
}
fn len(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: V3) -> V3 {
    a.map(|c| c / len(a))
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Compass (east, north) at a unit `up`, as someone standing there sees them: the north pole is
/// +y, and east is on the right of one who faces it.
fn enu(up: V3) -> (V3, V3) {
    let north = unit(add([0.0, 1.0, 0.0], up, -up[1]));
    (cross(north, up), north)
}

/// Height over the ground (or the sea, if higher) in metres, and the ground's own height over sea.
fn clearance(planet: &Planet, q: V3, cache: &mut planet_gen::planet::PictureGround) -> (f64, f64) {
    let h = planet.ground_height_cached(q, cache);
    let over = (len(q) - planet.sea_radius() - h.max(0.0)) / M;
    (over, h / M)
}

/// The first point of the straight ray from `from` towards `dir` that is under the ground, out to
/// `reach` metres: (metres along, ground height there).
fn ground_hit(planet: &Planet, from: V3, dir: V3, reach: f64) -> Option<(f64, f64)> {
    let mut cache = Default::default();
    let mut t = 1.0;
    while t < reach {
        let q = add(from, dir, t * M);
        let (over, h) = clearance(planet, q, &mut cache);
        if over < 0.0 {
            return Some((t, h));
        }
        if over > 12_000.0 {
            return None;
        }
        t += (over * 0.3).clamp(1.0, 50.0).max(t * 0.004).min(100.0);
    }
    None
}

/// The first solid Voxel on the ray from `near` to `reach` metres that stands over the ground
/// (a Formation, a Plant), stepping `step` metres: (metres along, metres over the ground, name).
fn voxel_hit(
    planet: &Planet,
    from: V3,
    dir: V3,
    near: f64,
    reach: f64,
    step: f64,
) -> Option<(f64, f64, String)> {
    let mut cache = Default::default();
    let mut t = near;
    while t < reach {
        let q = add(from, dir, t * M);
        let (over, _) = clearance(planet, q, &mut cache);
        if over > 1_500.0 {
            return None;
        }
        if over > 0.0 {
            let c = VoxelCoord(q.map(|c| c.floor() as i32));
            if let Some(material) = planet.voxel(c) {
                return Some((t, over, format!("{material:?}")));
            }
        }
        t += step;
    }
    None
}

/// The highest angle over the point's level of the ground along the great circle that starts at
/// `from` towards the level direction `level`, out to `reach` metres: (degrees, metres away).
fn horizon(planet: &Planet, from: V3, level: V3, reach: f64) -> (f64, f64) {
    let mut cache = Default::default();
    let up = unit(from);
    let r = len(from);
    let mut best = (-90.0, 0.0);
    let mut d = 2.0;
    while d < reach {
        let a = d * M / r;
        let q_up = unit(add(up.map(|c| c * a.cos()), level, a.sin()));
        let at = q_up.map(|c| c * r);
        let h = planet.ground_height_cached(at, &mut cache).max(0.0);
        let q = q_up.map(|c| c * (planet.sea_radius() + h));
        let v = add(q, from, -1.0);
        let z = dot(v, up);
        let flat = len(add(v, up, -z));
        let angle = z.atan2(flat).to_degrees();
        if angle > best.0 {
            best = (angle, d);
        }
        d += (d * 0.01).max(2.0).min(150.0);
    }
    best
}

pub(super) fn time_at(fit: &SkyFit, latitude: f64, degrees: f64, rising: bool) -> Option<f64> {
    let up = |t: f64| f64::from(DaySky::on(fit, t, PINNED_DATE, latitude).sun_elevation_degrees());
    if up(0.5) < degrees {
        return None;
    }
    let (mut low, mut high) = if rising { (0.0, 0.5) } else { (0.5, 1.0) };
    for _ in 0..40 {
        let mid = 0.5 * (low + high);
        if (up(mid) < degrees) == rising {
            low = mid;
        } else {
            high = mid;
        }
    }
    Some(0.5 * (low + high))
}

pub fn run(shot: &Path) -> Result<u8, Box<dyn Error>> {
    let text = std::fs::read_to_string(shot)?;
    let script = Script::parse(&text)?;
    let planet = Planet::from_shared_map(std::sync::Arc::new(crate::world_map().0));
    let tour_world = TourWorld::new(&planet, machine::bulk_threads());
    let places = PlanetPlaces::new(&tour_world, !script.tour_names().is_empty());
    let keys = script.resolve(&places)?;
    let flight = Flight::new(&keys, script.settings(&places))?;
    let ground = places.ground();
    let ground: &dyn Fn(V3) -> f64 = &ground;
    let noon = flight.pose_at(0.0, Some(ground));
    let camera = noon.camera();
    let frame = LocalFrame::of(&camera);
    let fit = SkyFit::at_spawn(latitude_degrees(planet.spawn()));
    let latitude = latitude_degrees(camera.position);
    let up = unit(camera.position);
    let (east, north) = enu(up);
    let bearing = |v: V3| {
        dot(v, east)
            .atan2(dot(v, north))
            .to_degrees()
            .rem_euclid(360.0)
    };
    let (ahead, aside) = tangents(up);
    println!(
        "radius {} m, sea radius {} m, spawn latitude {:.2}, fit bearing {:.2}",
        f64::from(planet.radius()) / M,
        planet.sea_radius() / M,
        latitude_degrees(planet.spawn()),
        fit.bearing_degrees()
    );
    println!(
        "camera latitude {latitude:.3}, {:.1} m over sea, up {up:?}",
        (len(camera.position) - planet.sea_radius()) / M
    );
    println!(
        "camera looks to bearing {:.1}; sky frame: side bearing {:.1}, back bearing {:.1} (tangents: ahead {:.1}, aside {:.1})",
        bearing(camera.forward()),
        bearing(frame.side),
        bearing(frame.back),
        bearing(ahead),
        bearing(aside)
    );

    let mut times: Vec<(String, f64)> = Vec::new();
    for (rising, degrees) in [
        (false, 8.0),
        (false, 20.0),
        (false, 27.0),
        (false, 30.0),
        (false, 35.0),
        (false, 43.0),
        (true, 24.0),
        (true, 8.0),
    ] {
        if let Some(t) = time_at(&fit, latitude, degrees, rising) {
            let sky = DaySky::on(&fit, t, PINNED_DATE, latitude);
            let w = frame.to_world(sky.sun).map(f64::from);
            let w = unit(w);
            let name = format!("{} {degrees}", if rising { "morning" } else { "evening" });
            println!(
                "{name}: time {t:.4}, local sun {:?}, world bearing {:.1}, elevation at camera {:.2}",
                sky.sun,
                bearing(w),
                dot(w, up).asin().to_degrees()
            );
            times.push((name, t));
        }
    }

    // Ground points seen in the 480 x 1440 strip.
    let tan_v = (camera.fov_y / 2.0).tan();
    let tan_h = tan_v * 480.0 / 1440.0;
    let (f, r) = (camera.forward(), camera.right());
    let cam_up = camera.up();
    let mut points = Vec::new();
    for ny in [-0.05, -0.15, -0.3, -0.5, -0.7, -0.9] {
        for nx in [-0.8, 0.0, 0.8] {
            let d = unit(add(add(f, r, nx * tan_h), cam_up, ny * tan_v));
            if let Some((t, h)) = ground_hit(&planet, camera.position, d, 20_000.0) {
                let q = add(camera.position, d, (t - 2.0) * M);
                let n = unit(q);
                let hh = planet.ground_height(q).max(0.0);
                points.push((
                    format!("pixel ({nx:+.1},{ny:+.2}) {t:.0} m away, ground {h:.0} m"),
                    n.map(|c| c * (planet.sea_radius() + hh + 0.5 * M)),
                ));
            }
        }
    }
    println!("{} ground points", points.len());

    let reports = machine::par_map(&points, 1, machine::bulk_threads(), |(name, p)| {
        let mut out = format!("{name}\n");
        for (time, t) in &times {
            let sky = DaySky::on(&fit, *t, PINNED_DATE, latitude);
            let s = unit(frame.to_world(sky.sun).map(f64::from));
            let up = unit(*p);
            let elevation = dot(s, up).asin().to_degrees();
            let level = unit(add(s, up, -dot(s, up)));
            let (angle, at) = horizon(&planet, *p, level, 60_000.0);
            let hit = ground_hit(&planet, *p, s, 60_000.0);
            let near = voxel_hit(&planet, *p, s, 0.5, 60.0, 0.25);
            let far = voxel_hit(&planet, *p, s, 60.0, 8_000.0, 4.0);
            out += &format!(
                "  {time:<11} sun {elevation:5.1}  ground horizon {angle:5.1} at {at:>6.0} m  ray: {}  voxels near: {}  far: {}\n",
                hit.map_or("clear".into(), |(t, h)| format!(
                    "GROUND at {t:.0} m (h {h:.0})"
                )),
                near.map_or("-".into(), |(t, o, m)| format!(
                    "{m} at {t:.1} m, {o:.1} m up"
                )),
                far.map_or("-".into(), |(t, o, m)| format!(
                    "{m} at {t:.0} m, {o:.0} m up"
                )),
            );
        }
        out
    });
    for r in reports {
        println!("{r}");
    }
    Ok(0)
}

/// The same spot of ground seen from the far side: `pose` looks at the point `metres` ahead of it,
/// and the new camera is 600 m past that point and 250 m above it (high enough to be out of the
/// hills), looking back.
pub(super) fn flipped(mut pose: super::flight::Pose, metres: f64) -> super::flight::Pose {
    let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f64>();
    let unit = |a: [f64; 3]| {
        let length = dot(a, a).sqrt();
        a.map(|c| c / length)
    };
    let voxels = brick_store::VOXELS_PER_METRE;
    let target: [f64; 3] =
        std::array::from_fn(|a| pose.position[a] + pose.forward[a] * metres * voxels);
    let up = unit(target);
    let off: [f64; 3] = std::array::from_fn(|a| pose.position[a] - target[a]);
    let rise = dot(off, up);
    let level = unit(std::array::from_fn(|a| off[a] - rise * up[a]));
    pose.position =
        std::array::from_fn(|a| target[a] + (250.0 * up[a] - 600.0 * level[a]) * voxels);
    pose.forward = unit(std::array::from_fn(|a| target[a] - pose.position[a]));
    pose
}

/// One pixel for each G-buffer pixel: green where the cube face seen is turned to `sun` (a shadow
/// ray may be cast from it), red where it is turned away (none is), blue where nothing was hit.
/// Also prints the shares, and the shares of the six face directions.
pub(super) fn faces(gbuffer: &render::GBuffer, sun: [f32; 3]) -> render::Image {
    let (mut hit, mut lit) = (0u64, 0u64);
    let mut by_face = [0u64; 6];
    let mut rgba = Vec::with_capacity(gbuffer.depth.len() * 4);
    for (depth, n) in gbuffer.depth.iter().zip(&gbuffer.normal) {
        let colour = if *depth < 0.0 {
            [90, 140, 255, 255]
        } else {
            hit += 1;
            for a in 0..3 {
                if n[a] != 0.0 {
                    by_face[a * 2 + usize::from(n[a] < 0.0)] += 1;
                }
            }
            if (0..3).map(|a| n[a] * sun[a]).sum::<f32>() > 0.0 {
                lit += 1;
                [40, 200, 60, 255]
            } else {
                [210, 40, 30, 255]
            }
        };
        rgba.extend(colour);
    }
    let share = |n: u64| 100.0 * n as f64 / hit.max(1) as f64;
    eprintln!(
        "  faces: sun {sun:?}; of {hit} hit pixels {:.1}% show a face turned to the sun; \
         seen faces +x {:.1}% -x {:.1}% +y {:.1}% -y {:.1}% +z {:.1}% -z {:.1}%",
        share(lit),
        share(by_face[0]),
        share(by_face[1]),
        share(by_face[2]),
        share(by_face[3]),
        share(by_face[4]),
        share(by_face[5])
    );
    render::Image {
        width: gbuffer.width,
        height: gbuffer.height,
        rgba,
    }
}
