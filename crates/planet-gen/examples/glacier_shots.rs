//! Pictures of the Glaciers' surface in real Voxels (#418 slice 3b): a CPU ray cast through the
//! Planet's bricks, at the level a pixel is wide, with one sun and its shadows. The places are
//! found on the first run and written to `SHOTS_FILE`, so that a second run (another branch's
//! build) draws the same cameras.
//!
//! `cargo run --release -p planet-gen --example glacier_shots -- OUT_DIR SHOTS_FILE SEED`
//! (seed in hex). Writes `NAME.ppm` for each shot, without captions.

// A picture, not generator output.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use brick_store::{Brick, BrickCoord, Material, VOXELS_PER_METRE, VoxelCoord, WATER_MATERIAL};
use materials::MaterialTable;
use planet_gen::planet::{PictureGround, Planet, tangents};
use planet_gen::world_map::{
    ELEVATION_UNITS_PER_METRE, WorldMap, cache, routing::NO_LAKE, scaling,
};

const SIZE: u32 = 4096;
const RADIUS_KM: u32 = 100;
/// The coarsest level a ray reads.
const COARSEST: i32 = 7;
/// The sun's height over the horizon, in degrees.
const SUN_DEGREES: f64 = 38.0;

type V3 = [f64; 3];

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: V3, s: f64) -> V3 {
    a.map(|c| c * s)
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm(a: V3) -> V3 {
    scale(a, 1.0 / dot(a, a).sqrt().max(1e-12))
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// One camera: eye and target in Voxels from the Planet's centre.
#[derive(Clone)]
struct Shot {
    name: String,
    eye: V3,
    target: V3,
    fov: f64,
    width: usize,
    height: usize,
}

impl Shot {
    fn line(&self) -> String {
        let [a, b, c] = self.eye;
        let [d, e, f] = self.target;
        format!(
            "{} {a} {b} {c} {d} {e} {f} {} {} {}",
            self.name, self.fov, self.width, self.height
        )
    }

    fn parse(line: &str) -> Shot {
        let mut parts = line.split_whitespace();
        let name = parts.next().expect("a name").to_string();
        let v: Vec<f64> = parts.map(|p| p.parse().expect("a number")).collect();
        Shot {
            name,
            eye: [v[0], v[1], v[2]],
            target: [v[3], v[4], v[5]],
            fov: v[6],
            width: v[7] as usize,
            height: v[8] as usize,
        }
    }
}

/// Bricks as one thread has read them.
struct Bricks<'a> {
    planet: &'a Planet,
    held: HashMap<(i32, BrickCoord), Brick>,
}

struct Hit {
    t: f64,
    level: i32,
    cell: [i32; 3],
    face: usize,
    material: Material,
}

impl<'a> Bricks<'a> {
    fn new(planet: &'a Planet) -> Self {
        Bricks {
            planet,
            held: HashMap::new(),
        }
    }

    fn brick(&mut self, level: i32, coord: BrickCoord) -> &Brick {
        let planet = self.planet;
        self.held.entry((level, coord)).or_insert_with(|| {
            if level == 0 {
                planet.brick(coord)
            } else {
                planet.coarse_brick(level as usize, coord)
            }
        })
    }

    fn at(&mut self, level: i32, cell: [i32; 3]) -> Option<Material> {
        let voxel = VoxelCoord(cell);
        self.brick(level, voxel.brick()).get(voxel.local())
    }

    /// The first solid Voxel along the ray, each place read at the level that is `spread` times
    /// its distance wide (at least `least`).
    fn cast(&mut self, from: V3, dir: V3, max: f64, spread: f64, least: f64) -> Option<Hit> {
        let top = f64::from(self.planet.max_radius());
        let mut t = 0.0;
        let mut face = 0;
        while t < max {
            let p = add(from, scale(dir, t));
            if dot(p, p) > top * top && dot(p, dir) > 0.0 {
                return None;
            }
            let wide = (t * spread).max(least);
            let level = (wide.log2().floor() as i32).clamp(0, COARSEST);
            let size = f64::from(1u32 << level);
            let cell = p.map(|c| (c / size).floor() as i32);
            let voxel = VoxelCoord(cell);
            let brick = self.brick(level, voxel.brick());
            let step = if brick.is_air() {
                size * 8.0
            } else {
                if let Some(material) = brick.get(voxel.local()) {
                    return Some(Hit {
                        t,
                        level,
                        cell,
                        face,
                        material,
                    });
                }
                size
            };
            // To the nearest face of the cell (or of the brick) that the ray leaves by.
            let mut next = f64::INFINITY;
            for a in 0..3 {
                if dir[a].abs() < 1e-12 {
                    continue;
                }
                let low = (p[a] / step).floor() * step;
                let edge = if dir[a] > 0.0 { low + step } else { low };
                let to = (edge - p[a]) / dir[a];
                if to < next {
                    next = to;
                    face = a;
                }
            }
            t += next.max(0.0) + 1e-3;
        }
        None
    }

    /// The way out of the solid around a Voxel: from the air near it, and the share of solid.
    fn open(&mut self, level: i32, cell: [i32; 3]) -> (V3, f64) {
        let mut out = [0.0; 3];
        let mut solid = 0;
        for x in -3..=3i32 {
            for y in -3..=3i32 {
                for z in -3..=3i32 {
                    if self
                        .at(level, [cell[0] + x, cell[1] + y, cell[2] + z])
                        .is_some()
                    {
                        solid += 1;
                        out = sub(out, [f64::from(x), f64::from(y), f64::from(z)]);
                    }
                }
            }
        }
        (out, f64::from(solid) / 343.0)
    }
}

fn colour(material: Material) -> V3 {
    if material == WATER_MATERIAL {
        return [0.02, 0.10, 0.17];
    }
    MaterialTable::built_in()
        .get(material)
        .map_or([0.5, 0.0, 0.5], |d| d.colour.map(f64::from))
}

fn srgb(linear: f64) -> u8 {
    (linear.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8
}

fn draw(planet: &Planet, shot: &Shot) -> Vec<[u8; 3]> {
    let (w, h) = (shot.width, shot.height);
    let up = norm(shot.eye);
    let forward = norm(sub(shot.target, shot.eye));
    let right = if dot(forward, up).abs() > 0.999 {
        tangents(up).0
    } else {
        norm(cross(forward, up))
    };
    let above = norm(cross(right, forward));
    let tan_v = (0.5 * shot.fov.to_radians()).tan();
    let aspect = w as f64 / h as f64;
    let spread = 2.0 * tan_v / h as f64;
    let (a, b) = tangents(up);
    let flat = norm(add(a, scale(b, 0.6)));
    let (sin, cos) = SUN_DEGREES.to_radians().sin_cos();
    let sun = norm(add(scale(up, sin), scale(flat, cos)));
    let sky_low = [0.55, 0.64, 0.76];
    let mut pixels = vec![[0u8; 3]; w * h];
    machine::par_chunks(&mut pixels, 8 * w, machine::threads(), |from, chunk| {
        let mut bricks = Bricks::new(planet);
        for (offset, slot) in (from..).zip(chunk.iter_mut()) {
            let x = ((offset % w) as f64 + 0.5) / w as f64 * 2.0 - 1.0;
            let y = 1.0 - ((offset / w) as f64 + 0.5) / h as f64 * 2.0;
            let dir = norm(add(
                forward,
                add(scale(right, x * tan_v * aspect), scale(above, y * tan_v)),
            ));
            let max = 8000.0 * VOXELS_PER_METRE;
            let colour = match bricks.cast(shot.eye, dir, max, spread, 1.0) {
                None => sky_low,
                Some(hit) => {
                    let size = f64::from(1u32 << hit.level);
                    let (out, share) = bricks.open(hit.level, hit.cell);
                    let mut face = [0.0; 3];
                    face[hit.face] = -dir[hit.face].signum();
                    let normal = norm(add(norm(out), scale(face, 0.35)));
                    let at = add(shot.eye, scale(dir, hit.t));
                    let start = add(at, add(scale(face, 0.05 * size), scale(sun, 0.05 * size)));
                    let lit = dot(normal, sun).max(0.0);
                    let shadowed = lit > 0.0
                        && bricks
                            .cast(start, sun, 250.0 * VOXELS_PER_METRE, 0.004, size)
                            .is_some();
                    let ambient = (1.0 - (share - 0.45).max(0.0) * 1.6).clamp(0.25, 1.0);
                    // Deep under the ice's top, as in a crevasse, the sky is hidden.
                    let mut hidden = 0;
                    for k in [8.0f64, 24.0, 64.0, 140.0] {
                        let p = add(at, scale(up, k.max(2.0 * size)));
                        let cell = p.map(|c| (c / size).floor() as i32);
                        hidden += i32::from(bricks.at(hit.level, cell).is_some());
                    }
                    let ambient = ambient * (1.0 - 0.12 * f64::from(hidden));
                    let direct = if shadowed { 0.0 } else { lit };
                    let base = self::colour(hit.material);
                    let light = [
                        1.05 * direct + 0.42 * ambient,
                        1.00 * direct + 0.48 * ambient,
                        0.92 * direct + 0.60 * ambient,
                    ];
                    let haze = (hit.t / (9000.0 * VOXELS_PER_METRE)).clamp(0.0, 0.8);
                    std::array::from_fn(|k| base[k] * light[k] * (1.0 - haze) + sky_low[k] * haze)
                }
            };
            *slot = colour.map(srgb);
        }
    });
    pixels
}

fn write_ppm(path: &Path, pixels: &[[u8; 3]], w: usize, h: usize) {
    let mut file = std::fs::File::create(path).expect("create picture");
    write!(file, "P6\n{w} {h}\n255\n").expect("write");
    file.write_all(&pixels.concat()).expect("write");
    println!("wrote {}", path.display());
}

/// One place on a Glacier, as sampled.
#[derive(Clone, Copy)]
struct Sample {
    dir: V3,
    ground_m: f64,
    ice_m: f64,
    top: Material,
    crevasse: bool,
    water: bool,
}

/// Places looked at one at a time, with the bricks read so far.
struct Scout<'a> {
    planet: &'a Planet,
    bricks: Bricks<'a>,
    cache: PictureGround,
}

impl<'a> Scout<'a> {
    fn new(planet: &'a Planet) -> Self {
        Scout {
            planet,
            bricks: Bricks::new(planet),
            cache: PictureGround::default(),
        }
    }

    fn point(&self, dir: V3, metres: f64) -> V3 {
        scale(dir, self.planet.sea_radius() + metres * VOXELS_PER_METRE)
    }

    fn voxel(&mut self, dir: V3, metres: f64) -> Option<Material> {
        let p = self.point(dir, metres);
        self.bricks.at(0, p.map(|c| c.floor() as i32))
    }

    /// The height of the top solid Voxel at `dir`, looking down from `from` metres.
    fn surface(&mut self, dir: V3, from: f64) -> (f64, Material) {
        let mut at = from;
        for _ in 0..300 {
            if let Some(material) = self.voxel(dir, at) {
                return (at, material);
            }
            at -= 0.1;
        }
        (at, Material(0))
    }

    fn sample(&mut self, dir: V3) -> Sample {
        let map = self.planet.map();
        let ice_m = map.fields_at(dir).ice / VOXELS_PER_METRE;
        let ground_m = self.planet.ground_height_cached(dir, &mut self.cache) / VOXELS_PER_METRE;
        let (face, i, j) = map.locate(dir);
        let texel = map.texel(face, i, j);
        let iced = ice_m > ground_m + 3.0;
        let top = if iced {
            self.surface(dir, ice_m + 1.0).1
        } else {
            Material(0)
        };
        Sample {
            dir,
            ground_m,
            ice_m,
            top,
            crevasse: ice_m > ground_m + 12.0 && self.voxel(dir, ice_m - 2.0).is_none(),
            water: texel.lake != NO_LAKE || texel.elevation < 0,
        }
    }
}

/// The Glaciers as connected pieces of iced texels, the largest first, each as `(face, i, j)`.
fn pieces(map: &WorldMap) -> Vec<Vec<(usize, u32, u32)>> {
    let mut ice: Vec<(usize, u32, u32)> = map
        .glaciers()
        .texels()
        .filter(|&(face, i, j, top)| top > map.texel(face, i, j).elevation)
        .map(|(face, i, j, _)| (face, i, j))
        .collect();
    ice.sort_unstable();
    let mut seen = vec![false; ice.len()];
    let mut out = Vec::new();
    for first in 0..ice.len() {
        if std::mem::replace(&mut seen[first], true) {
            continue;
        }
        let mut piece = vec![ice[first]];
        let mut next = 0;
        while next < piece.len() {
            let (face, i, j) = piece[next];
            next += 1;
            for slot in 0..8 {
                if let Some(other) = map.neighbour8(face, i, j, slot)
                    && let Ok(at) = ice.binary_search(&other)
                    && !std::mem::replace(&mut seen[at], true)
                {
                    piece.push(ice[at]);
                }
            }
        }
        out.push(piece);
    }
    out.sort_by_key(|p| (std::cmp::Reverse(p.len()), p[0]));
    out
}

/// `dir` moved `metres` along the unit way `way` over the sphere.
fn moved(planet: &Planet, dir: V3, way: V3, metres: f64) -> V3 {
    norm(add(
        dir,
        scale(way, metres * VOXELS_PER_METRE / planet.sea_radius()),
    ))
}

/// The unit way over the sphere at `from` toward `to`.
fn toward(from: V3, to: V3) -> V3 {
    let d = sub(to, from);
    norm(sub(d, scale(from, dot(d, from))))
}

fn mean_dir(list: &[V3]) -> V3 {
    norm(list.iter().fold([0.0; 3], |s, &d| add(s, d)))
}

#[allow(clippy::too_many_lines)]
fn pick(planet: &Planet) -> Vec<Shot> {
    let map = planet.map();
    let mut scout = Scout::new(planet);
    let radius_m = planet.sea_radius() / VOXELS_PER_METRE;
    let apart = |a: V3, b: V3| dot(sub(a, b), sub(a, b)).sqrt() * radius_m;
    let direction = |&(f, i, j): &(usize, u32, u32)| norm(map.texel_direction(f, i, j));
    let all = pieces(map);
    let wet = |&(f, i, j): &(usize, u32, u32)| {
        let t = map.texel(f, i, j);
        t.lake != NO_LAKE || t.elevation < 0
    };
    let ground = |&(f, i, j): &(usize, u32, u32)| {
        f64::from(map.texel(f, i, j).elevation) / f64::from(ELEVATION_UNITS_PER_METRE)
    };
    let mut shots = Vec::new();
    let mut shot = |name: &str, eye: V3, target: V3, fov: f64, width: usize, height: usize| {
        shots.push(Shot {
            name: name.to_string(),
            eye,
            target,
            fov,
            width,
            height,
        });
    };

    // Samples of the larger Glaciers, 13 m apart.
    let mut sampled: Vec<Vec<Sample>> = Vec::new();
    for piece in all.iter().filter(|p| p.len() > 300).take(10) {
        let mut dirs = Vec::new();
        for cell in piece {
            let d = direction(cell);
            let (a, b) = tangents(d);
            for x in -1..=1 {
                for y in -1..=1 {
                    let d = moved(
                        planet,
                        moved(planet, d, a, 13.0 * f64::from(x)),
                        b,
                        13.0 * f64::from(y),
                    );
                    dirs.push(d);
                }
            }
        }
        let empty = Sample {
            dir: [0.0; 3],
            ground_m: 0.0,
            ice_m: 0.0,
            top: Material(0),
            crevasse: false,
            water: false,
        };
        let mut list = vec![empty; dirs.len()];
        machine::par_chunks(&mut list, 256, machine::threads(), |from, chunk| {
            let mut scout = Scout::new(planet);
            for (slot, &dir) in chunk.iter_mut().zip(&dirs[from..]) {
                *slot = scout.sample(dir);
            }
        });
        println!("sampled a Glacier of {} texels", piece.len());
        sampled.push(list);
    }
    // The window that shows the most: snow, bare ice, rubble and crevasses together.
    let mut best: Option<(f64, usize, V3)> = None;
    for (n, list) in sampled.iter().enumerate() {
        for centre in list.iter().step_by(97) {
            let (mut snow, mut ice, mut rubble, mut gaps) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
            for s in list {
                if apart(s.dir, centre.dir) > 420.0 {
                    continue;
                }
                match s.top.0 {
                    214 => ice += 1.0,
                    213 => rubble += 1.0,
                    0 => {}
                    _ => snow += 1.0,
                }
                gaps += f64::from(u8::from(s.crevasse));
            }
            let score = snow.min(ice) + 2.0 * rubble.min(400.0) + 12.0 * gaps.min(150.0);
            if best.is_none_or(|b| score > b.0) {
                best = Some((score, n, centre.dir));
            }
        }
    }
    let (_, n, middle) = best.expect("a large Glacier");
    let list = &sampled[n];
    // Down the Glacier: from the high samples near the window to the low ones.
    let near: Vec<&Sample> = list
        .iter()
        .filter(|s| s.top.0 != 0 && apart(s.dir, middle) < 500.0)
        .collect();
    let mean = near.iter().map(|s| s.ice_m).sum::<f64>() / near.len() as f64;
    let high = mean_dir(
        &near
            .iter()
            .filter(|s| s.ice_m > mean)
            .map(|s| s.dir)
            .collect::<Vec<_>>(),
    );
    let low = mean_dir(
        &near
            .iter()
            .filter(|s| s.ice_m <= mean)
            .map(|s| s.dir)
            .collect::<Vec<_>>(),
    );
    let down = toward(high, low);
    let surface_m = scout.sample(middle).ice_m;
    let sea = planet.sea_radius();
    let over = |dir: V3, m: f64| scale(dir, sea + m * VOXELS_PER_METRE);
    shot(
        "above",
        over(moved(planet, middle, down, 380.0), surface_m + 900.0),
        over(moved(planet, middle, down, -40.0), surface_m),
        52.0,
        1600,
        1100,
    );
    // The crevasse with the thickest ice under it in that window, or anywhere sampled.
    let gap = sampled
        .iter()
        .flatten()
        .filter(|s| s.crevasse && !s.water)
        .min_by(|a, b| apart(a.dir, middle).total_cmp(&apart(b.dir, middle)))
        .copied()
        .expect("a crevasse");
    // Across it: the direction in which the gap is narrowest at 1 m under the top.
    let (a, b) = tangents(gap.dir);
    let under = gap.ice_m - 2.0;
    let reach = |scout: &mut Scout<'_>, way: V3| {
        let mut m = 0.0;
        while m < 30.0 && scout.voxel(moved(planet, gap.dir, way, m), under).is_none() {
            m += 0.05;
        }
        m
    };
    let mut across = (f64::INFINITY, a, 0.0, 0.0);
    for k in 0..36 {
        let (sin, cos) = (f64::from(k) * std::f64::consts::PI / 36.0).sin_cos();
        let way = norm(add(scale(a, cos), scale(b, sin)));
        let (one, other) = (reach(&mut scout, way), reach(&mut scout, scale(way, -1.0)));
        if one + other < across.0 {
            across = (one + other, way, one, other);
        }
    }
    let (width, way, one, other) = across;
    let centre = moved(planet, gap.dir, way, 0.5 * (one - other));
    let along = norm(cross(centre, way));
    let mut bottom = gap.ice_m - 2.0;
    while bottom > gap.ground_m && scout.voxel(centre, bottom).is_none() {
        bottom -= 0.1;
    }
    let lip = scout
        .surface(
            moved(planet, centre, way, 0.5 * width + 0.4),
            gap.ice_m + 3.0,
        )
        .0;
    println!(
        "crevasse: {width:.2} m wide 2 m under the top, {:.1} m deep, ice {:.0} m thick",
        lip - bottom,
        gap.ice_m - gap.ground_m
    );
    // Standing at the lip, a little along it, looking down into it.
    let stand = moved(
        planet,
        moved(planet, centre, way, 0.5 * width + 0.5),
        along,
        -1.5,
    );
    shot(
        "crevasse-edge",
        over(stand, lip + 1.7),
        over(moved(planet, centre, along, 2.0), lip - 4.0),
        75.0,
        1200,
        900,
    );
    shot(
        "crevasse-group",
        over(moved(planet, centre, way, 22.0), lip + 24.0),
        over(moved(planet, centre, way, -2.0), lip - 2.0),
        62.0,
        1200,
        900,
    );

    // The tongue of that Glacier from down its valley.
    let piece = all
        .iter()
        .filter(|p| p.len() > 300)
        .nth(n)
        .expect("the piece");
    let tongue = piece
        .iter()
        .filter(|c| !wet(c))
        .min_by(|a, b| ground(a).total_cmp(&ground(b)))
        .expect("a tongue");
    let foot = direction(tongue);
    let up_ice = mean_dir(
        &piece
            .iter()
            .map(direction)
            .filter(|&d| apart(d, foot) < 900.0)
            .collect::<Vec<_>>(),
    );
    let way = toward(foot, up_ice);
    let eye = moved(planet, foot, way, -550.0);
    let eye_ground = scout.sample(eye).ground_m.max(ground(tongue));
    shot(
        "tongue",
        over(eye, eye_ground + 130.0),
        over(moved(planet, foot, way, 350.0), ground(tongue) + 40.0),
        55.0,
        1400,
        900,
    );

    // A front at water: a small Glacier with many wet texels.
    let water = all
        .iter()
        .filter(|p| p.len() < 3000)
        .max_by_key(|p| p.iter().filter(|c| wet(c)).count());
    if let Some(piece) = water {
        let cells: Vec<V3> = piece.iter().filter(|c| wet(c)).map(direction).collect();
        if let Some(&first) = cells.get(cells.len() / 2) {
            let front: Vec<V3> = cells
                .iter()
                .copied()
                .filter(|&d| apart(d, first) < 250.0)
                .collect();
            let front = mean_dir(&front);
            let inland = mean_dir(
                &piece
                    .iter()
                    .filter(|c| !wet(c))
                    .map(direction)
                    .filter(|&d| apart(d, front) < 900.0)
                    .collect::<Vec<_>>(),
            );
            let out = scale(toward(front, inland), -1.0);
            let water_m = scout.surface(moved(planet, front, out, 420.0), 120.0).0;
            shot(
                "front-water",
                over(moved(planet, front, out, 420.0), water_m + 45.0),
                over(front, water_m + 12.0),
                52.0,
                1400,
                800,
            );
        }
    }

    // Where two Glaciers join: the highest rubble with ice far to each side.
    let mut junction: Option<Sample> = None;
    for list in &sampled {
        for s in list.iter().filter(|s| s.top.0 == 213 && !s.water) {
            if junction.is_some_and(|j| j.ice_m >= s.ice_m) {
                continue;
            }
            let (a, b) = tangents(s.dir);
            let inside = [(a, 110.0), (a, -110.0), (b, 110.0), (b, -110.0)]
                .iter()
                .all(|&(w, m)| {
                    let t = scout.sample(moved(planet, s.dir, w, m));
                    t.ice_m > t.ground_m + 8.0
                });
            if inside {
                junction = Some(*s);
            }
        }
    }
    if let Some(j) = junction {
        // Down ice: where the surface falls most over 150 m.
        let (a, b) = tangents(j.dir);
        let fall =
            |scout: &mut Scout<'_>, w: V3| scout.sample(moved(planet, j.dir, w, 150.0)).ice_m;
        let mut down = (f64::INFINITY, a);
        for k in 0..16 {
            let (sin, cos) = (f64::from(k) * std::f64::consts::TAU / 16.0).sin_cos();
            let w = norm(add(scale(a, cos), scale(b, sin)));
            let h = fall(&mut scout, w);
            if h > j.ice_m - 80.0 && h < down.0 {
                down = (h, w);
            }
        }
        shot(
            "junction",
            over(moved(planet, j.dir, down.1, 420.0), j.ice_m + 420.0),
            over(moved(planet, j.dir, down.1, -100.0), j.ice_m),
            55.0,
            1400,
            1000,
        );
    } else {
        println!("no junction found");
    }

    // Three small high Glaciers in bowls.
    let texel_m = f64::from(map.radius()) / VOXELS_PER_METRE * std::f64::consts::FRAC_PI_2
        / f64::from(map.size());
    let mut small: Vec<(f64, V3, V3, V3)> = Vec::new();
    for piece in &all {
        let area = piece.len() as f64 * texel_m * texel_m / 1e6;
        if !(0.02..0.2).contains(&area) || piece.iter().any(&wet) {
            continue;
        }
        let head = piece
            .iter()
            .max_by(|a, b| ground(a).total_cmp(&ground(b)))
            .expect("texels");
        let foot = piece
            .iter()
            .min_by(|a, b| ground(a).total_cmp(&ground(b)))
            .expect("texels");
        let middle = mean_dir(&piece.iter().map(direction).collect::<Vec<_>>());
        let (head_d, foot_d) = (direction(head), direction(foot));
        // A cirque's: a wall rises over its head.
        let way = toward(foot_d, head_d);
        let wall = scout.sample(moved(planet, head_d, way, 200.0)).ground_m - ground(head);
        if wall < 40.0 || apart(head_d, foot_d) > 500.0 {
            continue;
        }
        small.push((wall + ground(head) / 20.0, middle, head_d, foot_d));
    }
    println!("{} small Glaciers in bowls", small.len());
    small.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut chosen: Vec<V3> = Vec::new();
    for &(_, middle, head, foot) in &small {
        if chosen.iter().any(|&c| apart(c, middle) < 3000.0) {
            continue;
        }
        let s = scout.sample(middle);
        if s.ice_m <= s.ground_m + 3.0 {
            continue;
        }
        chosen.push(middle);
        let out = toward(head, foot);
        let eye = moved(planet, middle, out, 520.0);
        let eye_ground = scout.sample(eye).ground_m;
        shot(
            &format!("cirque-{}", chosen.len()),
            over(eye, eye_ground.max(s.ice_m) + 230.0),
            over(middle, s.ice_m),
            52.0,
            600,
            600,
        );
        if chosen.len() == 3 {
            break;
        }
    }
    shots
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().expect("OUT_DIR"));
    let file = PathBuf::from(args.next().expect("SHOTS_FILE"));
    let seed = args.next().expect("SEED");
    let seed = u64::from_str_radix(seed.trim_start_matches("0x"), 16).expect("a seed in hex");
    std::fs::create_dir_all(&out).expect("OUT_DIR");
    let radius = scaling::radius_voxels(RADIUS_KM);
    // The map the client keeps too, so a second run is quick (`BHAYANAK_CACHE_DIR`).
    let map = cache::load_or_build(
        cache::default_dir().as_deref(),
        seed,
        SIZE,
        radius,
        machine::threads(),
    )
    .map;
    let planet = Planet::new(map).without_plants();
    let shots: Vec<Shot> = match std::fs::read_to_string(&file) {
        Ok(text) => text.lines().map(Shot::parse).collect(),
        Err(_) => {
            let shots = pick(&planet);
            let lines: Vec<String> = shots.iter().map(Shot::line).collect();
            std::fs::write(&file, lines.join("\n")).expect("SHOTS_FILE");
            shots
        }
    };
    for shot in &shots {
        let started = std::time::Instant::now();
        let pixels = draw(&planet, shot);
        write_ppm(
            &out.join(format!("{}.ppm", shot.name)),
            &pixels,
            shot.width,
            shot.height,
        );
        println!("{} in {:.0}s", shot.name, started.elapsed().as_secs_f64());
    }
}
