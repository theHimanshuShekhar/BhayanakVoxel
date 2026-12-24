//! #502 part 2: a picture of each special setting, the dead wood and the small Plants, with
//! ground, rock and water put in Voxel by Voxel. Metres here; z up, the ground plane at 0.

use std::path::Path;

use planet_gen::planet::tree_proto::Specimen;
use planet_gen::planet::tree_proto::settings::*;

use super::{Camera, Grid, M, PERSON, Shot, V, hash, mul, sub};

/// The ground's own green, as the flat plane's.
pub const GRASS: u8 = 171;
const SNOW: u8 = 14;

/// One picture: the Plants (each moved to its place), the ground where `ground` says a Voxel is,
/// what `cut` changes after, and the camera.
struct Scene<'a> {
    name: &'a str,
    level: u8,
    plants: Vec<Specimen>,
    person: Option<V>,
    /// The box of the ground.
    held: Option<(V, V)>,
    ground: Option<&'a (dyn Fn(V) -> u8 + Sync)>,
    cut: Option<&'a (dyn Fn(V, u8) -> u8 + Sync)>,
    water: Option<(f64, f64)>,
    eye: V,
    at: V,
    /// Half the picture's height, as the tangent of the angle.
    half: f64,
}

impl Default for Scene<'_> {
    fn default() -> Self {
        Scene {
            name: "",
            level: 0,
            plants: Vec::new(),
            person: None,
            held: None,
            ground: None,
            cut: None,
            water: None,
            eye: [0.0, -20.0, 4.0],
            at: [0.0, 0.0, 4.0],
            half: 0.3,
        }
    }
}

impl Scene<'_> {
    fn draw(self, out: &Path, only: Option<&str>) {
        if only.is_some_and(|o| !o.split(',').any(|o| self.name.starts_with(o))) {
            return;
        }
        let start = std::time::Instant::now();
        let v = |p: V| mul(p, M);
        let held = self.held.map(|(a, b)| (v(a), v(b)));
        let mut grid = Grid::within(&self.plants, self.level, None, held);
        if let Some(ground) = self.ground {
            let (a, b) = self.held.expect("the ground's box");
            grid.edit(|p, m| {
                let p = mul(p, 1.0 / M);
                if m == 0 && (0..3).all(|k| p[k] >= a[k] && p[k] <= b[k]) {
                    ground(p)
                } else {
                    m
                }
            });
        }
        if let Some(cut) = self.cut {
            grid.edit(|p, m| cut(mul(p, 1.0 / M), m));
        }
        if let Some(at) = self.person {
            grid.person(v(at));
        }
        grid.water = self.water.map(|(level, seen)| (level * M, seen));
        let camera = Camera::pin(
            v(self.eye),
            sub(self.at, self.eye),
            [0.0, 0.0, 1.0],
            self.half,
        );
        Shot {
            grid: &grid,
            camera,
            w: 1280,
            h: 900,
        }
        .draw(&out.join(format!("s-{}.png", self.name)));
        eprintln!("{} {:.0?}", self.name, start.elapsed());
        for (i, plant) in self.plants.iter().enumerate() {
            let (voxels, bricks) = super::count_down(plant, 6.0 * M);
            eprintln!("cost {} {i} {voxels} {bricks}", self.name);
        }
    }
}

/// `plant` with its anchor at `at` (metres).
fn put(at: V, make: impl Fn([f64; 3], u64) -> Specimen, seed: u64) -> Specimen {
    make(mul(at, M), seed)
}

/// Grass over soil.
fn earth(p: V, surface: f64) -> u8 {
    if p[2] > surface {
        0
    } else if p[2] > surface - 0.2 {
        GRASS
    } else {
        SOIL
    }
}

/// A rough rock face's push in and out at a point, in metres.
fn rough(p: V) -> f64 {
    let at = |s: f64, k: i64| {
        hash(
            (p[0] / s).floor() as i64,
            (p[1] / s).floor() as i64,
            (p[2] / (0.5 * s)).floor() as i64 + k,
        )
    };
    0.35 * at(1.1, 0) + 0.12 * at(0.35, 9)
}

const SLOPE: f64 = 0.577;

/// The surface of a 30 degree slope that falls towards x and passes `z` at x = 0.
fn slope(x: f64, z: f64) -> f64 {
    (z - SLOPE * x).max(0.0)
}

fn settings_scenes(out: &Path, only: Option<&str>) {
    let bank = |p: V| {
        if p[0] < 0.8 + 0.5 * rough(p) - 0.4 * (1.0 - p[2]) {
            earth(p, 1.0)
        } else if p[2] < 0.1 {
            SAND
        } else {
            0
        }
    };
    Scene {
        name: "lean",
        plants: vec![put([0.0, 0.0, 1.0], leaning, 4)],
        person: Some([-3.0, -2.0, 1.0]),
        held: Some(([-30.0, -24.0, 0.0], [34.0, 16.0, 1.0])),
        ground: Some(&bank),
        water: Some((0.7, 1.5)),
        eye: [10.0, -40.0, 12.0],
        at: [3.0, 0.0, 5.0],
        half: 0.22,
        ..Scene::default()
    }
    .draw(out, only);
    Scene {
        name: "wind",
        plants: vec![put([0.0; 3], wind_bent, 3)],
        person: Some([-4.0, 0.0, 0.0]),
        eye: [2.0, -38.0, 5.0],
        at: [2.0, 0.0, 6.5],
        half: 0.22,
        ..Scene::default()
    }
    .draw(out, only);
    let fell = |p: V| {
        // Small round-edged drifts, broken up voxel by voxel.
        let drift = (p[0] * 1.9 + 1.4 * (p[1] * 0.9).sin()).sin()
            * (p[1] * 1.6 + 1.2 * (p[0] * 0.7).sin()).sin();
        let grain = hash((p[0] / 0.1) as i64, (p[1] / 0.1) as i64, 3);
        if p[2] < 0.12 && drift + 0.3 * grain > 0.82 {
            SNOW
        } else if (p[0] + 3.0).powi(2) + (p[1] - 1.0).powi(2) + 3.0 * p[2] * p[2] < 0.8 + rough(p) {
            ROCK
        } else {
            0
        }
    };
    Scene {
        name: "treeline",
        plants: vec![
            put([0.0; 3], stunted, 2),
            put([3.6, -0.8, 0.0], krummholz, 5),
        ],
        person: Some([-2.0, -0.5, 0.0]),
        held: Some(([-5.0, -4.0, 0.0], [9.0, 3.0, 1.2])),
        ground: Some(&fell),
        eye: [2.0, -25.0, 6.0],
        at: [2.0, 0.0, 2.0],
        half: 0.19,
        ..Scene::default()
    }
    .draw(out, only);
    let hill = |p: V| earth(p, slope(p[0], 7.0));
    Scene {
        name: "slope",
        level: 1,
        plants: vec![put([0.0, 0.0, 6.9], on_slope, 8)],
        person: Some([4.0, -2.0, slope(4.0, 7.0)]),
        held: Some(([-12.0, -3.0, 0.0], [13.0, 3.0, 14.0])),
        ground: Some(&hill),
        eye: [2.0, -62.0, 17.0],
        at: [2.0, 0.0, 12.0],
        half: 0.24,
        ..Scene::default()
    }
    .draw(out, only);
    let crag = |p: V| {
        let face = 0.5 + rough(p) - 0.12 * (8.0 - p[2]);
        if p[0] > face || p[2] > 8.0 {
            0
        } else if p[2] > 7.8 && p[0] < face - 0.3 {
            GRASS
        } else {
            ROCK
        }
    };
    Scene {
        name: "cliff",
        level: 1,
        plants: vec![put([0.0, 0.0, 8.0], cliff_edge, 6)],
        person: Some([-3.5, -1.0, 8.0]),
        held: Some(([-7.0, -4.0, 0.0], [1.5, 4.0, 8.0])),
        ground: Some(&crag),
        eye: [9.0, -56.0, 13.0],
        at: [3.0, 0.0, 9.5],
        half: 0.23,
        ..Scene::default()
    }
    .draw(out, only);
}

fn dead_scenes(out: &Path, only: Option<&str>) {
    Scene {
        name: "deadwood",
        level: 1,
        plants: vec![
            put([-22.0, 3.0, 0.0], snag, 3),
            put([-11.0, 5.0, 0.0], broken_top, 5),
            put([8.0, 6.0, 0.0], broken_limbs, 9),
            put([-13.0, -9.0, 0.0], fallen, 4),
            put([8.0, -8.0, 0.0], stump, 2),
        ],
        person: Some([4.0, -8.0, 0.0]),
        eye: [-4.0, -52.0, 17.0],
        at: [-4.0, 0.0, 4.0],
        half: 0.28,
        ..Scene::default()
    }
    .draw(out, only);
    Scene {
        name: "fallen",
        plants: vec![put([0.0; 3], fallen, 4), put([1.5, -5.0, 0.0], stump, 2)],
        person: Some([3.5, -4.0, 0.0]),
        eye: [-6.0, -15.0, 6.0],
        at: [4.0, 0.0, 1.0],
        half: 0.3,
        ..Scene::default()
    }
    .draw(out, only);
    // A redwood's butt with a hollow burnt into it: the scar, the door and the room.
    let redwood = |at, seed| butt(10, at, seed, 7.0);
    let hollow = |p: V, m: u8| {
        let room = (p[0] / 1.9).powi(2) + (p[1] / 1.9).powi(2) + ((p[2] - 1.2) / 2.4).powi(2);
        let scar = p[2] / 5.5 + p[1].abs() / (1.25 + 0.3 * rough(p));
        let door = p[0] > 0.0 && p[2] / 3.0 + p[1].abs() / 0.95 < 1.0;
        if m == 0 || m == PERSON {
            m
        } else if room < 1.0 && p[2] > 0.1 || door {
            0
        } else if p[0] > 0.0 && scar < 1.0 {
            CHAR
        } else if room < 1.35 {
            SOIL
        } else {
            m
        }
    };
    Scene {
        name: "hollow",
        plants: vec![put([0.0; 3], redwood, 1)],
        person: Some([1.3, -0.1, 0.1]),
        cut: Some(&hollow),
        eye: [15.0, -4.0, 3.0],
        at: [0.0, 0.0, 2.8],
        half: 0.24,
        ..Scene::default()
    }
    .draw(out, only);
    let section = |p: V, m: u8| if p[1] < -0.2 { 0 } else { hollow(p, m) };
    Scene {
        name: "hollow-cut",
        plants: vec![put([0.0; 3], redwood, 1)],
        person: Some([0.2, 0.0, 0.1]),
        cut: Some(&section),
        eye: [3.0, -15.0, 4.0],
        at: [0.0, 0.0, 2.6],
        half: 0.22,
        ..Scene::default()
    }
    .draw(out, only);
    // A fire scar on a pine: a charred triangle up one side, sunk into the wood.
    let pine = |at, seed| butt(6, at, seed, 9.0);
    let burn = |p: V, m: u8| {
        let scar = p[2] / 3.6 + p[1].abs() / (0.55 + 0.25 * rough(p));
        if m == 0 || p[0] <= 0.0 || scar >= 1.0 {
            m
        } else if p[0] > 0.2 && scar < 0.8 {
            0
        } else {
            CHAR
        }
    };
    Scene {
        name: "firescar",
        plants: vec![put([0.0; 3], pine, 2)],
        person: Some([0.4, -1.4, 0.0]),
        cut: Some(&burn),
        eye: [8.0, -2.5, 2.4],
        at: [0.0, -0.4, 2.0],
        half: 0.3,
        ..Scene::default()
    }
    .draw(out, only);
}

fn vine_scenes(out: &Path, only: Option<&str>) {
    // A cliff that leans out over its own foot, with a lip at 13 m.
    let lip = |y: f64| [2.3 + 0.5 * (0.7 * y).sin(), y, 12.3];
    let overhang = |p: V| {
        let face = -3.0 + 0.4 * p[2] + rough(p) + 0.5 * (0.7 * p[1]).sin();
        let cap = p[2] > 12.3 && p[0] < lip(p[1])[0] + 0.3;
        if p[2] < 14.0 && (p[0] < face || cap) {
            if p[2] > 13.7 { GRASS } else { ROCK }
        } else {
            0
        }
    };
    Scene {
        name: "vine-hang",
        level: 1,
        plants: vec![vine_curtain(11, lip, 11.0)],
        person: Some([1.0, -2.0, 0.0]),
        held: Some(([-6.0, -6.0, 0.0], [3.5, 6.0, 14.0])),
        ground: Some(&overhang),
        eye: [23.0, -20.0, 7.0],
        at: [0.0, 0.0, 6.8],
        half: 0.26,
        ..Scene::default()
    }
    .draw(out, only);
    let wall = |p: V| {
        if p[0] < -0.4 + rough(p) * 0.6 && p[2] < 11.0 {
            ROCK
        } else {
            0
        }
    };
    let starts: Vec<(f64, f64)> = (0..7).map(|i| (-4.5 + 1.5 * f64::from(i), 0.0)).collect();
    Scene {
        name: "vine-cling",
        level: 1,
        plants: vec![vine_creep(
            13,
            &starts,
            34,
            std::f64::consts::FRAC_PI_2,
            |u, v| [0.06, u.clamp(-6.0, 6.0), v.clamp(0.0, 10.8)],
            [1.0, 0.0, 0.0],
        )],
        person: Some([1.0, -2.0, 0.0]),
        held: Some(([-2.0, -6.5, 0.0], [0.3, 6.5, 11.0])),
        ground: Some(&wall),
        eye: [22.0, -12.0, 6.0],
        at: [0.0, 0.0, 5.2],
        half: 0.27,
        ..Scene::default()
    }
    .draw(out, only);
    let hill = |p: V| {
        if p[2] > slope(p[0], 5.0) {
            0
        } else if p[2] > slope(p[0], 5.0) - 0.3
            && hash((p[0] * 2.0) as i64, (p[1] * 2.0) as i64, 1) < 0.5
        {
            ROCK
        } else {
            earth(p, slope(p[0], 5.0))
        }
    };
    let starts: Vec<(f64, f64)> = (0..6).map(|i| (-7.0, -4.0 + 1.6 * f64::from(i))).collect();
    Scene {
        name: "vine-slope",
        level: 1,
        plants: vec![vine_creep(
            17,
            &starts,
            36,
            0.0,
            |u, v| [u, v, slope(u, 5.0) + 0.1],
            [0.5, 0.0, 0.866],
        )],
        person: Some([3.0, -3.0, slope(3.0, 5.0)]),
        held: Some(([-9.0, -6.0, 0.0], [9.0, 6.0, 10.5])),
        ground: Some(&hill),
        eye: [20.0, -14.0, 17.0],
        at: [-0.5, 0.0, 4.5],
        half: 0.27,
        ..Scene::default()
    }
    .draw(out, only);
}

fn sea_scenes(out: &Path, only: Option<&str>) {
    const SURFACE: f64 = 10.5;
    // The water deepens along x, from 0.7 m to 10 m.
    let depth = |x: f64| 0.7 + ((x + 16.0) / 32.0).clamp(0.0, 1.0) * 9.3;
    let bed = |p: V| {
        let floor = SURFACE - depth(p[0]) + 0.25 * rough([p[0] * 0.5, p[1] * 0.5, 0.0]);
        if p[2] > floor {
            if p[0] < -16.0 && p[2] < SURFACE + 0.4 {
                SAND
            } else {
                0
            }
        } else if p[2] > floor - 0.3 && hash((p[0] / 1.6) as i64, (p[1] / 1.2) as i64, 5) < 0.12 {
            ROCK
        } else {
            SAND
        }
    };
    let plants = || {
        let mut plants = Vec::new();
        let mut n = 0u64;
        for i in 0..40 {
            for j in 0..16 {
                n += 1;
                let jitter = |k| hash(i, j, k) - 0.5;
                let x = -15.0 + 0.8 * i as f64 + 0.8 * jitter(1);
                let y = -8.0 + 1.0 * j as f64 + 0.8 * jitter(2);
                let d = depth(x);
                let patch = hash((x + 40.0) as i64 / 4, (y + 40.0) as i64 / 4, 8);
                if d < 3.4 && patch < 0.6 {
                    plants.push(seagrass(mul([x, y, SURFACE - d], M), n));
                } else if d > 3.8 && patch < 0.5 && hash(i, j, 6) < 0.35 {
                    let length = d * (0.7 + 0.55 * hash(i, j, 7));
                    plants.push(kelp(mul([x, y, SURFACE - d], M), n, length, d));
                }
            }
        }
        plants
    };
    for (name, seen, eye, at, half) in [
        ("sea-2m", 2.0, [-3.0, -26.0, 48.0], [0.0, -1.0, 6.0], 0.24),
        ("sea-8m", 8.0, [-3.0, -26.0, 48.0], [0.0, -1.0, 6.0], 0.24),
        ("sea-side", 0.0, [0.0, -52.0, 9.0], [0.0, 0.0, 5.0], 0.2),
    ] {
        let side = seen == 0.0;
        // The side view cuts the water away and shows the bed and the Plants in section.
        let section = |p: V| if p[1] < -9.0 { 0 } else { bed(p) };
        Scene {
            name,
            level: 1,
            plants: plants(),
            held: Some(([-18.0, -9.0, 0.0], [17.0, 9.0, SURFACE + 0.4])),
            ground: Some(&section),
            water: (!side).then_some((SURFACE, seen)),
            eye,
            at,
            half,
            ..Scene::default()
        }
        .draw(out, only);
    }
}

pub fn all(out: &Path, only: Option<&str>) {
    settings_scenes(out, only);
    dead_scenes(out, only);
    vine_scenes(out, only);
    sea_scenes(out, only);
}
