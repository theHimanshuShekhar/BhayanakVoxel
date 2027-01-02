//! The commands of the #695 trial.

use crate::fall::{self, Falling, Point};
use crate::grid::*;
use crate::job::{self, Body, Ground, Outcome, Spec};
use crate::scene::*;
use crate::shapes::{self, Field, Part};
use crate::{fast, picture};
use brick_store::BrickCoord;
use planet_gen::planet::{Planet, PlantSite, ProtoTree};
use rapier3d::prelude::*;
use std::sync::Arc;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_nanos(16_666_667);

/// A tree with its ground, ready to be felled: the cut is made.
pub struct Setup {
    pub site: PlantSite,
    pub frame: Frame,
    pub spec: Spec,
    pub ground: Ground,
}

/// Generates the ground's bricks where the tree is, and makes the cut (`cut`).
pub fn setup(planet: &Planet, which: &str, workers: usize, cut: bool) -> Setup {
    let (giant, site) = pick(planet, which);
    let frame = Frame::new(site.anchor);
    let radius = trunk_radius(planet, giant, &site, &frame) + 3.0;
    let tree = planet.proto_tree(giant, site.anchor).expect("the tree");
    let mut coords = fast::near(&tree, machine::threads()).coords;
    coords.extend(frame.bricks(radius, 8.0, CUT_AT + CUT_THICK + 8.0));
    coords.sort_unstable();
    coords.dedup();
    let mut ground = Ground::new(generate(planet, &coords, machine::threads()));
    for c in frame.bricks(radius, -CUT_AT + 8.0, CUT_AT + CUT_THICK + 8.0) {
        for i in 0..512 {
            let v = voxel(c, i);
            let l = frame.local(v);
            if cut
                && l[2] >= CUT_AT
                && l[2] < CUT_AT + CUT_THICK
                && l[0].hypot(l[1]) <= radius
                && ground.material(v).is_some_and(solid_material)
            {
                ground.set(v, None);
            }
        }
    }
    Setup {
        site,
        frame,
        spec: Spec {
            giant,
            anchor: site.anchor,
            radius,
            workers,
        },
        ground,
    }
}

/// A figure of `/proc/self/status`, in MB.
fn memory(name: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix(name))
        .and_then(|l| l.split_whitespace().next())
        .and_then(|kb| kb.parse::<u64>().ok())
        .map_or(0, |kb| kb / 1024)
}

pub fn body_hash(body: &Body) -> u64 {
    let mut coords: Vec<_> = body.bricks.keys().copied().collect();
    coords.sort_unstable();
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for c in coords {
        for v in c {
            h = (h ^ v as u32 as u64).wrapping_mul(0x100_0000_01b3);
        }
        h = (h ^ body.bricks[&c].content_hash()).wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// Question 1: the whole felling job on a clock of 60 ticks a second.
pub fn run_job(planet: Arc<Planet>, which: &str, workers: usize) {
    let mut s = setup(&planet, which, workers, true);
    // Forget the peak so far, so that it is the job's own.
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    let before = memory("VmRSS:");
    let r = job::run(planet, &mut s.ground, s.spec, TICK);
    let (peak, after) = (memory("VmHWM:"), memory("VmRSS:"));
    println!("tree: {}", crate::describe(&s.site));
    println!(
        "job with {workers} worker(s): {} ticks, {:.2} s from the cut to the fall",
        r.ticks, r.seconds
    );
    let (worst, stage) = r.worst();
    let mut main: Vec<f64> = r.main.iter().map(|m| m.0).collect();
    main.sort_by(f64::total_cmp);
    println!(
        "main thread a tick: median {:.2} ms, worst {worst:.2} ms (stage {stage}), {} ticks over 8 ms; swap tick {:.2} ms",
        main[main.len() / 2],
        main.iter().filter(|&&m| m > 8.0).count(),
        r.main.last().expect("a tick").0,
    );
    println!(
        "after the fall: {} ticks to move the ground's bricks in, worst {:.2} ms",
        r.fold.len(),
        r.fold.iter().copied().fold(0.0, f64::max)
    );
    println!("memory: {before} MB before, peak {peak} MB, {after} MB after (ground and body held)");
    match &r.outcome {
        Outcome::Held => println!("outcome: HELD (the flood inside the tree reached the stump)"),
        Outcome::Falls(b) => println!(
            "outcome: falls; {} Voxels ({} wood, {} leaf), {:.1} t, {} body bricks, {} left over, {} collision parts, hash {:016x}",
            r.counts.loose,
            b.sums.wood,
            b.sums.leaf,
            b.sums.kg() / 1000.0,
            b.bricks.len(),
            r.counts.leftover,
            b.parts.len(),
            body_hash(b),
        ),
    }
}

/// A felled tree and what the shapes are made from and measured with.
struct Felled {
    setup: Setup,
    body: Body,
    /// Every wood Voxel.
    wood: Vec<[i32; 3]>,
    /// At most about 400,000 Voxels, as points of the physics frame.
    points: Vec<Point>,
    height: f32,
}

fn felled(planet: &Arc<Planet>, which: &str) -> Felled {
    // One thread is the caller's, which applies the ticks, as in the `job` command.
    let workers = machine::threads().saturating_sub(1).max(1);
    let mut setup = setup(planet, which, workers, true);
    let r = job::run(
        planet.clone(),
        &mut setup.ground,
        setup.spec,
        Duration::ZERO,
    );
    let Outcome::Falls(body) = r.outcome else {
        panic!("{which} is held");
    };
    let mut coords: Vec<_> = body.bricks.keys().copied().collect();
    coords.sort_unstable();
    let frame = setup.frame;
    let total = (body.sums.wood + body.sums.leaf) as usize;
    let stride = total.div_ceil(400_000).max(1);
    let mut wood = Vec::new();
    let mut points = Vec::new();
    let mut top = 0.0f64;
    let mut n = 0usize;
    for c in coords {
        let brick = &body.bricks[&c];
        for i in bits(&brick.solid_mask()) {
            let v = voxel(c, i);
            let local = [i as u8 & 7, (i >> 3) as u8 & 7, (i >> 6) as u8];
            let leaf = brick.get(local).is_some_and(is_leaf);
            if !leaf {
                wood.push(v);
            }
            top = top.max(frame.local(v)[2]);
            if n % stride == 0 {
                let p = [0, 1, 2].map(|a| f64::from(v[a]) + 0.5);
                points.push(Point {
                    at: shapes::to_local(&frame, p),
                    leaf,
                    upper: false,
                });
            }
            n += 1;
        }
    }
    let height = (top / M) as f32;
    for p in &mut points {
        p.upper = p.at.y > height / 2.0;
    }
    println!(
        "tree: {}; {} Voxels, {:.1} t; {} points measured (1 in {stride})",
        crate::describe(&setup.site),
        total,
        body.sums.kg() / 1000.0,
        points.len()
    );
    Felled {
        setup,
        body,
        wood,
        points,
        height,
    }
}

type Variant = (String, Vec<Part>);

fn variants(planet: &Planet, f: &Felled, all: bool, ground: Option<&Field>) -> Vec<Variant> {
    let tree = planet
        .proto_tree(f.setup.spec.giant, f.setup.site.anchor)
        .expect("the tree");
    let frame = &f.setup.frame;
    let mut out = Vec::new();
    // The least radius of a limb that gets a shape, in Voxels of 5 cm.
    for least in if all {
        &[8.0, 4.0, 2.0, 0.0][..]
    } else {
        &[4.0, 2.0, 0.0][..]
    } {
        out.push((
            format!("capsules r{least}"),
            shapes::limbs(&tree, frame, *least, false),
        ));
    }
    out.push((
        "capsules r0 with butt".into(),
        recommended(&tree, f, ground),
    ));
    for least in if all {
        &[8.0, 4.0, 2.0, 0.0][..]
    } else {
        &[4.0, 0.0][..]
    } {
        out.push((
            format!("limb boxes r{least}"),
            shapes::limbs(&tree, frame, *least, true),
        ));
    }
    for cell in [8, 4] {
        out.push((
            format!("cell boxes {} cm", cell * 5),
            shapes::cell_boxes(&f.wood, frame, cell, 1, (f.setup.spec.radius / M) as f32),
        ));
    }
    out.push(("hulls 4 m".into(), shapes::hulls(&f.wood, frame, 4.0)));
    // A thin tree has no limb over the thicker limits.
    out.retain(|(name, parts)| {
        if parts.is_empty() {
            println!("\n### {name}: no limb this thick, so no shape");
        }
        !parts.is_empty()
    });
    out
}

/// The shape that the trial recommends: a capsule for every limb, and convex pieces round the
/// butt.
fn recommended(tree: &ProtoTree, f: &Felled, ground: Option<&Field>) -> Vec<Part> {
    let frame = &f.setup.frame;
    let wide = ((f.setup.spec.radius - 3.0) / M).max(0.1) as f32;
    let mut out = shapes::limbs(tree, frame, 0.0, false);
    out.extend(shapes::butt(&f.wood, frame, wide, ground));
    out
}

/// Fells `which` with the recommended shape and lets it come to rest. Then gives how its parts
/// lie against the ground, once for each of `lower`: the resting body moved that many metres
/// down. None when it does not come to rest.
#[cfg(test)]
pub fn rest_under(planet: &Arc<Planet>, which: &str, lower: &[f32]) -> Option<Vec<fall::Under>> {
    let f = felled(planet, which);
    let terrain = planet.as_ref().clone().without_plants();
    let frame = f.setup.frame;
    let field = field(&terrain, &frame, f.height + 5.0);
    let tree = planet
        .proto_tree(f.setup.spec.giant, f.setup.site.anchor)
        .expect("the tree");
    let body = Falling {
        parts: recommended(&tree, &f, Some(&field)),
        sums: f.body.sums,
        offset: Vector::ZERO,
        way: flattest(&field, f.height),
        trunk: ((f.setup.spec.radius - 3.0) / M).max(0.1) as f32,
    };
    let fell = fall::fall(&field, std::slice::from_ref(&body), &frame, 30.0, 300.0);
    fell.rest_at?;
    Some(
        lower
            .iter()
            .map(|&down| {
                let mut pose = fell.end[0];
                pose.translation.y -= down;
                fall::under(&terrain, &frame, &field, &body.parts, pose)
            })
            .collect(),
    )
}

fn field(terrain: &Planet, frame: &Frame, half: f32) -> Field {
    let cell = if half > 40.0 { 0.4 } else { 0.25 };
    let start = Instant::now();
    let field = Field::new(terrain, frame, half, cell, machine::threads());
    println!(
        "ground: height-map of {} cells of {} cm, made in {:.0} ms ({} threads)",
        field.cells(),
        cell * 100.0,
        start.elapsed().as_secs_f64() * 1e3,
        machine::threads()
    );
    field
}

/// The way along which the ground changes least, so that a tree does not fall off a ledge.
fn flattest(field: &Field, reach: f32) -> f32 {
    let rough = |way: f32| {
        (1..=16)
            .map(|k| {
                let d = fall::direction(way) * reach * k as f32 / 16.0;
                (field.height(d.x, d.z) - field.height(0.0, 0.0)).abs()
            })
            .fold(0.0, f32::max)
    };
    (0..16)
        .map(|i| i as f32 * std::f32::consts::TAU / 16.0)
        .min_by(|&a, &b| rough(a).total_cmp(&rough(b)))
        .expect("a way")
}

/// Question 2: each collision shape, one tree.
pub fn run_shapes(planet: Arc<Planet>, which: &str, only: Option<&str>, out: &std::path::Path) {
    let f = felled(&planet, which);
    let terrain = planet.as_ref().clone().without_plants();
    let frame = f.setup.frame;
    let field = field(&terrain, &frame, f.height + 5.0);
    let way = flattest(&field, f.height);
    println!(
        "pushed towards {:.0}°, the way along which the ground changes least",
        way.to_degrees()
    );
    let trunk = ((f.setup.spec.radius - 3.0) / M).max(0.1) as f32;
    std::fs::create_dir_all(out).expect("the folder for pictures");
    for (name, parts) in variants(&planet, &f, true, Some(&field)) {
        if only.is_some_and(|o| !name.starts_with(o)) {
            continue;
        }
        let count = parts.len();
        let body = Falling {
            parts,
            sums: f.body.sums,
            offset: Vector::ZERO,
            way,
            trunk,
        };
        let fell = fall::fall(&field, std::slice::from_ref(&body), &frame, 20.0, 90.0);
        println!("\n### {which}, {name}: {count} parts\n{fell}");
        let stands = fall::under(&terrain, &frame, &field, &body.parts, Pose::IDENTITY);
        println!(
            "shape standing, before the push: any point of a part under the ground: worst {:+.2} m, {} more than {:.0} cm",
            fall::Under::worst(&stands.deepest),
            fall::Under::over(&stands.deepest),
            fall::UNDER * 100.0
        );
        let sink = fall::sink(
            &terrain,
            &frame,
            &field,
            &f.points,
            fell.end[0],
            machine::threads(),
        );
        println!("at rest: {sink}");
        println!(
            "shape at rest: {}",
            fall::under(&terrain, &frame, &field, &body.parts, fell.end[0])
        );
        let file = out.join(format!("{which}-{}.png", name.replace(' ', "-")));
        picture::draw(&file, &field, &body, &f.points, fell.half[0], fell.end[0]);
        println!("picture: {}", file.display());
    }
}

/// Question 2: ten oaks falling at once, as ten copies of the one oak.
pub fn run_ten(planet: Arc<Planet>) {
    let f = felled(&planet, "lone");
    let terrain = planet.as_ref().clone().without_plants();
    // The lone oak stands on a ledge, so the ten fall on the ground of the forest tree, which is
    // flat.
    let (_, place) = pick(&planet, "forest");
    let frame = Frame::new(place.anchor);
    // Far enough apart that no two crowns start inside each other.
    let reach = f
        .points
        .iter()
        .map(|p| p.at.x.hypot(p.at.z))
        .fold(0.0, f32::max);
    let apart = 2.0 * reach + 1.0;
    println!("stumps {apart:.1} m apart, five in each of two rows");
    let field = field(&terrain, &frame, 2.5 * apart + f.height);
    let trunk = ((f.setup.spec.radius - 3.0) / M).max(0.1) as f32;
    for (name, parts) in variants(&planet, &f, false, None) {
        let count = parts.len();
        let bodies: Vec<Falling> = (0..10)
            .map(|k| {
                let x = ((k % 5) as f32 - 2.0) * apart;
                let z = ((k / 5) as f32 - 0.5) * apart;
                Falling {
                    parts: parts.clone(),
                    sums: f.body.sums,
                    offset: Vector::new(x, field.height(x, z) - field.height(0.0, 0.0), z),
                    way: k as f32 * std::f32::consts::TAU / 10.0,
                    trunk,
                }
            })
            .collect();
        let fell = fall::fall(&field, &bodies, &frame, 20.0, 120.0);
        println!("\n### ten oaks, {name}: {count} parts each\n{fell}");
        // How the ten lie at the end: the least and the most of each number over them.
        let (mut wood, mut worst, mut points, mut parts_under) = ((f64::MAX, 0.0f64), 0.0f64, 0, 0);
        for (body, &end) in bodies.iter().zip(&fell.end) {
            let sink = fall::sink(&terrain, &frame, &field, &f.points, end, machine::threads());
            wood = (wood.0.min(sink.wood_sunk), wood.1.max(sink.wood_sunk));
            worst = worst.max(sink.wood_worst_cm);
            points += sink.deep_wood;
            let under = fall::under(&terrain, &frame, &field, &body.parts, end);
            parts_under += fall::Under::over(&under.deepest);
        }
        println!(
            "at the end, over the ten: wood in the ground {:.1} % to {:.1} %, worst {worst:.0} cm, {points} points more than {:.0} cm in; {parts_under} parts more than {:.0} cm under the ground",
            wood.0 * 100.0,
            wood.1 * 100.0,
            fall::UNDER * 100.0,
            fall::UNDER * 100.0
        );
    }
}

/// The generator's two methods for one tree, timed.
pub fn run_generator(planet: &Planet, which: &str, old: bool) {
    let (giant, site) = pick(planet, which);
    let threads = machine::threads();
    let start = Instant::now();
    let tree = planet.proto_tree(giant, site.anchor).expect("the tree");
    let grown = start.elapsed().as_secs_f64();
    let start = Instant::now();
    let near = fast::near(&tree, threads);
    let found = start.elapsed().as_secs_f64();
    let start = Instant::now();
    let claims = fast::claim_all(&tree, &near, threads);
    let claimed = start.elapsed().as_secs_f64();
    println!(
        "{which}, new method, {threads} thread(s): tree grown {:.0} ms, {} shapes, near bricks {:.0} ms ({} bricks, {} brick-shape pairs), claim {:.0} ms; {} Voxels in {} bricks, hash {:016x}",
        grown * 1e3,
        tree.shapes(),
        found * 1e3,
        near.coords.len(),
        near.pairs(),
        claimed * 1e3,
        fast::voxels(&claims),
        claims.len(),
        fast::hash(&claims),
    );
    if old {
        let start = Instant::now();
        let c = fast::compare(&tree, &claims, threads);
        println!(
            "{which}, old method, {threads} thread(s): {:.1} s with the comparison; {} bricks asked; {} Voxels (new: {}); {} bricks differ",
            start.elapsed().as_secs_f64(),
            c.asked,
            c.old,
            c.new,
            c.differing_bricks
        );
    }
}

/// How far the height-map is from the real top of the ground, on a grid of columns.
pub fn run_field(planet: &Planet, which: &str) {
    let (_, site) = pick(planet, which);
    let terrain = planet.clone().without_plants();
    let frame = Frame::new(site.anchor);
    let half = (site.height / M) as f32 + 5.0;
    let field = field(&terrain, &frame, half);
    let mut lazy = Lazy::new(&terrain);
    let mut errors = Vec::new();
    for i in 0..40 {
        for j in 0..40 {
            let place = |k: i32| (k as f32 + 0.5) / 40.0 * 2.0 * half - half;
            let (x, z) = (place(i), place(j));
            let q = shapes::to_world(&frame, Vector::new(x, field.height(x, z), z));
            let mut solid = |up: f64| {
                let v: [i32; 3] = std::array::from_fn(|a| (q[a] + frame.up[a] * up).floor() as i32);
                let l = v.map(|c| c.rem_euclid(8) as usize);
                let m = lazy.mask(BrickCoord(v.map(|c| c.div_euclid(8))));
                get(&m, l[0] + 8 * l[1] + 64 * l[2])
            };
            // The first air going up from 3 m under the map.
            let mut up = -60.0;
            while up < 60.0 && solid(up) {
                up += 1.0;
            }
            errors.push((up / M * 100.0).abs());
        }
    }
    errors.sort_by(f64::total_cmp);
    let mut real = Vec::new();
    for x in [-8.0f32, -4.0, -2.0, -1.0, 0.0, 1.0, 2.0, 4.0, 8.0] {
        let y = field.height(x, 0.0);
        let q = shapes::to_world(&frame, Vector::new(x, -6.0, 0.0));
        let mut up = 0.0;
        loop {
            let v: [i32; 3] = std::array::from_fn(|a| (q[a] + frame.up[a] * up).floor() as i32);
            let l = v.map(|c| c.rem_euclid(8) as usize);
            let m = lazy.mask(BrickCoord(v.map(|c| c.div_euclid(8))));
            if !get(&m, l[0] + 8 * l[1] + 64 * l[2]) || up > 240.0 {
                break;
            }
            up += 1.0;
        }
        real.push(format!("x {x}: map {y:.2} real {:.2}", up / M - 6.0));
    }
    println!(
        "{which}: ground height over the anchor, in metres: {}",
        real.join("; ")
    );
    println!(
        "{which}: height-map against the real ground on 1600 columns: median {:.0} cm, p95 {:.0} cm, worst {:.0} cm",
        errors[errors.len() / 2],
        errors[errors.len() * 95 / 100],
        errors[errors.len() - 1]
    );
}
