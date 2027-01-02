//! The places the two methods are run in. The made-up frames and the breach are those of
//! `fluids_172/scenes.rs`.

use crate::world::{Frame, Hold, SOLID, Tick, WATER, World};
use crate::{Method, Opts, planet};
use brick_store::{Brick, BrickCoord, Material, VOXELS_PER_METRE as VPM};
use planet_gen::planet::{Planet, tangents};
use std::time::Duration;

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
pub const TILTED: [f64; 3] = [0.723, 0.668, 0.178];
pub const ALIGNED: [f64; 3] = [0.0, 0.0, 1.0];
const BOTH_UPS: [(&str, [f64; 3]); 2] = [("level", ALIGNED), ("tilted", TILTED)];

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
pub fn made<'a>(opts: &Opts, up: [f64; 3], domain: [[f64; 3]; 2], rule: Rule) -> World<'a> {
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
    World::new(opts.grid(frame.up), frame, domain, source)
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
    World::new(opts.grid(frame.up), frame, domain, source)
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

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn m3(units: u64) -> f64 {
    units as f64 / 1000.0 / VPM.powi(3)
}

#[derive(Default)]
struct Sum {
    ticks: u32,
    peak: u64,
    active: u64,
    sim: Duration,
    worst: Duration,
    serial: Duration,
    write: Duration,
    worst_write: Duration,
    load: Duration,
    bytes: u64,
}

impl Sum {
    fn add(&mut self, t: &Tick) {
        self.ticks += 1;
        self.peak = self.peak.max(t.sim.active);
        self.active += t.sim.active;
        self.sim += t.sim.total;
        self.worst = self.worst.max(t.sim.total);
        self.serial += t.sim.serial;
        self.write += t.write;
        self.worst_write = self.worst_write.max(t.write);
        self.load += t.load;
        self.bytes += t.bytes.delta();
    }

    fn per_tick(&self, d: Duration) -> f64 {
        ms(d) / f64::from(self.ticks.max(1))
    }

    fn line(&self) -> String {
        format!(
            "active peak {} mean {}; sim ms/tick {:.2} (worst {:.2}); write-back ms/tick {:.2} (worst {:.2}); {:.0} bytes/s as changes",
            self.peak,
            self.active / u64::from(self.ticks.max(1)),
            self.per_tick(self.sim),
            ms(self.worst),
            self.per_tick(self.write),
            ms(self.worst_write),
            self.bytes as f64 / (f64::from(self.ticks.max(1)) / 20.0)
        )
    }
}

fn balance(w: &World) -> String {
    // A cell with less than half a Voxel of water writes no Voxel.
    let thin: u64 = w
        .cells_where(|_| true)
        .iter()
        .filter(|c| c.2 < 500)
        .map(|c| c.2 as u64)
        .sum();
    format!(
        "lost {} units; hidden above capacity {:.3} m3; too thin to show {:.3} m3; Voxels no cell can hold {} of {}",
        w.error(),
        m3(w.grid.hidden()),
        m3(thin),
        w.unheld(),
        w.loaded_voxels
    )
}

// ---------------------------------------------------------------------------------------------
// The breach: a pond 10 x 16 m and 1.5 m deep dug into a 0.15 slope, then a 2 m cut.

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

fn in_pond([x, y, _]: [f64; 3]) -> bool {
    (-11.0..0.0).contains(&x) && y.abs() < 9.0
}

/// Water over a broad-crested weir (1.7 b H^1.5) out of a pond of 160 m2, 1.3 m above the cut:
/// how much is out after `t` seconds, and when `out` m3 are.
const HEAD: f64 = 1.3;
const AREA: f64 = 160.0;
const WEIR: f64 = 0.5 * 1.7 * 2.0 / AREA;

fn weir_out(t: f64) -> f64 {
    AREA * (HEAD - (HEAD.powf(-0.5) + WEIR * t).powi(-2))
}

fn weir_time(out: f64) -> f64 {
    ((HEAD - out / AREA).powf(-0.5) - HEAD.powf(-0.5)) / WEIR
}

pub fn pond(opts: &Opts) {
    let planet = planet();
    let mut w = breach(&planet, opts);
    dig(&mut w);
    let start = w.units_where(in_pond);
    // What stands above the floor of the cut.
    let drainable = HEAD * AREA;
    println!(
        "pond {}: {:.0} m3 in the pond, {drainable:.0} m3 above the cut; weir: 90% of that out after {:.0} s",
        opts.name(),
        m3(start),
        weir_time(0.9 * drainable)
    );
    let mut all = Sum::default();
    let mut ten = Sum::default();
    let (mut two, mut nine, mut most) = (None, None, None);
    let mut front: f64 = 0.0;
    for tick in 1..=opts.steps.unwrap_or(4800) {
        let t = w.tick();
        all.add(&t);
        if tick <= 200 {
            ten.add(&t);
        }
        front = front.max(t.front_x);
        let now = f64::from(tick) / 20.0;
        if front >= 2.0 && two.is_none() {
            two = Some(now);
            println!("  front 2 m after {now:.2} s");
        }
        if front >= 9.0 && nine.is_none() {
            nine = Some(now);
            println!("  front 9 m after {now:.2} s");
        }
        if tick % 200 == 0 {
            println!(
                "  at {now:.0} s: active {}, sim {:.1} ms, hidden {:.2} m3",
                t.sim.active,
                ms(t.sim.total),
                m3(w.grid.hidden())
            );
        }
        if tick % 20 == 0 {
            let out = m3(start.saturating_sub(w.units_where(in_pond)));
            if [200, 600, 1200, 2400].contains(&tick) {
                println!(
                    "  out after {now:.0} s: {out:.1} m3 (weir {:.0} m3)",
                    weir_out(now)
                );
            }
            if out >= 0.9 * drainable && most.is_none() {
                most = Some(now);
            }
        }
        if (most.is_some() && tick >= 2400) || w.grid.asleep() {
            println!(
                "  stopped at {now:.0} s, asleep {}; out {:.1} m3",
                w.grid.asleep(),
                m3(start.saturating_sub(w.units_where(in_pond)))
            );
            break;
        }
    }
    println!("  front 2 m after {two:?} s, 9 m after {nine:?} s; 90% out after {most:?} s");
    println!("  first 10 s: {}", ten.line());
    println!("  whole run: {}", all.line());
    println!("  {}", balance(&w));
    println!(
        "  memory: {} bytes a brick as built, {} bricks",
        w.grid.bytes_per_brick(),
        w.grid.brick_count()
    );
}

// ---------------------------------------------------------------------------------------------
// Speed of water: a dam break, a fall, a U-pipe.

pub fn dam(opts: &Opts) {
    for (name, up) in BOTH_UPS {
        let rule: Rule = Box::new(|[x, y, h], _| {
            if h < 0.0 || y.abs() > 0.5 || x < -4.0 {
                Some(SOLID)
            } else {
                (x < 0.0 && h < 1.5).then_some(WATER)
            }
        });
        let mut w = made(opts, up, [[-4.4, -0.8, -0.4], [16.0, 0.8, 2.0]], rule);
        w.load_box([-4.2, -0.6, -0.4], [0.4, 0.6, 1.6]);
        w.grid.wake_all();
        let mut sum = Sum::default();
        let mut marks = vec![2.0, 4.0, 8.0, 12.0];
        let mut out = String::new();
        let mut front: f64 = 0.0;
        let mut last = 0;
        for tick in 1..=opts.steps.unwrap_or(600) {
            let t = w.tick();
            last = t.sim.active;
            sum.add(&t);
            front = front.max(t.front_x);
            while marks.first().is_some_and(|&m| front >= m) {
                let m: f64 = marks.remove(0);
                out += &format!(" {m} m at {:.2} s;", f64::from(tick) / 20.0);
            }
        }
        println!(
            "dam {name} {}: front{out} farthest {front:.2} m; awake at the end {last}; {}; {}",
            opts.name(),
            sum.line(),
            balance(&w)
        );
    }
}

pub fn fall(opts: &Opts) {
    for (name, up) in BOTH_UPS {
        let rule: Rule = Box::new(|[x, y, h], _| {
            if h < 0.0 {
                Some(SOLID)
            } else {
                (x.abs() < 0.25 && y.abs() < 0.25 && (5.0..5.5).contains(&h)).then_some(WATER)
            }
        });
        let mut w = made(opts, up, [[-6.0, -6.0, -0.8], [6.0, 6.0, 6.0]], rule);
        w.load_box([-0.5, -0.5, 4.8], [0.5, 0.5, 5.7]);
        w.grid.wake_all();
        let mut landed = None;
        let mut sum = Sum::default();
        for tick in 1..=opts.steps.unwrap_or(200) {
            let t = w.tick();
            sum.add(&t);
            if t.low_h < 0.3 && landed.is_none() {
                landed = Some(f64::from(tick) / 20.0);
            }
        }
        println!(
            "fall {name} {}: 5 m in {landed:?} s (real 1.01 s); {}; {}",
            opts.name(),
            sum.line(),
            balance(&w)
        );
    }
}

/// Two arms 0.4 m wide joined under a wall by a gap 0.2 m high. Water starts in the left arm to
/// 1.4 m; level is 0.8 m in both.
pub fn u_pipe<'a>(opts: &Opts, up: [f64; 3]) -> World<'a> {
    let rule: Rule = Box::new(|[x, y, h], _| {
        let wall = x.abs() < 0.2 && h >= 0.2;
        if h < 0.0 || x.abs() > 0.6 || y.abs() > 0.2 || wall {
            Some(SOLID)
        } else {
            (h < 0.2 || (x < 0.0 && h < 1.4)).then_some(WATER)
        }
    });
    let mut w = made(opts, up, [[-1.2, -0.8, -0.6], [1.2, 0.8, 2.4]], rule);
    w.load_box([-0.7, -0.3, -0.1], [0.7, 0.3, 1.8]);
    w.grid.wake_all();
    w
}

/// The height of the water in each arm, from its volume over the arm's 0.16 m2 floor.
pub fn arms(w: &World) -> (f64, f64) {
    let arm = |left: bool| {
        m3(w.units_where(|[x, _, h]| h >= 0.2 && (x < 0.0) == left)) / (0.4 * 0.4) + 0.2
    };
    (arm(true), arm(false))
}

pub fn upipe(opts: &Opts) {
    for (name, up) in BOTH_UPS {
        let mut w = u_pipe(opts, up);
        let (mut halfway, mut level, mut slept) = (None, None, None);
        let (a0, _) = arms(&w);
        let mut sum = Sum::default();
        let mut peak: f64 = 0.0;
        for tick in 1..=opts.steps.unwrap_or(1200) {
            let t = w.tick();
            sum.add(&t);
            let (a, b) = arms(&w);
            peak = peak.max(b);
            let now = f64::from(tick) / 20.0;
            if b > 0.5 && halfway.is_none() {
                halfway = Some(now);
            }
            if (a - b).abs() < 0.05 {
                level.get_or_insert(now);
            } else {
                level = None;
            }
            if w.grid.asleep() {
                slept = Some(now);
                break;
            }
        }
        let (a, b) = arms(&w);
        println!(
            "upipe {name} {}: left starts {a0:.2} m; right passes 0.5 m after {halfway:?} s, highest {peak:.2} m; within 5 cm for good after {level:?} s; ends {a:.2} m and {b:.2} m; asleep {slept:?} s; {}",
            opts.name(),
            balance(&w)
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Does it come to rest?

/// A closed box: floor at height 0, walls at `half_x`, `half_y`.
fn boxed(half_x: f64, half_y: f64, x: f64, y: f64, h: f64) -> bool {
    h < 0.0 || x.abs() > half_x || y.abs() > half_y
}

/// The highest water Voxel in each 10 cm column, away from the walls: mean, sd and 1-99% range.
fn surface(w: &World, half_x: f64, half_y: f64) -> (f64, f64, f64) {
    let mut top = std::collections::BTreeMap::new();
    w.each_water(&mut |l| {
        if l[0].abs() < half_x - 0.15 && l[1].abs() < half_y - 0.15 {
            let key = ((l[0] / 0.1).floor() as i64, (l[1] / 0.1).floor() as i64);
            let e = top.entry(key).or_insert(f64::MIN);
            *e = l[2].max(*e);
        }
    });
    let v: Vec<f64> = top.values().copied().collect();
    if v.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    let sd = (v.iter().map(|h| (h - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
    let mut s = v.clone();
    s.sort_by(f64::total_cmp);
    (mean, sd, s[s.len() - 1 - s.len() / 100] - s[s.len() / 100])
}

/// Half of a 3.2 x 1.6 m box full of water to 1 m.
pub fn half_box<'a>(opts: &Opts, up: [f64; 3]) -> World<'a> {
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
    w
}

pub fn rest(opts: &Opts) {
    for (name, up) in BOTH_UPS {
        let mut w = half_box(opts, up);
        let mut sum = Sum::default();
        let mut slept = None;
        // The last time more than a tenth of the cells at the start were awake.
        let mut busy = 0.0;
        let mut first = 0;
        for tick in 1..=opts.steps.unwrap_or(6000) {
            let t = w.tick();
            sum.add(&t);
            first = first.max(if tick <= 20 { t.sim.active } else { 0 });
            if t.sim.active * 10 > first {
                busy = f64::from(tick) / 20.0;
            }
            if tick % 200 == 0 && std::env::var_os("FLUIDS_TRACE").is_some() {
                println!(
                    "  {} s: active {} surface {:?}",
                    tick / 20,
                    t.sim.active,
                    surface(&w, 1.6, 0.8)
                );
            }
            if w.grid.asleep() {
                slept = Some(f64::from(tick) / 20.0);
                break;
            }
        }
        let (mean, sd, range) = surface(&w, 1.6, 0.8);
        println!(
            "box {name} {}: asleep {slept:?} s (over a tenth awake until {busy:.1} s); surface mean {mean:.3} m sd {:.1} mm, 1-99% range {:.0} mm; {}; {}",
            opts.name(),
            sd * 1e3,
            range * 1e3,
            sum.line(),
            balance(&w)
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Thin walls and narrow slits.

#[derive(Clone, Copy, PartialEq)]
pub enum Wall {
    /// Along the grid's axes.
    Straight,
    /// 45 degrees to the grid's x and y.
    Diagonal,
    /// Straight in a frame that is tilted to the grid.
    Tilted,
}

/// Water on one side of a wall `thick` Voxels thick, starting `at` Voxels along, with a slit of
/// `slit` Voxels at `slit_at` in it. Returns the water Voxels that got to the far side, and the
/// Voxels no cell could hold.
pub fn through(
    opts: &Opts,
    kind: Wall,
    at: f64,
    thick: i32,
    slit: i32,
    slit_at: i32,
) -> (u64, u64) {
    let across = move |x: f64, y: f64| {
        let d = match kind {
            Wall::Diagonal => (x + y) * std::f64::consts::FRAC_1_SQRT_2,
            _ => x,
        };
        d * VPM - at
    };
    let half_y = if kind == Wall::Diagonal { 0.6 } else { 0.4 };
    let rule: Rule = Box::new(move |[x, y, h], _| {
        let d = across(x, y);
        let along = (y * VPM).floor() as i32;
        let gap = (slit_at..slit_at + slit).contains(&along);
        let wall = (0.0..f64::from(thick)).contains(&d) && !gap;
        if boxed(1.2, half_y, x, y, h) || wall {
            Some(SOLID)
        } else {
            (d < 0.0 && h < 0.6).then_some(WATER)
        }
    });
    let up = if kind == Wall::Tilted {
        TILTED
    } else {
        ALIGNED
    };
    let mut w = made(opts, up, [[-1.6, -1.0, -0.6], [1.6, 1.0, 1.4]], rule);
    w.load_box([-1.4, -0.8, -0.4], [1.4, 0.8, 1.0]);
    w.grid.wake_all();
    for _ in 0..opts.steps.unwrap_or(400) {
        w.tick();
        if w.grid.asleep() {
            break;
        }
    }
    let mut far = 0u64;
    w.each_water(&mut |[x, y, _]| far += u64::from(across(x, y) >= f64::from(thick) + 2.0));
    assert_eq!(w.error(), 0, "water lost");
    (far, w.unheld())
}

pub fn gaps(opts: &Opts) {
    let kinds = [
        (Wall::Straight, "straight", vec![0.0, 1.0]),
        (Wall::Diagonal, "diagonal", vec![0.0, 0.5, 1.0, 1.5]),
        (Wall::Tilted, "tilted", vec![0.0, 0.5, 1.0, 1.5]),
    ];
    println!("gaps {}", opts.name());
    for (kind, name, offsets) in &kinds {
        for thick in 1..=3 {
            let runs: Vec<(u64, u64)> = offsets
                .iter()
                .map(|&at| through(opts, *kind, at, thick, 0, 0))
                .collect();
            println!(
                "  {name} wall {} cm: leaks at {} of {} offsets; Voxels past it {:?}; not holdable {:?}",
                thick * 5,
                runs.iter().filter(|r| r.0 > 0).count(),
                runs.len(),
                runs.iter().map(|r| r.0).collect::<Vec<_>>(),
                runs.iter().map(|r| r.1).collect::<Vec<_>>()
            );
        }
        for slit in 1..=3 {
            let runs: Vec<(u64, u64)> = offsets
                .iter()
                .take(2)
                .flat_map(|&at| (0..2).map(move |slit_at| (at, slit_at)))
                .map(|(at, slit_at)| through(opts, *kind, at, 4, slit, slit_at))
                .collect();
            println!(
                "  {name} slit {} cm in a 20 cm wall: passes at {} of {} offsets; Voxels past it {:?}; not holdable {:?}",
                slit * 5,
                runs.iter().filter(|r| r.0 > 100).count(),
                runs.len(),
                runs.iter().map(|r| r.0).collect::<Vec<_>>(),
                runs.iter().map(|r| r.1).collect::<Vec<_>>()
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// A generated river, whose water surface is flat.

const FLOW: f64 = 0.5;

/// 30 m of river. With `set_flow` it carries a speed of 0.5 m/s, its upstream end is a spring and
/// its lower end a mouth. Without, the water is still and both ends are endless.
fn river<'a>(planet: &'a Planet, opts: &Opts, set_flow: bool) -> World<'a> {
    let (x, y) = (-140.0, 4320.0);
    // Downstream is the way the water's surface is lowest 15 m off.
    let mut best = (f64::MAX, [1.0, 0.0]);
    let mut cache = Default::default();
    for k in 0..72 {
        let a = f64::from(k) * std::f64::consts::TAU / 72.0;
        let d = [a.cos(), a.sin()];
        let f = frame_at(planet, x + d[0] * 15.0, y + d[1] * 15.0, d, None);
        let (g, w) = planet.ground_and_water_cached(f.origin, &mut cache);
        if w > g && w < best.0 {
            best = (w, d);
        }
    }
    let here = frame_at(planet, x, y, [1.0, 0.0], None);
    let (_, water) = planet.ground_and_water_cached(here.origin, &mut cache);
    let frame = frame_at(planet, x, y, best.1, Some(water / VPM));
    let mut w = placed(
        planet,
        opts,
        frame,
        [[-15.0, -14.0, -3.5], [15.0, 14.0, 1.5]],
        Box::new(|_, old| old),
    );
    w.load_box([-15.0, -14.0, -3.5], [15.0, 14.0, 1.0]);
    ends(&mut w, 14.2, set_flow);
    w
}

/// Holds the water at both ends of a river (past `at` metres up and down): with a set flow the
/// upper end is a spring and the lower a mouth, without both are endless.
fn ends(w: &mut World, at: f64, set_flow: bool) {
    let mut holds = Vec::new();
    for (end, hold) in [
        (false, if set_flow { Hold::Add } else { Hold::Both }),
        (true, if set_flow { Hold::Drain } else { Hold::Both }),
    ] {
        let mut cells = w.cells_where(|[x, _, _]| if end { x > at } else { x < -at });
        // An endless end holds only its full cells. The half-full cells of the surface follow the
        // ground's Voxel steps unevenly: held, they would pour into each other for ever.
        if !set_flow {
            cells.retain(|&(id, i, m)| m == w.grid.capacity(id, i));
        }
        holds.extend(cells.into_iter().map(|(id, i, m)| (id, i, m, hold)));
    }
    w.holds = holds;
    if set_flow {
        let ex = w.frame.ex;
        w.grid.set_flow(FLOW, ex);
    }
}

/// A small river with walls, 8 m long, 1 m wide and 0.6 m deep, on the tilted ground.
/// Used by the tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub fn channel<'a>(opts: &Opts, set_flow: bool) -> World<'a> {
    let rule: Rule = Box::new(|[x, y, h], _| {
        if x.abs() >= 4.0 || y.abs() >= 0.5 || h < -0.6 {
            Some(SOLID)
        } else {
            (h < 0.0).then_some(WATER)
        }
    });
    let mut w = made(opts, TILTED, [[-4.3, -0.8, -0.9], [4.3, 0.8, 1.0]], rule);
    w.load_box([-4.1, -0.6, -0.7], [4.1, 0.6, 0.8]);
    ends(&mut w, 3.6, set_flow);
    w
}

/// The mean water height of the wet 10 cm columns in a stretch of the river.
fn river_level(w: &World, from: f64, to: f64) -> (f64, usize) {
    let mut top = std::collections::BTreeMap::new();
    w.each_water(&mut |l| {
        if l[0] >= from && l[0] < to && l[1].abs() < 8.0 {
            let key = ((l[0] / 0.1).floor() as i64, (l[1] / 0.1).floor() as i64);
            let e = top.entry(key).or_insert(f64::MIN);
            *e = l[2].max(*e);
        }
    });
    let n = top.len();
    (top.values().sum::<f64>() / n.max(1) as f64, n)
}

pub fn dam_river(w: &mut World) {
    w.edit(&|[x, _, h], old| {
        if (0.0..0.2).contains(&x) && h < 0.8 {
            Some(old.filter(|&m| m != WATER).unwrap_or(SOLID))
        } else {
            old
        }
    });
}

fn breach_river(w: &mut World) {
    w.edit(&|[x, y, h], old| {
        if x.abs() < 1.0 && y > 0.0 && h > -1.0 - 0.02 * y {
            old.filter(|&m| m == WATER)
        } else {
            old
        }
    });
    w.sink = Some(Box::new(|[_, y, _]| y > 13.0));
}

/// `kind` is `set` or `still` and `case` one of the three; anything else runs them all.
pub fn rivers(opts: &Opts, kind_wanted: &str, case_wanted: &str) {
    let planet = planet();
    let cases: &[bool] = if opts.method == Method::Old {
        &[false]
    } else {
        &[true, false]
    };
    let all = ["alone", "dammed", "breached"];
    for &set_flow in cases {
        if (kind_wanted == "set" && !set_flow) || (kind_wanted == "still" && set_flow) {
            continue;
        }
        for case in all {
            if all.contains(&case_wanted) && case != case_wanted {
                continue;
            }
            let mut w = river(&planet, opts, set_flow);
            let kind = if set_flow { "set flow" } else { "still" };
            let held = w.grid.volume();
            // The water in a metre of river below the spring: its cross-section.
            let section = m3(w.units_where(|[x, _, _]| (-14.0..-13.0).contains(&x)));
            let before = (river_level(&w, -4.0, -1.0), river_level(&w, 1.0, 4.0));
            match case {
                "dammed" => dam_river(&mut w),
                "breached" => breach_river(&mut w),
                _ => {}
            }
            let mut sum = Sum::default();
            let mut slept = None;
            // A minute, or until it is at rest.
            for tick in 1..=opts.steps.unwrap_or(1200) {
                let t = w.tick();
                sum.add(&t);
                if tick == 1 || (tick <= 200 && tick % 20 == 0) || tick % 100 == 0 {
                    println!(
                        "  {kind}, {case}, {:.2} s: awake {}, hidden {:.3} m3, added {:.1} m3, drained {:.1} m3",
                        f64::from(tick) / 20.0,
                        t.sim.active,
                        m3(w.grid.hidden()),
                        m3(w.added),
                        m3(w.drained),
                    );
                }
                if w.grid.asleep() {
                    slept = Some(f64::from(tick) / 20.0);
                    break;
                }
            }
            let after = (river_level(&w, -4.0, -1.0), river_level(&w, 1.0, 4.0));
            let side = m3(w.units_where(|[x, y, _]| x.abs() < 1.0 && y > 7.0));
            println!(
                "river {kind}, {case} {}: {:.1} m3 in {:.0} s, asleep {slept:?} s; {}",
                opts.name(),
                m3(held),
                f64::from(sum.ticks) / 20.0,
                sum.line()
            );
            println!(
                "    level (m, wet columns) above x=0: {:.2} ({}) -> {:.2} ({}); below: {:.2} ({}) -> {:.2} ({}); side cut past 7 m {side:.2} m3; added {:.1} m3, drained {:.1} m3; {}",
                before.0.0,
                before.0.1,
                after.0.0,
                after.0.1,
                before.1.0,
                before.1.1,
                after.1.0,
                after.1.1,
                m3(w.added),
                m3(w.drained),
                balance(&w)
            );
            if set_flow {
                let asked = f64::from(FLOW) * section * f64::from(sum.ticks) / 20.0;
                println!(
                    "    spring: {section:.2} m2 at {FLOW} m/s asks for {asked:.1} m3 in this time; {:.1} m3 went in, {:.1} m3 was refused",
                    m3(w.added),
                    (asked - m3(w.added)).max(0.0),
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Timings.

/// About `cells` active 10 cm cells: `surface` is a 5 m wide, 1 m deep channel of waves;
/// `falling` is half of the 10 cm cubes of a box of air 4 m high.
fn big<'a>(opts: &Opts, what: &str, cells: u32) -> World<'a> {
    let falling = what == "falling";
    let hx = if falling {
        (f64::from(cells) * 2.0 / 1000.0 / 16.0).sqrt()
    } else {
        f64::from(cells) / 10_000.0
    };
    let hy = if falling { hx } else { 2.5 };
    let frame = flat_frame(TILTED);
    let rule: Rule = Box::new(move |[x, y, h], _| {
        if boxed(hx, hy, x, y, h) {
            return Some(SOLID);
        }
        let wet = if falling {
            let p = frame.global([x, y, h]);
            let mix = p.iter().fold(0x9e37_79b9u64, |m, &c| {
                (m ^ (c / 2.0).floor() as i64 as u64).wrapping_mul(0x2545_f491_4f6c_dd1d)
            });
            (0.5..4.5).contains(&h) && mix >> 60 < 8
        } else {
            h < 1.0 + 0.3 * (x * std::f64::consts::TAU / 1.6).sin()
        };
        wet.then_some(WATER)
    });
    let high = if falling { 4.8 } else { 1.6 };
    let mut w = made(
        opts,
        TILTED,
        [
            [-hx - 0.6, -hy - 0.6, -0.6],
            [hx + 0.6, hy + 0.6, high + 0.6],
        ],
        rule,
    );
    w.load_box([-hx - 0.2, -hy - 0.2, -0.2], [hx + 0.2, hy + 0.2, high]);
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

/// Three runs; the middle one with the least and the most.
pub fn bench(what: &str, opts: &Opts, cells: u32) {
    let (warm, ticks) = if what == "falling" { (1, 6) } else { (10, 30) };
    let mut rows: [Vec<f64>; 3] = Default::default();
    let (mut active, mut peak, mut faces) = (0, 0, 0.0);
    let mut work = [0u64; 5];
    let load = load_now();
    for _ in 0..3 {
        let mut w = big(opts, what, cells);
        for _ in 0..warm {
            w.tick();
        }
        let mut sum = Sum::default();
        let before = w.grid.work();
        for _ in 0..ticks {
            let t = w.tick();
            sum.add(&t);
        }
        active = sum.active / u64::from(sum.ticks);
        let after = w.grid.work();
        work = std::array::from_fn(|i| (after[i] - before[i]) / u64::from(sum.ticks));
        peak = sum.peak;
        rows[0].push(sum.per_tick(sum.sim));
        rows[1].push(sum.per_tick(sum.write));
        rows[2].push(100.0 * ms(sum.serial) / ms(sum.sim).max(1e-9));
        assert_eq!(w.error(), 0, "water lost");
        let t = std::time::Instant::now();
        w.grid.rebuild_faces();
        faces = ms(t.elapsed()) * 1000.0 / w.grid.brick_count() as f64;
    }
    let [sim, write, serial] = rows;
    println!(
        "bench {what} {cells} {} threads {}: active {active} (peak {peak}); sim ms/tick {}; write-back ms/tick {}; serial % {}; face rule {faces:.0} us a brick; load before {load}; per tick: cells visited flux {} mass {} speed {}, heads {}, outflow sums {}",
        opts.name(),
        opts.threads,
        middle(sim),
        middle(write),
        middle(serial),
        work[0],
        work[1],
        work[2],
        work[3],
        work[4],
    );
}

/// The grid and the store after a number of ticks: the same at every thread count.
pub fn hash(opts: &Opts) {
    let planet = planet();
    let mut w = breach(&planet, opts);
    dig(&mut w);
    for _ in 0..opts.steps.unwrap_or(100) {
        w.tick();
    }
    let (grid, store) = w.hash();
    let mut b = half_box(opts, TILTED);
    for _ in 0..opts.steps.unwrap_or(100) {
        b.tick();
    }
    let (box_grid, box_store) = b.hash();
    println!(
        "hash {} threads {}: pond {grid:016x} {store:016x}; box {box_grid:016x} {box_store:016x}",
        opts.name(),
        opts.threads
    );
}
