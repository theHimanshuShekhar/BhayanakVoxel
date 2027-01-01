//! The places the automaton is measured in.

use crate::world::{Frame, LOOSE, SOLID, Tick, WATER, World};
use crate::{Opts, planet};
use brick_store::{Brick, BrickCoord, Material, VOXELS_PER_METRE as VPM, VoxelCoord};
use planet_gen::planet::{Planet, tangents};
use std::time::{Duration, Instant};

const SOIL: Material = Material(2);

fn norm(v: [f64; 3]) -> [f64; 3] {
    let l = v.iter().map(|c| c * c).sum::<f64>().sqrt();
    v.map(|c| c / l)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The tilted up of the Spawn, for the made-up boxes: no axis of the grid.
const TILTED: [f64; 3] = [0.723, 0.668, 0.178];
const ALIGNED: [f64; 3] = [0.0, 0.0, 1.0];

fn flat_frame(up: [f64; 3]) -> Frame {
    let up = norm(up);
    let (ex, _) = if up == ALIGNED {
        ([1.0, 0.0, 0.0], [0.0; 3])
    } else {
        tangents(up)
    };
    Frame {
        origin: [0.0; 3],
        ex,
        ey: cross(up, ex),
        up,
    }
}

type Rule = Box<dyn Fn([f64; 3], Option<Material>) -> Option<Material> + Sync>;

/// A made-up world: `rule` says what each Voxel is.
fn made<'a>(opts: &Opts, up: [f64; 3], domain: [[f64; 3]; 2], rule: Rule) -> World<'a> {
    let frame = flat_frame(up);
    let source = Box::new(move |c: BrickCoord| {
        let mut brick = Brick::AIR;
        for z in 0..8 {
            for y in 0..8 {
                for x in 0..8 {
                    let local = [x, y, z];
                    if let Some(m) = rule(frame.local(c.voxel(local).0), None) {
                        brick.set(local, Some(m));
                    }
                }
            }
        }
        brick
    });
    let mut w = World::new(opts.cfg(frame.up), frame, domain, source);
    w.substeps = opts.substeps;
    w
}

/// A place on the generated ground, with `pre` changing the Voxels as they are loaded.
fn placed<'a>(
    planet: &'a Planet,
    opts: &Opts,
    frame: Frame,
    domain: [[f64; 3]; 2],
    pre: Rule,
) -> World<'a> {
    let source = Box::new(move |c: BrickCoord| {
        let mut brick = planet.brick(c);
        for z in 0..8 {
            for y in 0..8 {
                for x in 0..8 {
                    let local = [x, y, z];
                    let old = brick.get(local);
                    let new = pre(frame.local(c.voxel(local).0), old);
                    if new != old {
                        brick.set(local, new);
                    }
                }
            }
        }
        brick
    });
    let mut w = World::new(opts.cfg(frame.up), frame, domain, source);
    w.substeps = opts.substeps;
    w
}

/// The frame at `x`, `y` metres from the Spawn, on the ground, with `ex` along `ahead` (in the
/// same two tangents) and the height zero at `height` metres above the sea (the ground if None).
fn frame_at(planet: &Planet, x: f64, y: f64, ahead: [f64; 2], height: Option<f64>) -> Frame {
    let spawn = planet.spawn();
    let (t1, t2) = tangents(norm(spawn));
    let up = norm(std::array::from_fn(|a| {
        spawn[a] + (t1[a] * x + t2[a] * y) * VPM
    }));
    let flat: [f64; 3] = std::array::from_fn(|a| t1[a] * ahead[0] + t2[a] * ahead[1]);
    let along: f64 = (0..3).map(|a| flat[a] * up[a]).sum();
    let ex = norm(std::array::from_fn(|a| flat[a] - up[a] * along));
    let on_sphere = up.map(|c| c * f64::from(planet.radius()));
    let h = height.map_or_else(|| planet.ground_height(on_sphere), |m| m * VPM);
    let r = planet.sea_radius() + h;
    Frame {
        origin: up.map(|c| c * r),
        ex,
        ey: cross(up, ex),
        up,
    }
}

/// The breach: a pond 10 x 16 m and 1.5 m deep dug into a 0.15 slope, then a 2 m cut.
fn breach<'a>(planet: &'a Planet, opts: &Opts) -> World<'a> {
    // Downhill is against the ground's gradient there.
    let frame = frame_at(planet, -360.0, -300.0, [-0.149, -0.032], None);
    let pre: Rule = Box::new(|[x, y, h], old| {
        let inside = (-10.0..0.0).contains(&x) && y.abs() < 8.0;
        let rim = !inside && (-11.0..1.0).contains(&x) && y.abs() < 9.0;
        if inside && h > -1.7 {
            (h <= -0.2).then_some(WATER)
        } else if rim && old.is_none() && h <= 0.1 && h > -2.0 {
            Some(SOIL)
        } else {
            old
        }
    });
    let mut w = placed(
        planet,
        opts,
        frame,
        [[-13.0, -18.0, -10.0], [40.0, 18.0, 3.0]],
        pre,
    );
    w.sink = Some(Box::new(|[x, y, _]| x > 36.0 || y.abs() > 16.0));
    w.load_box([-11.5, -9.5, -2.4], [11.0, 9.5, 0.4]);
    w
}

fn dig(w: &mut World) {
    w.edit(&|[x, y, h], old| {
        let cut = (-0.3..22.0).contains(&x) && y.abs() < 1.0 && h > -1.5 - 0.02 * x.max(0.0);
        match old {
            Some(m) if cut && m != WATER => None,
            _ => old,
        }
    });
}

/// A 3 m column of loose sand, 3 m across, on nearly flat ground.
fn sand<'a>(planet: &'a Planet, opts: &Opts) -> World<'a> {
    let frame = frame_at(planet, -120.0, 300.0, [1.0, 0.0], None);
    let pre: Rule = Box::new(|[x, y, h], old| {
        if old.is_none() && x.hypot(y) < 1.5 && (0.3..3.3).contains(&h) {
            Some(LOOSE)
        } else {
            old
        }
    });
    let mut w = placed(
        planet,
        opts,
        frame,
        [[-9.0, -9.0, -4.0], [9.0, 9.0, 5.0]],
        pre,
    );
    w.load_box([-2.0, -2.0, -1.0], [2.0, 2.0, 3.5]);
    w.grid.wake_all();
    w
}

/// 30 m of a generated river, with a spring at the upstream end and a sink at the other.
fn river<'a>(planet: &'a Planet, opts: &Opts) -> World<'a> {
    let (x, y) = (-140.0, 4320.0);
    // Downstream is the way the water's surface is lowest 15 m off.
    let mut best = (f64::MAX, [1.0, 0.0], 0.0);
    let mut cache = Default::default();
    let here = frame_at(planet, x, y, [1.0, 0.0], None);
    let (_, water) = planet.ground_and_water_cached(here.origin, &mut cache);
    for k in 0..72 {
        let a = f64::from(k) * std::f64::consts::TAU / 72.0;
        let d = [a.cos(), a.sin()];
        let f = frame_at(planet, x + d[0] * 15.0, y + d[1] * 15.0, d, None);
        let (g, w) = planet.ground_and_water_cached(f.origin, &mut cache);
        if w > g && w < best.0 {
            best = (w, d, (water - w) / VPM);
        }
    }
    eprintln!(
        "river: water {:.2} m, falls {:.2} m over 15 m downstream",
        water / VPM,
        best.2
    );
    let frame = frame_at(planet, x, y, best.1, Some(water / VPM));
    let mut w = placed(
        planet,
        opts,
        frame,
        [[-15.0, -14.0, -3.5], [15.0, 14.0, 1.5]],
        Box::new(|_, old| old),
    );
    w.load_box([-15.0, -14.0, -3.5], [15.0, 14.0, 1.0]);
    // The spring: the water cells of the first half metre.
    for &id in w.grid.sorted().to_vec().iter() {
        let s = w.grid.bricks[id as usize].coord;
        for i in 0..512 {
            if w.grid.bricks[id as usize].water(i) == 0 {
                continue;
            }
            let c = crate::ca::cell_of(i);
            let n = w.grid.cfg.n;
            let l = w
                .frame
                .local(std::array::from_fn(|a| (s[a] * 8 + c[a]) * n + n / 2));
            if l[0] < -14.4 {
                w.spring.push((id, i));
            }
        }
    }
    w.sink = Some(Box::new(|[x, _, _]| x > 14.4));
    // Woken but left alone: no spring and no sink.
    if std::env::var_os("FLUIDS_STILL").is_some() {
        w.spring.clear();
        w.sink = None;
    }
    w.grid.wake_all();
    w
}

fn scene_world<'a>(name: &str, planet: &'a Planet, opts: &Opts) -> World<'a> {
    match name {
        "breach" => {
            let mut w = breach(planet, opts);
            dig(&mut w);
            w
        }
        "sand" => sand(planet, opts),
        "river" => river(planet, opts),
        _ => panic!("no scene {name}"),
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

#[derive(Default)]
struct Sum {
    ticks: u32,
    peak: u64,
    active: u64,
    active_bricks: u64,
    changed: u64,
    sim: Duration,
    worst: Duration,
    serial: Duration,
    merge: Duration,
    write: Duration,
    worst_write: Duration,
    load: Duration,
    voxels: u64,
    bricks: u64,
    snapshot: u64,
    deferred: u64,
}

impl Sum {
    fn add(&mut self, t: &Tick) {
        self.ticks += 1;
        self.peak = self.peak.max(t.sim.active);
        self.active += t.sim.active;
        self.active_bricks += t.sim.active_bricks;
        self.changed += t.sim.changed;
        self.sim += t.sim.total;
        self.worst = self.worst.max(t.sim.total);
        self.serial += t.sim.serial;
        self.merge += t.sim.merge;
        self.deferred += t.sim.deferred;
        self.write += t.write;
        self.worst_write = self.worst_write.max(t.write);
        self.load += t.load;
        self.voxels += t.bytes.voxels;
        self.bricks += t.bytes.bricks;
        self.snapshot += t.bytes.snapshot;
    }
}

/// Runs a scene until it sleeps or `--steps` ticks, printing one line a second.
pub fn scene(name: &str, opts: &Opts) {
    let planet = planet();
    let mut w = scene_world(name, &planet, opts);
    w.count_bytes = opts.bytes;
    let (water0, sand0) = w.grid.volume();
    println!(
        "{name}: n {} sub {} reach {} threads {}; {} sim bricks; water {:.1} m3, sand {} cells",
        opts.n,
        opts.substeps,
        opts.reach,
        opts.threads,
        w.grid.bricks.len(),
        water0 as f64 / 1000.0 / VPM.powi(3),
        sand0
    );
    println!("second  active  changed  sim_ms  write_ms  MB/s_delta  MB/s_brick  front_m");
    let mut all = Sum::default();
    let mut second = Sum::default();
    let mut front: f64 = 0.0;
    let mut slept = None;
    let mut over: u32 = 0;
    for tick in 1..=opts.steps {
        let t = w.tick();
        front = front.max(t.front_x);
        all.add(&t);
        second.add(&t);
        if t.sim.active > 100 {
            over = tick;
        }
        if name == "breach" && [20, 100, 200, 600, 1200, 2400].contains(&tick) {
            let mut out = 0u64;
            w.each_voxel(WATER, &mut |l| out += u64::from(l[0] > 0.0));
            println!(
                "  out of the pond after {} s: {:.2} m3",
                tick / 20,
                out as f64 / VPM.powi(3)
            );
        }
        if tick % 20 == 0 {
            if tick <= 200 || tick % 200 == 0 {
                println!(
                    "{:6} {:7} {:8} {:7.2} {:9.2} {:11.3} {:11.3} {:8.2}",
                    tick / 20,
                    second.peak,
                    second.changed / 20,
                    ms(second.sim) / 20.0,
                    ms(second.write) / 20.0,
                    (second.voxels * 2 + second.bricks * 8) as f64 / 1e6,
                    second.snapshot as f64 / 1e6,
                    front
                );
            }
            second = Sum::default();
        }
        if w.asleep() {
            slept = Some(tick);
            break;
        }
    }
    let seconds = f64::from(all.ticks) / 20.0;
    let (water, sand) = w.grid.volume();
    let (err, rel) = w.error();
    println!(
        "ticks {} ({seconds:.1} s); asleep at {:?}; last tick with over 100 active: {over}",
        all.ticks, slept
    );
    println!(
        "peak active {} mean {}",
        all.peak,
        all.active / u64::from(all.ticks)
    );
    println!(
        "sim ms/tick mean {:.3} worst {:.3}; serial {:.1}% (merge {:.1}%); moves between bricks {}",
        ms(all.sim) / f64::from(all.ticks),
        ms(all.worst),
        100.0 * ms(all.serial) / ms(all.sim),
        100.0 * ms(all.merge) / ms(all.sim),
        all.deferred
    );
    println!(
        "write-back ms/tick mean {:.3} worst {:.3}; load ms total {:.0}; sim bricks at end {}",
        ms(all.write) / f64::from(all.ticks),
        ms(all.worst_write),
        ms(all.load),
        w.grid.bricks.len()
    );
    println!(
        "bytes/s: delta {:.0} (2 B a Voxel + 8 B a brick), whole bricks {:.0}; total delta {:.2} MB",
        (all.voxels * 2 + all.bricks * 8) as f64 / seconds,
        all.snapshot as f64 / seconds,
        (all.voxels * 2 + all.bricks * 8) as f64 / 1e6
    );
    let diverged: u64 = w
        .diverged
        .iter()
        .map(|c| w.store.brick(*c).map_or(0, |b| b.encode().len() as u64))
        .sum();
    println!(
        "Save: {} store bricks changed, {:.2} MB as snapshots",
        w.diverged.len(),
        diverged as f64 / 1e6
    );
    let shown = w.store_voxels(WATER);
    println!(
        "water: loaded {} units ({} Voxels in the source), held {water}, drained {}, added {}; error {err} units ({rel:.1e})",
        w.loaded_units, w.loaded_voxels, w.drained, w.added
    );
    println!(
        "water Voxels in the store {shown} vs held volume {:.0} ({:+.1}%); sand cells {sand0} -> {sand}; sand Voxels in store {} (source {})",
        water as f64 / 1000.0,
        100.0 * (shown as f64 - water as f64 / 1000.0) / (water as f64 / 1000.0).max(1.0),
        w.store_voxels(LOOSE),
        w.loaded_sand_voxels
    );
    println!(
        "memory: {} bytes a sim brick as built, {} packed; store {:.1} MB",
        w.grid.bytes_per_brick().0,
        w.grid.bytes_per_brick().1,
        w.store.memory_bytes().total() as f64 / 1e6
    );
    // Area of water seen from above, in 5 cm columns.
    let mut columns = std::collections::HashSet::new();
    let mut depth = 0u64;
    w.each_voxel(WATER, &mut |l| {
        columns.insert(((l[0] * VPM).floor() as i64, (l[1] * VPM).floor() as i64));
        depth += 1;
    });
    println!(
        "water area {:.0} m2, mean depth of wet columns {:.1} Voxels",
        columns.len() as f64 / (VPM * VPM),
        depth as f64 / columns.len().max(1) as f64
    );
    if name == "breach" && std::env::var_os("FLUIDS_PROFILE").is_some() {
        let spot = planet.spawn();
        let _ = spot;
        let frame = frame_at(&planet, -360.0, -300.0, [-0.149, -0.032], None);
        let mut cache = Default::default();
        for x in (-2..=32).step_by(2) {
            let p = frame.global([f64::from(x), 0.0, 0.0]);
            let (g, _) = planet.ground_and_water_cached(p, &mut cache);
            let r = frame.local(norm(p).map(|c| (c * (planet.sea_radius() + g)) as i32));
            println!(
                "channel x {x} m: ground {:.2} m, cut floor {:.2} m",
                r[2],
                -1.5 - 0.02 * f64::from(x.max(0))
            );
        }
    }
    if name == "breach" && std::env::var_os("FLUIDS_PROFILE").is_some() {
        // Water in the channel, by metre along it: Voxels, lowest and highest.
        let mut by = std::collections::BTreeMap::new();
        w.each_voxel(WATER, &mut |l| {
            if l[0] > 0.0 {
                let e = by.entry(l[0].floor() as i64).or_insert((
                    0u64,
                    f64::MAX,
                    f64::MIN,
                    f64::MAX,
                    f64::MIN,
                ));
                e.0 += 1;
                e.1 = e.1.min(l[2]);
                e.2 = e.2.max(l[2]);
                e.3 = e.3.min(l[1]);
                e.4 = e.4.max(l[1]);
            }
        });
        for (x, e) in by {
            println!(
                "x {x}: {} Voxels, h {:.2}..{:.2}, y {:.2}..{:.2}",
                e.0, e.1, e.2, e.3, e.4
            );
        }
    }
    if name == "sand" {
        pile(&w);
    }
}

/// The shape of a sand pile about the axis: how high it stands and how far it reaches.
fn pile(w: &World) {
    // From the cells, so that crumbs left in cells that are not sand do not count.
    let all = w.sand_cells();
    let mut radii: Vec<f64> = all.iter().map(|l| l[0].hypot(l[1])).collect();
    radii.sort_by(f64::total_cmp);
    let r99 = radii[radii.len() * 99 / 100];
    // Top height by radius, averaged round the circle.
    let mut top = std::collections::BTreeMap::new();
    for l in &all {
        let key = ((l[0] / 0.1).floor() as i64, (l[1] / 0.1).floor() as i64);
        let e = top.entry(key).or_insert(f64::MIN);
        *e = l[2].max(*e);
    }
    let mut ring = vec![(0.0, 0u32); 40];
    for (k, h) in &top {
        let r = ((k.0 as f64 + 0.5) * 0.1).hypot((k.1 as f64 + 0.5) * 0.1);
        let b = (r / 0.25) as usize;
        if b < ring.len() {
            ring[b].0 += h;
            ring[b].1 += 1;
        }
    }
    let profile: Vec<String> = ring
        .iter()
        .take_while(|r| r.1 > 0)
        .enumerate()
        .map(|(i, r)| format!("{:.2}:{:.2}", (i as f64 + 0.5) * 0.25, r.0 / f64::from(r.1)))
        .collect();
    println!(
        "pile: 99% of sand within {r99:.2} m; mean top height by radius (m:m) {}",
        profile.join(" ")
    );
}

/// A closed box: floor at height 0, walls at `half_x`, `half_y`.
fn boxed(half_x: f64, half_y: f64, x: f64, y: f64, h: f64) -> bool {
    h < 0.0 || x.abs() > half_x || y.abs() > half_y
}

fn run_to_sleep(w: &mut World, limit: u32) -> (u32, bool, u64) {
    let mut peak = 0;
    let trace = std::env::var_os("FLUIDS_TRACE").is_some();
    for tick in 1..=limit {
        let t = w.tick();
        peak = peak.max(t.sim.active);
        if trace && tick % 400 == 0 {
            println!(
                "  trace {:.0} s: active {} changed {} surface {:?}",
                f64::from(tick) / 20.0,
                t.sim.active,
                t.sim.changed,
                surface(w, 1.6, 0.8)
            );
        }
        if w.asleep() {
            return (tick, true, peak);
        }
    }
    (limit, false, peak)
}

/// The highest water Voxel in each 10 cm column, away from the walls.
fn surface(w: &World, half_x: f64, half_y: f64) -> (f64, f64, f64) {
    let mut top = std::collections::BTreeMap::new();
    w.each_voxel(WATER, &mut |l| {
        if l[0].abs() < half_x - 0.15 && l[1].abs() < half_y - 0.15 {
            let key = ((l[0] / 0.1).floor() as i64, (l[1] / 0.1).floor() as i64);
            let e = top.entry(key).or_insert(f64::MIN);
            *e = l[2].max(*e);
        }
    });
    if std::env::var_os("FLUIDS_SURFACE").is_some() {
        // The mean top by tenths of the box along x and along y.
        for axis in 0..2 {
            let half = [half_x, half_y][axis];
            let mut strip = [(0.0, 0u32); 10];
            for (k, h) in &top {
                let at = [k.0, k.1][axis] as f64 * 0.1 + 0.05;
                let b = (((at + half) / (2.0 * half) * 10.0) as usize).min(9);
                strip[b].0 += h;
                strip[b].1 += 1;
            }
            let line: Vec<String> = strip
                .iter()
                .map(|s| format!("{:.2}", s.0 / f64::from(s.1)))
                .collect();
            println!("  surface along {}: {}", ["x", "y"][axis], line.join(" "));
        }
        let mut counts = std::collections::BTreeMap::new();
        for h in top.values() {
            *counts.entry((h * 20.0).floor() as i64 * 5).or_insert(0) += 1;
        }
        println!("  column tops, cm:columns {counts:?}");
    }
    let v: Vec<f64> = top.values().copied().collect();
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    let sd = (v.iter().map(|h| (h - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
    let mut s = v.clone();
    s.sort_by(f64::total_cmp);
    let range = s[s.len() - 1 - s.len() / 100] - s[s.len() / 100];
    (mean, sd, range)
}

/// Correctness tests with known answers, and what the coarse grids lose.
pub fn check(opts: &Opts) {
    for (name, up) in [("aligned", ALIGNED), ("tilted", TILTED)] {
        // A block of water in one half of a closed box settles level.
        let rule: Rule = Box::new(|[x, y, h], _| {
            if boxed(1.6, 0.8, x, y, h) {
                Some(SOLID)
            } else {
                (x < 0.0 && h < 1.0).then_some(WATER)
            }
        });
        let mut w = made(opts, up, [[-2.2, -1.4, -0.6], [2.2, 1.4, 2.0]], rule);
        w.load_box([-2.0, -1.2, -0.4], [2.0, 1.2, 1.4]);
        w.grid.wake_all();
        let (ticks, slept, _) = run_to_sleep(&mut w, opts.steps);
        let (mean, sd, range) = surface(&w, 1.6, 0.8);
        let (err, rel) = w.error();
        println!(
            "box {name}: asleep {slept} after {:.1} s; surface mean {mean:.3} m sd {:.1} mm, 1-99% range {:.1} mm; error {err} units ({rel:.0e}); conversion {:+.2}%; store vs held {:+.2}%",
            f64::from(ticks) / 20.0,
            sd * 1e3,
            range * 1e3,
            100.0 * (w.loaded_units as f64 / (w.loaded_voxels as f64 * 1000.0) - 1.0),
            100.0 * (w.store_voxels(WATER) as f64 / (w.grid.volume().0 as f64 / 1000.0) - 1.0),
        );
        // A sand column stops at a slope.
        let rule: Rule = Box::new(|[x, y, h], _| {
            if h < 0.0 {
                Some(SOLID)
            } else {
                (x.hypot(y) < 0.5 && h < 2.0).then_some(LOOSE)
            }
        });
        let mut w = made(opts, up, [[-5.0, -5.0, -0.8], [5.0, 5.0, 3.0]], rule);
        w.load_box([-0.8, -0.8, -0.4], [0.8, 0.8, 2.2]);
        let before = w.store_voxels(LOOSE);
        w.grid.wake_all();
        let (ticks, slept, _) = run_to_sleep(&mut w, opts.steps);
        println!(
            "sand {name}: asleep {slept} after {:.1} s; Voxels {before} -> {}; conversion {:+.1}%",
            f64::from(ticks) / 20.0,
            w.store_voxels(LOOSE),
            100.0
                * (w.grid.volume().1 as f64 * f64::from(w.grid.full_cap() / 1000) / before as f64
                    - 1.0),
        );
        // Loose Voxels the store still holds outside any sand cell: left hanging.
        println!(
            "  Voxels in no sand cell: {}",
            w.store_voxels(LOOSE) as i64
                - w.grid.volume().1 as i64 * i64::from(w.grid.full_cap() / 1000)
        );
        pile(&w);
        slopes(&w);
    }
    gaps(opts);
}

/// The pile's slope in eight directions, from its top to its foot.
fn slopes(w: &World) {
    let all = w.sand_cells();
    let foot = 0.075 + f64::from(w.grid.cfg.n) * 0.025;
    let apex = all.iter().map(|l| l[2]).fold(0.0, f64::max);
    let angles: Vec<String> = (0..8)
        .map(|k| {
            let a = f64::from(k) * std::f64::consts::FRAC_PI_4;
            let reach = all
                .iter()
                .filter(|l| l[2] < foot && (l[1] * a.cos() - l[0] * a.sin()).abs() < 0.1)
                .map(|l| l[0] * a.cos() + l[1] * a.sin())
                .fold(0.0, f64::max);
            format!("{:.0}", (apex / reach).atan().to_degrees())
        })
        .collect();
    println!(
        "pile: apex {apex:.2} m; slope from apex to foot in 8 directions (degrees): {}",
        angles.join(" ")
    );
}

/// The narrowest slit water passes, and the thinnest wall that holds it.
fn gaps(opts: &Opts) {
    let passes = |rule: Rule| {
        let mut w = made(opts, ALIGNED, [[-1.6, -0.8, -0.4], [1.6, 0.8, 1.2]], rule);
        w.load_box([-1.4, -0.6, -0.4], [1.4, 0.6, 1.0]);
        w.grid.wake_all();
        for _ in 0..600 {
            w.tick();
            if w.asleep() {
                break;
            }
        }
        let mut through = 0u64;
        w.each_voxel(WATER, &mut |l| through += u64::from(l[0] > 0.4));
        through > 100
    };
    // The wall is at Voxels 0.. in x; the slit at Voxels `at`.. in y. `n` offsets cover every
    // alignment of both against the cells.
    let n = opts.n;
    for width in 1..=8 {
        let ok = (0..n)
            .filter(|&at| {
                passes(Box::new(move |[x, y, h], _| {
                    let (vx, vy) = ((x * VPM).floor() as i32, (y * VPM).floor() as i32);
                    let wall = (0..8).contains(&vx) && !(at..at + width).contains(&vy);
                    if boxed(1.2, 0.4, x, y, h) || wall {
                        Some(SOLID)
                    } else {
                        (vx < 0 && h < 0.6).then_some(WATER)
                    }
                }))
            })
            .count();
        println!(
            "slit {} cm wide: water passes at {ok} of {n} alignments",
            width * 5
        );
    }
    for thick in 1..=4 {
        let leaks = (0..n)
            .filter(|&at| {
                passes(Box::new(move |[x, y, h], _| {
                    let vx = (x * VPM).floor() as i32;
                    if boxed(1.2, 0.4, x, y, h) || (at..at + thick).contains(&vx) {
                        Some(SOLID)
                    } else {
                        (vx < at && h < 0.6).then_some(WATER)
                    }
                }))
            })
            .count();
        println!(
            "wall {} cm thick: water leaks through at {leaks} of {n} alignments",
            thick * 5
        );
    }
}

/// How fast water moves: a dam break down a flat channel, and a block falling 5 m.
pub fn speed(what: &str, opts: &Opts) {
    match what {
        "dam" => {
            let rule: Rule = Box::new(|[x, y, h], _| {
                if h < 0.0 || y.abs() > 0.5 || x < -4.0 {
                    Some(SOLID)
                } else {
                    (x < 0.0 && h < 1.5).then_some(WATER)
                }
            });
            let mut w = made(opts, ALIGNED, [[-4.4, -0.8, -0.4], [16.0, 0.8, 2.0]], rule);
            w.load_box([-4.2, -0.6, -0.4], [0.4, 0.6, 1.6]);
            w.grid.wake_all();
            let mut sum = Sum::default();
            let mut marks = vec![2.0, 4.0, 8.0, 12.0];
            let mut out = String::new();
            let mut front: f64 = 0.0;
            for tick in 1..=600 {
                let t = w.tick();
                sum.add(&t);
                front = front.max(t.front_x);
                while marks.first().is_some_and(|&m| front >= m) {
                    let m: f64 = marks.remove(0);
                    out += &format!(
                        " {m} m at {:.2} s ({:.2} m/s);",
                        f64::from(tick) / 20.0,
                        m / (f64::from(tick) / 20.0)
                    );
                }
            }
            println!(
                "dam n {} sub {} reach {}: front{out} farthest {front:.2} m in 30 s; sim {:.2} ms/tick, peak active {}",
                opts.n,
                opts.substeps,
                opts.reach,
                ms(sum.sim) / f64::from(sum.ticks),
                sum.peak
            );
        }
        "fall" => {
            let rule: Rule = Box::new(|[x, y, h], _| {
                if h < 0.0 {
                    Some(SOLID)
                } else {
                    (x.abs() < 0.25 && y.abs() < 0.25 && (5.0..5.5).contains(&h)).then_some(WATER)
                }
            });
            for (name, up) in [("aligned", ALIGNED), ("tilted", TILTED)] {
                let rule: Rule = Box::new({
                    let r = &rule;
                    let _ = r;
                    |[x, y, h], _| {
                        if h < 0.0 {
                            Some(SOLID)
                        } else {
                            (x.abs() < 0.25 && y.abs() < 0.25 && (5.0..5.5).contains(&h))
                                .then_some(WATER)
                        }
                    }
                });
                let mut w = made(opts, up, [[-6.0, -6.0, -0.8], [6.0, 6.0, 6.0]], rule);
                w.load_box([-0.5, -0.5, 4.8], [0.5, 0.5, 5.7]);
                w.grid.wake_all();
                let mut landed = None;
                let mut sum = Sum::default();
                for tick in 1..=400 {
                    let t = w.tick();
                    sum.add(&t);
                    if t.low_h < 0.3 && landed.is_none() {
                        landed = Some(f64::from(tick) / 20.0);
                    }
                }
                println!(
                    "fall {name} n {} sub {} reach {}: 5 m in {:?} s (real 1.01 s); sim {:.2} ms/tick",
                    opts.n,
                    opts.substeps,
                    opts.reach,
                    landed,
                    ms(sum.sim) / f64::from(sum.ticks)
                );
            }
        }
        _ => panic!("speed dam|fall"),
    }
}

/// A made-up box that holds about 2 million active Voxels.
fn big<'a>(what: &str, opts: &Opts) -> World<'a> {
    // 10 x 10 m, and 5 m of random water Voxels (rain) or 2.5 m of full water (calm).
    let rain = what == "rain";
    let rule: Rule = Box::new(move |[x, y, h], _| {
        if boxed(5.0, 5.0, x, y, h) {
            return Some(SOLID);
        }
        let v = [x, y, h].map(|c| (c * 1000.0).floor() as i64 as u64);
        let mix = v.iter().fold(0x9e37_79b9u64, |m, &c| {
            (m ^ c).wrapping_mul(0x2545_f491_4f6c_dd1d)
        });
        let wet = if rain {
            (0.5..5.5).contains(&h) && mix >> 60 < 8
        } else {
            h < 2.5
        };
        wet.then_some(WATER)
    });
    let mut w = made(opts, TILTED, [[-5.6, -5.6, -0.6], [5.6, 5.6, 6.4]], rule);
    w.load_box([-5.4, -5.4, -0.4], [5.4, 5.4, if rain { 5.8 } else { 2.8 }]);
    w.grid.wake_all();
    w
}

fn middle(mut v: Vec<f64>) -> String {
    v.sort_by(f64::total_cmp);
    format!("{:.2} ({:.2}-{:.2})", v[v.len() / 2], v[0], v[v.len() - 1])
}

fn load_now() -> String {
    std::fs::read_to_string("/proc/loadavg").map_or(String::new(), |s| {
        s.split(' ').next().unwrap_or("").to_string()
    })
}

/// Timings, three times over. `rain` and `calm` are about 2 million active Voxels; `breach` is
/// the ticks 1 to 200 of that scene.
pub fn bench(what: &str, opts: &Opts) {
    let planet = (what == "breach").then(planet);
    let mut rows: [Vec<f64>; 7] = Default::default();
    let mut active_mean = 0;
    let mut bricks_mean = 0;
    let mut memory = 0.0;
    for _ in 0..3 {
        let mut w = match &planet {
            Some(p) => scene_world("breach", p, opts),
            None => big(what, opts),
        };
        let ticks = match what {
            "rain" => 10,
            "calm" => 1,
            _ => 200,
        };
        let mut sum = Sum::default();
        let load_before = load_now();
        // The first tick grows the queues and the caches are cold: leave it out of the rain.
        if what == "rain" {
            w.tick();
        }
        for _ in 0..ticks {
            let t = w.tick();
            sum.add(&t);
        }
        let n = f64::from(sum.ticks);
        active_mean = sum.active / u64::from(sum.ticks);
        bricks_mean = sum.active_bricks / u64::from(sum.ticks);
        rows[0].push(ms(sum.sim) / n);
        rows[1].push(sum.active as f64 / ms(sum.sim));
        rows[2].push(100.0 * ms(sum.merge) / ms(sum.sim));
        rows[3].push(100.0 * ms(sum.serial) / ms(sum.sim));
        rows[4].push(ms(sum.write) / n);
        rows[5].push(sum.changed as f64 / n);
        rows[6].push(load_before.parse().unwrap_or(0.0));
        let (built, _) = w.grid.bytes_per_brick();
        memory = (w.grid.bricks.len() * built) as f64 / (sum.peak as f64);
    }
    let [sim, rate, merge, serial, write, changed, load] = rows;
    println!(
        "{what} n {} sub {} threads {} {}: active {active_mean} in {bricks_mean} bricks; sim ms/tick {}; active/ms {}; merge % {}; serial % {}; write-back ms {}; changed cells/tick {}; bytes/active cell (as built, all held bricks) {memory:.0}; host load {}",
        opts.n,
        opts.substeps,
        opts.threads,
        if opts.merge { "merge" } else { "colour" },
        middle(sim),
        middle(rate),
        middle(merge),
        middle(serial),
        middle(write),
        middle(changed),
        middle(load),
    );
    let _ = (Instant::now(), VoxelCoord([0; 3]));
}

/// The state after 100 ticks of a scene.
pub fn hash(name: &str, opts: &Opts) {
    let planet = planet();
    let mut w = scene_world(name, &planet, opts);
    for _ in 0..100 {
        w.tick();
    }
    let (grid, store) = w.hash();
    println!(
        "hash {name} n {} threads {} {}: grid {grid:016x} store {store:016x}",
        opts.n,
        opts.threads,
        if opts.merge { "merge" } else { "colour" }
    );
}
