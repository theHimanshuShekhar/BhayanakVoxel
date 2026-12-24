//! The hand-placed sample trunks, root flares, crowns and wood blocks of the pictures (#503).
//! Coordinates are Voxels from [`ORIGIN`], with y up and the ground's top at y = 0.

use std::collections::HashMap;
use std::f32::consts::TAU;

use brick_store::{BrickStore, Material, VoxelCoord};
use materials::MaterialTable;

use super::bark::{Bark, Moss, Wrap, hash};

/// Where the diorama stands: 5 m above the sea of the 100 km Planet, so +y is up.
pub const ORIGIN: [i32; 3] = [0, 2_000_100, 0];

#[derive(Clone, Copy)]
pub enum Light {
    Noon,
    Golden,
}

impl Light {
    pub fn name(self) -> &'static str {
        match self {
            Light::Noon => "noon",
            Light::Golden => "golden",
        }
    }
}

const BOTH: &[Light] = &[Light::Noon, Light::Golden];
const NOON: &[Light] = &[Light::Noon];

pub struct Shot {
    pub name: String,
    pub build: Box<dyn Fn(&mut Canvas)>,
    pub eye: [f64; 3],
    pub target: [f64; 3],
    /// Vertical, degrees.
    pub fov: f64,
    pub size: (u32, u32),
    pub lights: &'static [Light],
}

pub struct Canvas {
    pub store: BrickStore,
    ids: HashMap<String, Material>,
}

impl Canvas {
    pub fn new(table: &MaterialTable) -> Self {
        let ids = table
            .defs()
            .iter()
            .map(|d| (d.name.clone(), super::palette::id(table, &d.name)))
            .collect();
        Self {
            store: BrickStore::new(),
            ids,
        }
    }

    fn coord(x: i32, y: i32, z: i32) -> VoxelCoord {
        VoxelCoord([ORIGIN[0] + x, ORIGIN[1] + y, ORIGIN[2] + z])
    }

    fn set(&mut self, x: i32, y: i32, z: i32, name: &str) {
        let material = *self
            .ids
            .get(name)
            .unwrap_or_else(|| panic!("no Material {name}"));
        self.store.set(Self::coord(x, y, z), Some(material));
    }

    fn clear(&mut self, x: i32, y: i32, z: i32) {
        self.store.set(Self::coord(x, y, z), None);
    }

    /// The Voxels whose centres are within `r` of `c`.
    fn ball(
        &mut self,
        c: [f32; 3],
        r: f32,
        mut name: impl FnMut(i32, i32, i32) -> Option<&'static str>,
    ) {
        let low = c.map(|v| (v - r).floor() as i32);
        let high = c.map(|v| (v + r).ceil() as i32);
        for x in low[0]..=high[0] {
            for y in low[1]..=high[1] {
                for z in low[2]..=high[2] {
                    let d = (x as f32 + 0.5 - c[0]).powi(2)
                        + (y as f32 + 0.5 - c[1]).powi(2)
                        + (z as f32 + 0.5 - c[2]).powi(2);
                    if d <= r * r
                        && let Some(name) = name(x, y, z)
                    {
                        self.set(x, y, z, name);
                    }
                }
            }
        }
    }

    /// Forest floor: litter with patches of grass and soil, out to `half` Voxels.
    fn ground(&mut self, half: i32) {
        let w = Wrap { around: 4096.0 };
        for x in -half..half {
            for z in -half..half {
                let (u, v) = (x as f32 + 2048.0, z as f32);
                let grass =
                    w.noise(u, v, 22.0, 22.0, 901) + 0.25 * (w.noise(u, v, 5.0, 5.0, 902) - 0.5);
                let name = if grass > 0.62 {
                    "grassy soil"
                } else if grass < 0.3 {
                    "soil"
                } else {
                    "p litter"
                };
                self.set(x, -1, z, name);
                self.set(x, -2, z, "soil");
                if grass > 0.6 && hash(x, z, 903) > 0.88 {
                    self.set(x, 0, z, "grassy soil");
                }
            }
        }
    }
}

/// How a bark option is shown.
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    /// The relief, in the pattern's one main colour.
    Shape,
    /// The pattern on a plain trunk.
    Colour,
    Both,
    /// What the game has today: a plain trunk of the shipped `bark`.
    Today,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Shape => "shape",
            Mode::Colour => "colour",
            Mode::Both => "both",
            Mode::Today => "today",
        }
    }
}

/// A sample trunk standing on the y axis.
#[derive(Clone, Copy)]
struct Trunk {
    radius: f32,
    from: i32,
    height: i32,
    bark: Bark,
    mode: Mode,
    moss: Moss,
    /// Extra radius at the foot, in Voxels, gone within a few Voxels up.
    flare: f32,
    /// Toes round the flare; 0 is an even flare.
    lobes: u32,
}

impl Trunk {
    fn new(radius: f32, bark: Bark) -> Self {
        Self {
            radius,
            from: 0,
            height: 90,
            bark,
            mode: Mode::Both,
            moss: Moss::None,
            flare: 1.2,
            lobes: 0,
        }
    }

    fn draw(self, c: &mut Canvas) {
        let wrap = Wrap {
            around: TAU * self.radius,
        };
        for y in self.from..self.from + self.height {
            let v = (y - self.from) as f32;
            let taper = self.radius * (1.0 - 0.0012 * v);
            let reach = (taper + self.flare + 5.0).ceil() as i32;
            for x in -reach..=reach {
                for z in -reach..=reach {
                    let (dx, dz) = (x as f32 + 0.5, z as f32 + 0.5);
                    let r = dx.hypot(dz);
                    // 0 faces the camera at +z, the seam is at the back.
                    let turn = dx.atan2(dz);
                    let u = (turn / TAU + 0.5) * wrap.around;
                    let mut foot = self.flare * (-v / 4.0).exp();
                    if self.lobes > 0 {
                        let toe = (0.5 + 0.5 * (turn * self.lobes as f32 + 0.7).cos()).powi(3);
                        let size = 0.6
                            + 0.8 * wrap.noise(u, 0.0, wrap.around / self.lobes as f32, 1.0, 905);
                        foot = self.flare * toe * size * (-v / 5.5).exp() + 2.0 * (-v / 7.0).exp();
                    }
                    let wobble = 1.0 * (wrap.noise(u, v, 9.0, 16.0, 904) - 0.5);
                    if r > taper + foot + wobble + 2.5 {
                        continue;
                    }
                    let mut skin = self.bark.at(wrap, u, v);
                    if self.moss != Moss::None {
                        skin = self.moss.over(wrap, u, v, (turn - 0.5).cos(), skin);
                    }
                    let relief = if matches!(self.mode, Mode::Colour | Mode::Today) {
                        0.0
                    } else {
                        skin.relief
                    };
                    if r <= taper + foot + wobble + relief {
                        let name = match self.mode {
                            Mode::Shape => self.bark.base(),
                            Mode::Today => "bark",
                            Mode::Colour | Mode::Both => skin.colour,
                        };
                        c.set(x, y, z, name);
                    }
                }
            }
        }
    }
}

/// A plank buttress or a ridge of root running out from the foot at `turn` radians.
struct Fin {
    turn: f32,
    from: f32,
    length: f32,
    height: f32,
    thick: f32,
    wave: f32,
}

impl Fin {
    fn draw(&self, c: &mut Canvas, bark: Bark) {
        let (sin, cos) = self.turn.sin_cos();
        let wrap = Wrap { around: 512.0 };
        let mut s = 0.0;
        while s < self.length {
            let out = self.from + s;
            let side = self.wave * (s * 0.28 + self.turn * 3.0).sin() * (s / 8.0).min(1.0);
            let top = self.height * (1.0 - s / self.length).powf(1.7) + 1.0;
            // Thicker where it leaves the trunk and at the ground.
            let mut t = -self.thick;
            while t <= self.thick {
                for y in 0..top.ceil() as i32 {
                    let half = self.thick / 2.0 + 1.2 * (-(y as f32) / 2.5).exp();
                    if t.abs() > half {
                        continue;
                    }
                    let x = sin * out + cos * (side + t);
                    let z = cos * out - sin * (side + t);
                    let skin = bark.at(wrap, s + 40.0 * self.turn, y as f32);
                    c.set(x.floor() as i32, y, z.floor() as i32, skin.colour);
                }
                t += 0.4;
            }
            s += 0.4;
        }
    }
}

/// A root or a limb through `points`, its radius going from `r0` to `r1`.
fn cord(c: &mut Canvas, points: &[[f32; 3]], r0: f32, r1: f32) {
    let steps = points.len().saturating_sub(1).max(1) as f32;
    for (n, pair) in points.windows(2).enumerate() {
        let length = (0..3)
            .map(|a| (pair[1][a] - pair[0][a]).powi(2))
            .sum::<f32>()
            .sqrt();
        let pieces = (length / 0.5).ceil().max(1.0) as i32;
        for k in 0..pieces {
            let t = k as f32 / pieces as f32;
            let at: [f32; 3] = std::array::from_fn(|a| pair[0][a] * (1.0 - t) + pair[1][a] * t);
            let r = r0 + (r1 - r0) * ((n as f32 + t) / steps);
            c.ball(at, r, |x, y, z| {
                let tone = hash(x / 2 + z / 3, y + z / 2, 911);
                Some(if tone > 0.72 {
                    "p oak ridge"
                } else if tone < 0.12 {
                    "p oak furrow"
                } else {
                    "p oak bark"
                })
            });
        }
    }
}

/// Seven snaking surface roots.
fn surface_roots(c: &mut Canvas, radius: f32) {
    let wrap = Wrap { around: 512.0 };
    for k in 0..7 {
        let turn = k as f32 * TAU / 7.0 + 0.9 * (hash(k, 0, 912) - 0.5);
        let length = 22.0 + 20.0 * hash(k, 1, 912);
        let points: Vec<[f32; 3]> = (0..=14)
            .map(|i| {
                let s = i as f32 / 14.0;
                let out = radius - 1.5 + s * length;
                let bend = turn + 0.8 * (wrap.noise(s * 60.0, k as f32 * 9.0, 9.0, 4.0, 913) - 0.5);
                let dip = 1.1 * (s * 13.0 + k as f32).sin() * s;
                [
                    bend.sin() * out,
                    5.5 * (1.0 - s).powi(3) - 0.2 + dip,
                    bend.cos() * out,
                ]
            })
            .collect();
        cord(c, &points, 2.9, 0.7);
    }
}

fn noise3(p: [f32; 3], size: f32, salt: u32) -> f32 {
    let q = p.map(|v| v / size);
    let i = q.map(|v| v.floor() as i32);
    let f: [f32; 3] = std::array::from_fn(|a| {
        let t = q[a] - i[a] as f32;
        t * t * (3.0 - 2.0 * t)
    });
    let mut sum = 0.0;
    for corner in 0..8 {
        let d = [corner & 1, (corner >> 1) & 1, corner >> 2];
        let weight: f32 = (0..3)
            .map(|a| if d[a] == 1 { f[a] } else { 1.0 - f[a] })
            .product();
        sum += weight * hash(i[0] + d[0] + (i[2] + d[2]) * 7919, i[1] + d[1], salt);
    }
    sum
}

const BOULDER: ([f32; 3], [f32; 3]) = ([0.0, 3.0, 0.0], [25.0, 19.0, 22.0]);

fn boulder(c: &mut Canvas) {
    let (centre, radii) = BOULDER;
    for x in -32..=32 {
        for y in 0..=28 {
            for z in -30..=30 {
                let p = [x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5];
                let d: [f32; 3] = std::array::from_fn(|a| (p[a] - centre[a]) / radii[a]);
                let size = d.iter().map(|v| v * v).sum::<f32>().sqrt();
                let lump =
                    1.0 + 0.28 * (noise3(p, 11.0, 921) - 0.5) + 0.08 * (noise3(p, 3.0, 922) - 0.5);
                if size <= lump {
                    let moss = d[1] > 0.45 && noise3(p, 6.0, 923) > 0.6;
                    c.set(x, y, z, if moss { "moss" } else { "rock" });
                }
            }
        }
    }
}

/// A point of the boulder's top at `tilt` from the pole and `turn` round it, `lift` Voxels out.
fn on_boulder(tilt: f32, turn: f32, lift: f32) -> [f32; 3] {
    let (centre, radii) = BOULDER;
    let n = [tilt.sin() * turn.sin(), tilt.cos(), tilt.sin() * turn.cos()];
    let p: [f32; 3] = std::array::from_fn(|a| centre[a] + radii[a] * n[a]);
    let lump = 1.0 + 0.28 * (noise3(p, 11.0, 921) - 0.5);
    std::array::from_fn(|a| centre[a] + radii[a] * n[a] * lump + n[a] * lift)
}

/// A root that runs from the trunk's foot down the boulder and out over the ground.
fn rock_root(turn: f32, wander: f32, lift: f32, salt: u32) -> Vec<[f32; 3]> {
    let wrap = Wrap { around: 512.0 };
    let bend = |s: f32| {
        turn + wander
            * (wrap.noise(s * 70.0, salt as f32 * 7.0, 10.0, 3.0, salt) - 0.5)
            * s.min(0.4)
            * 2.5
    };
    let mut points: Vec<[f32; 3]> = vec![[turn.sin() * 2.0, 26.0, turn.cos() * 2.0]];
    for i in 1..=22 {
        let s = i as f32 / 22.0;
        let p = on_boulder(0.18 + s * 1.62, bend(s), lift);
        if p[1] < 0.8 {
            break;
        }
        points.push(p);
    }
    let last = *points.last().expect("it has the trunk's foot");
    for i in 1..=4 {
        let out = i as f32 * 3.0;
        let b = bend(1.0 + i as f32 * 0.1);
        points.push([last[0] + b.sin() * out, 0.0, last[2] + b.cos() * out]);
    }
    points
}

#[derive(Clone, Copy)]
enum Roots {
    FlareEven,
    FlareToes,
    FlareSnaking,
    ButtressTall,
    ButtressThick,
    ButtressWavy,
    RockCords,
    RockWeb,
    RockCracks,
}

fn roots(c: &mut Canvas, kind: Roots) {
    c.ground(360);
    let oak = |flare: f32, lobes: u32| {
        let mut t = Trunk::new(7.0, Bark::OakFurrows);
        t.flare = flare;
        t.lobes = lobes;
        t
    };
    match kind {
        Roots::FlareEven => oak(7.0, 0).draw(c),
        Roots::FlareToes => oak(16.0, 5).draw(c),
        Roots::FlareSnaking => {
            oak(4.0, 0).draw(c);
            surface_roots(c, 7.0);
        }
        Roots::ButtressTall | Roots::ButtressThick | Roots::ButtressWavy => {
            let (n, length, height, thick, wave) = match kind {
                Roots::ButtressTall => (4, 30.0, 40.0, 1.6, 0.0),
                Roots::ButtressThick => (7, 19.0, 17.0, 3.4, 0.0),
                _ => (5, 36.0, 28.0, 1.8, 2.6),
            };
            let mut t = Trunk::new(7.0, Bark::JunglePatched);
            t.flare = 1.0;
            t.draw(c);
            for k in 0..n {
                Fin {
                    turn: k as f32 * TAU / n as f32 + 0.75 + 0.5 * (hash(k, 2, 914) - 0.5),
                    from: 5.0,
                    length: length * (0.8 + 0.4 * hash(k, 3, 914)),
                    height: height * (0.8 + 0.4 * hash(k, 4, 914)),
                    thick,
                    wave,
                }
                .draw(c, Bark::JunglePatched);
            }
        }
        Roots::RockCords | Roots::RockWeb | Roots::RockCracks => {
            boulder(c);
            let mut t = Trunk::new(5.0, Bark::OakFurrows);
            t.from = 21;
            t.flare = 5.0;
            t.draw(c);
            match kind {
                Roots::RockCords => {
                    for k in 0..7 {
                        let turn = k as f32 * TAU / 7.0 + 0.3;
                        cord(c, &rock_root(turn, 0.9, 0.8, 930 + k), 2.8, 1.2);
                    }
                }
                Roots::RockWeb => {
                    for k in 0..15 {
                        let turn = k as f32 * TAU / 15.0;
                        cord(c, &rock_root(turn, 1.9, 0.4, 950 + k), 1.4, 0.7);
                    }
                    // Cross-links: the roots graft where they meet.
                    for k in 0..22 {
                        let turn = TAU * hash(k, 5, 915);
                        let tilt = 0.4 + 1.2 * hash(k, 6, 915);
                        let link: Vec<[f32; 3]> = (0..=5)
                            .map(|i| {
                                let s = i as f32 / 5.0;
                                on_boulder(tilt + 0.25 * s, turn + 0.6 * s, 0.3)
                            })
                            .filter(|p| p[1] > 0.0)
                            .collect();
                        cord(c, &link, 0.9, 0.7);
                    }
                }
                _ => {
                    for k in 0..4 {
                        let turn = k as f32 * TAU / 4.0 + 0.55;
                        // The crack first, then the root in it.
                        for p in rock_root(turn, 0.7, 0.0, 970 + k) {
                            let r = 5.0;
                            for x in -5..=5 {
                                for y in -5..=5 {
                                    for z in -5..=5 {
                                        let (x, y, z) =
                                            (p[0] as i32 + x, p[1] as i32 + y, p[2] as i32 + z);
                                        let d = (x as f32 + 0.5 - p[0]).powi(2)
                                            + (y as f32 + 0.5 - p[1]).powi(2)
                                            + (z as f32 + 0.5 - p[2]).powi(2);
                                        if d < r * r && y >= 0 {
                                            c.clear(x, y, z);
                                        }
                                    }
                                }
                            }
                        }
                        cord(c, &rock_root(turn, 0.7, -0.8, 970 + k), 3.8, 2.0);
                    }
                    let mut t = Trunk::new(5.0, Bark::OakFurrows);
                    t.from = 21;
                    t.flare = 6.0;
                    t.draw(c);
                }
            }
        }
    }
}

/// How the leaf shades of a crown are chosen.
#[derive(Clone, Copy, PartialEq)]
enum Shades {
    /// One shade a tree, as the generator does today.
    Tree,
    /// A shade a clump, about the tree's own.
    Clump,
    /// A shade a clump, lighter up and out and deeper down, and pale undersides.
    Light,
}

/// A porous crown on a trunk: clumps of leaves at the ends of limbs. `base` is the tree's own
/// place on the ladder of shades.
fn crown_tree(
    c: &mut Canvas,
    at: [f32; 2],
    trunk: f32,
    spread: f32,
    base: usize,
    shades: Shades,
    seed: i32,
) {
    const LADDER: [&str; 5] = [
        "deep leaves",
        "leaves",
        "bright leaves",
        "p olive leaves",
        "p gold leaves",
    ];
    let own: usize = [1, 2, 0][base % 3];
    let centre = [at[0], trunk + spread * 0.55, at[1]];
    let rnd = |k: i32, n: i32| hash(k + seed * 131, n, 940);
    // The trunk and the leader.
    for y in 0..(trunk + spread * 0.6) as i32 {
        let r =
            3.6 * (1.0 - y as f32 / (trunk + spread * 1.4)) + 0.6 + 2.0 * (-(y as f32) / 3.0).exp();
        c.ball([at[0], y as f32 + 0.5, at[1]], r, |x, y, z| {
            let tone = hash(x + z, y / 4, 941);
            Some(if tone > 0.7 {
                "p oak ridge"
            } else if tone < 0.2 {
                "p oak furrow"
            } else {
                "p oak bark"
            })
        });
    }
    let count = (spread * 1.5) as i32;
    for k in 0..count {
        // Even over the crown's ellipsoid, most near its surface.
        let h = 1.0 - 2.0 * (k as f32 + 0.5) / count as f32;
        let turn = k as f32 * 2.399963 + seed as f32;
        let out = 0.45 + 0.55 * rnd(k, 0).sqrt();
        let ring = (1.0 - h * h).sqrt();
        let p = [
            centre[0] + spread * out * ring * turn.sin(),
            centre[1] + spread * 0.72 * out * h,
            centre[2] + spread * out * ring * turn.cos(),
        ];
        let size = 4.5 + 3.5 * rnd(k, 1);
        let foot = [
            at[0],
            (trunk * 0.75 + rnd(k, 2) * spread * 0.6).min(p[1]),
            at[1],
        ];
        let mid: [f32; 3] =
            std::array::from_fn(|a| (foot[a] + p[a]) / 2.0 + if a == 1 { 3.0 } else { 0.0 });
        cord(c, &[foot, mid, p], 1.4, 0.6);
        let height = (p[1] - (centre[1] - spread * 0.72)) / (spread * 1.44);
        let pick = rnd(k, 3);
        let clump = match shades {
            Shades::Tree => own,
            Shades::Clump => {
                if pick < 0.24 {
                    own.saturating_sub(1)
                } else if pick > 0.74 {
                    own + 1
                } else {
                    own
                }
            }
            Shades::Light => {
                if height > 0.66 && out > 0.7 {
                    if pick < 0.45 { 4 } else { (own + 1).min(3) }
                } else if height < 0.34 || out < 0.6 {
                    0
                } else if pick > 0.85 {
                    3
                } else {
                    own
                }
            }
        };
        let low = p[1] - size * 0.12;
        c.ball([p[0], p[1], p[2]], size, |x, y, z| {
            // Flatter than a ball, and open.
            let dy = (y as f32 + 0.5 - p[1]) / 0.62;
            let d = ((x as f32 + 0.5 - p[0]).powi(2) + dy * dy + (z as f32 + 0.5 - p[2]).powi(2))
                .sqrt()
                / size;
            let keep = if d > 0.62 { 0.34 } else { 0.2 };
            if d > 1.0 || hash(x + 977 * z, y, 942) > keep {
                return None;
            }
            if shades == Shades::Light && (y as f32) < low && hash(x, y + 977 * z, 943) < 0.55 {
                return Some("p pale leaves");
            }
            Some(LADDER[clump])
        });
    }
}

/// A kind of wood shown: its Material, the one its rings and grain are drawn in, and its bark.
#[derive(Clone, Copy)]
pub struct Wood {
    pub name: &'static str,
    pub wood: &'static str,
    pub ring: &'static str,
    pub bark: &'static str,
}

const fn wood(
    name: &'static str,
    wood: &'static str,
    ring: &'static str,
    bark: &'static str,
) -> Wood {
    Wood {
        name,
        wood,
        ring,
        bark,
    }
}

pub const WOODS_A: &[Wood] = &[
    wood("spruce", "p wood spruce", "p wood pine", "p spruce bark"),
    wood("maple", "p wood maple", "p wood birch", "p beech grey"),
    wood("beech", "p wood beech", "p wood birch", "p beech grey"),
    wood("birch", "p wood birch", "wood", "p birch white"),
    wood("pine", "p wood pine", "p wood oak", "p pine plate"),
    wood("larch", "p wood larch", "p wood oak", "p pine grey"),
    wood("cherry", "p wood cherry", "p tone dark", "p cherry bark"),
    wood("oak", "p wood oak", "p tone dark", "p oak bark"),
    wood("dead", "p tone grey", "p tone dark", "p tone grey"),
];

pub const WOODS_B: &[Wood] = &[
    wood("pale", "p tone pale", "wood", "p beech grey"),
    wood("wood", "wood", "p wood oak", "p oak bark"),
    wood("red", "p tone red", "p tone dark", "p redwood bark"),
    wood("dark", "p tone dark", "p wide ebony", "p oak furrow"),
    wood("grey", "p tone grey", "p tone dark", "p tone grey"),
];

pub const WOODS_C: &[Wood] = &[
    wood("white", "p wide white", "p tone pale", "p birch white"),
    wood("straw", "p wide straw", "wood", "p plane cream"),
    wood("amber", "p wide amber", "p tone red", "p pine orange"),
    wood("red", "p wide red", "p tone dark", "p redwood bark"),
    wood("rose", "p wide rose", "p tone red", "p cherry bark"),
    wood("umber", "p wide umber", "p tone dark", "p oak bark"),
    wood("ebony", "p wide ebony", "p tone dark", "p oak furrow"),
    wood("olive", "p wide olive", "p wide umber", "p plane green"),
    wood("silver", "p wide silver", "p tone grey", "p beech grey"),
];

/// A log's cut end, a block of the wood and a wall of its planks.
fn wood_tile(c: &mut Canvas, w: Wood) {
    c.ground(240);
    let wrap = Wrap { around: 512.0 };
    // Planks: boards 4 high with a seam under each, and butt joints.
    for y in 0..24 {
        for x in -24..24 {
            let board = y / 5;
            let joint = (x + board * 11_i32).rem_euclid(21) == 0;
            let seam = y % 5 == 4;
            let grain = wrap.noise(
                x as f32 + 200.0 + board as f32 * 37.0,
                y as f32,
                9.0,
                1.0,
                960,
            ) > 0.7;
            let name = if grain { w.ring } else { w.wood };
            for z in -20..-17 {
                c.set(x, y, z, name);
            }
            if !joint && !seam {
                c.set(x, y, -17, name);
            }
        }
    }
    // The block: rings on top, streaks down the sides.
    for x in 2..15 {
        for y in 0..13 {
            for z in -9..4 {
                let (dx, dz) = (x as f32 - 7.0, z as f32 + 5.0);
                let ring = dx.hypot(dz)
                    + 1.3 * wrap.noise(x as f32 + 100.0, z as f32 + 40.0, 4.0, 4.0, 961);
                let streak = wrap.noise((x + z) as f32 + 100.0, y as f32, 1.0, 11.0, 962) > 0.68;
                let dark = if y == 12 {
                    ring.rem_euclid(3.0) < 1.0
                } else {
                    streak
                };
                c.set(x, y, z, if dark { w.ring } else { w.wood });
            }
        }
    }
    // The log, its end to the camera.
    for x in -20..1 {
        for y in 0..19 {
            for z in -10..7 {
                let (dx, dy) = (x as f32 + 0.5 + 9.0, y as f32 + 0.5 - 8.5);
                let r = dx.hypot(dy);
                if r > 8.8 {
                    continue;
                }
                let name = if r > 7.4 {
                    w.bark
                } else {
                    let ring =
                        r + 0.9 * wrap.noise(dx.atan2(dy) * 20.0 + 100.0, 0.0, 9.0, 1.0, 963);
                    if ring.rem_euclid(2.4) < 0.9 {
                        w.ring
                    } else {
                        w.wood
                    }
                };
                c.set(x, y, z, name);
            }
        }
    }
}

/// Every picture.
pub fn shots() -> Vec<Shot> {
    let mut shots = Vec::new();
    // Bark: a body plan a sheet, three options each shown three ways.
    let plans: [(&str, f32, [Bark; 3]); 6] = [
        (
            "smooth",
            4.5,
            [Bark::BirchDashes, Bark::BirchScars, Bark::BeechSmooth],
        ),
        (
            "ridged",
            7.0,
            [Bark::OakFurrows, Bark::OakNet, Bark::OakBlocks],
        ),
        (
            "plated",
            6.0,
            [Bark::PinePlates, Bark::SpruceScales, Bark::RedwoodFibre],
        ),
        (
            "peeling",
            6.0,
            [Bark::PlanePatches, Bark::GumStrips, Bark::CherryBands],
        ),
        (
            "palm",
            4.0,
            [Bark::PalmRings, Bark::PalmSteps, Bark::PalmDiamonds],
        ),
        (
            "jungle",
            8.0,
            [Bark::JunglePatched, Bark::JungleFlakes, Bark::JungleVines],
        ),
    ];
    for (plan, radius, barks) in plans {
        let options = ["A", "B", "C"].into_iter().zip(barks);
        for (letter, bark) in options.chain([("0", barks[0])]) {
            let modes: &[Mode] = if letter == "0" {
                &[Mode::Today]
            } else {
                &[Mode::Shape, Mode::Colour, Mode::Both]
            };
            for &mode in modes {
                let mut trunk = Trunk::new(radius, bark);
                trunk.mode = mode;
                if plan == "palm" {
                    trunk.flare = 2.0;
                }
                let buttressed = plan == "jungle" && mode != Mode::Today;
                let near = f64::from(radius) + 33.0;
                shots.push(Shot {
                    name: format!("bark-{plan}-{letter}-{}", mode.name()),
                    build: Box::new(move |c| {
                        c.ground(360);
                        trunk.draw(c);
                        if buttressed {
                            for k in 0..5 {
                                Fin {
                                    turn: k as f32 * TAU / 5.0 + 0.9,
                                    from: trunk.radius - 2.0,
                                    length: 12.0,
                                    height: 11.0,
                                    thick: 1.8,
                                    wave: 0.0,
                                }
                                .draw(c, trunk.bark);
                            }
                        }
                    }),
                    eye: [0.0, 28.0, near],
                    target: [0.0, 18.0, 0.0],
                    fov: 52.0,
                    size: (320, 480),
                    lights: if matches!(mode, Mode::Both | Mode::Today) {
                        BOTH
                    } else {
                        NOON
                    },
                });
            }
        }
    }
    // Moss over two barks.
    for (letter, moss) in ["A", "B", "C"]
        .into_iter()
        .zip([Moss::None, Moss::Foot, Moss::Side])
    {
        for (name, radius, bark) in [
            ("oak", 7.0, Bark::OakFurrows),
            ("beech", 6.0, Bark::BeechSmooth),
        ] {
            let mut trunk = Trunk::new(radius, bark);
            trunk.moss = moss;
            trunk.flare = 3.0;
            shots.push(Shot {
                name: format!("moss-{letter}-{name}"),
                build: Box::new(move |c| {
                    c.ground(360);
                    trunk.draw(c);
                }),
                eye: [0.0, 30.0, f64::from(radius) + 36.0],
                target: [0.0, 17.0, 0.0],
                fov: 54.0,
                size: (320, 480),
                lights: if name == "oak" { BOTH } else { NOON },
            });
        }
    }
    let roots_of = [
        ("flare-A", Roots::FlareEven),
        ("flare-B", Roots::FlareToes),
        ("flare-C", Roots::FlareSnaking),
        ("buttress-A", Roots::ButtressTall),
        ("buttress-B", Roots::ButtressThick),
        ("buttress-C", Roots::ButtressWavy),
        ("rock-A", Roots::RockCords),
        ("rock-B", Roots::RockWeb),
        ("rock-C", Roots::RockCracks),
    ];
    for (name, kind) in roots_of {
        let (eye, target) = if name.starts_with("buttress") {
            ([22.0, 42.0, 82.0], [0.0, 14.0, 0.0])
        } else if name.starts_with("rock") {
            ([14.0, 44.0, 70.0], [0.0, 13.0, 0.0])
        } else {
            ([12.0, 36.0, 58.0], [0.0, 7.0, 0.0])
        };
        shots.push(Shot {
            name: format!("roots-{name}"),
            build: Box::new(move |c| roots(c, kind)),
            eye,
            target,
            fov: 50.0,
            size: (520, 390),
            lights: BOTH,
        });
    }
    for (letter, shades) in
        ["A", "B", "C"]
            .into_iter()
            .zip([Shades::Tree, Shades::Clump, Shades::Light])
    {
        shots.push(Shot {
            name: format!("leaf-{letter}-one"),
            build: Box::new(move |c| {
                c.ground(360);
                crown_tree(c, [0.0, 0.0], 36.0, 34.0, 0, shades, 3);
            }),
            eye: [18.0, 30.0, 84.0],
            target: [0.0, 52.0, 0.0],
            fov: 62.0,
            size: (520, 390),
            lights: BOTH,
        });
        shots.push(Shot {
            name: format!("leaf-{letter}-grove"),
            build: Box::new(move |c| {
                c.ground(480);
                let trees = [
                    ([-120.0, -30.0], 40.0, 34.0, 1),
                    ([-55.0, 5.0], 36.0, 36.0, 0),
                    ([8.0, -45.0], 52.0, 38.0, 2),
                    ([66.0, 8.0], 34.0, 32.0, 1),
                    ([128.0, -25.0], 46.0, 37.0, 0),
                    ([-30.0, -130.0], 50.0, 40.0, 2),
                    ([80.0, -125.0], 48.0, 40.0, 1),
                ];
                for (n, (at, trunk, spread, base)) in trees.into_iter().enumerate() {
                    crown_tree(c, at, trunk, spread, base, shades, 11 + n as i32);
                }
            }),
            eye: [0.0, 34.0, 215.0],
            target: [0.0, 55.0, -20.0],
            fov: 48.0,
            size: (520, 390),
            lights: BOTH,
        });
    }
    for (option, woods) in [("A", WOODS_A), ("B", WOODS_B), ("C", WOODS_C)] {
        for &w in woods {
            shots.push(Shot {
                name: format!("wood-{option}-{}", w.name),
                build: Box::new(move |c| wood_tile(c, w)),
                eye: [8.0, 25.0, 48.0],
                target: [-3.0, 9.0, -6.0],
                fov: 38.0,
                size: (320, 300),
                lights: BOTH,
            });
        }
    }
    shots
}
