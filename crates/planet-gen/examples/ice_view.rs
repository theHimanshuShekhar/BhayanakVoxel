//! Pictures and counts of the past ice age's carving (#418 slice 2a): for each seed, the home
//! map is built with and without it, the lakes are counted in both, and an icy mountain Province
//! is drawn before and after as a hill-shaded map window. With `--ground`, the first seed also
//! gets ground views (the real per-brick heights) along a carved valley, into a cirque and across
//! a scoured lake, and `section.csv`, a cross-section of the valley.
//!
//! `cargo run --release -p planet-gen --example ice_view -- OUT_DIR [--size N] [--ground] SEED...`

// The view's colours, camera and text are a picture, not generator output.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
// A view is a name and the few numbers that place its camera.
#![allow(clippy::type_complexity)]

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use brick_store::VOXELS_PER_METRE;
use planet_gen::planet::{PictureGround, Planet, tangents};
use planet_gen::provinces::ProvinceKind;
use planet_gen::world_map::routing::{NO_LAKE, NO_RECEIVER};
use planet_gen::world_map::{ELEVATION_UNITS_PER_METRE, Texel, WorldMap, scaling};

const RADIUS_KM: u32 = 100;
/// The side of the map windows, in metres.
const MAP_WINDOW_M: f64 = 14_000.0;
const MAP_PANEL: usize = 800;
/// The ground views' patch of ground and its grid.
const WINDOW_M: f64 = 4000.0;
const HALF_M: f64 = WINDOW_M / 2.0;
const GRID: usize = 1025;
const GRID_STEP_M: f64 = WINDOW_M / (GRID - 1) as f64;
const GROUND_W: usize = 800;
const GROUND_H: usize = 500;
const LABEL_H: usize = 28;
const FOV_DEG: f64 = 55.0;
const SUN: [f64; 3] = [-0.55, 0.62, 0.56];
const HORIZON: [f64; 3] = [0.78, 0.84, 0.88];
const ZENITH: [f64; 3] = [0.40, 0.58, 0.80];

type V3 = [f64; 3];

fn norm(v: V3) -> V3 {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 0.0 { v.map(|c| c / l) } else { v }
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn mix(a: V3, b: V3, t: f64) -> V3 {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

fn metres(units: i16) -> f64 {
    f64::from(units) / f64::from(ELEVATION_UNITS_PER_METRE)
}

/// A texel as its place on a map of `size` texels a face.
#[derive(Clone, Copy)]
struct Flat {
    size: usize,
}

impl Flat {
    fn index(self, face: usize, i: u32, j: u32) -> usize {
        (face * self.size + j as usize) * self.size + i as usize
    }

    fn split(self, k: usize) -> (usize, u32, u32) {
        let (face, rest) = (k / (self.size * self.size), k % (self.size * self.size));
        (face, (rest % self.size) as u32, (rest / self.size) as u32)
    }
}

/// The lake bodies: texels under a lake that touch at the same level, as their texels.
fn lake_bodies(map: &WorldMap, texels: &[Texel]) -> Vec<Vec<u32>> {
    let flat = Flat {
        size: map.size() as usize,
    };
    let mut parent: Vec<u32> = (0..texels.len() as u32).collect();
    fn root(parent: &mut [u32], mut k: u32) -> u32 {
        while parent[k as usize] != k {
            parent[k as usize] = parent[parent[k as usize] as usize];
            k = parent[k as usize];
        }
        k
    }
    for k in 0..texels.len() {
        if texels[k].lake == NO_LAKE {
            continue;
        }
        let (face, i, j) = flat.split(k);
        for slot in 0..8 {
            if let Some((f, a, b)) = map.neighbour8(face, i, j, slot) {
                let other = flat.index(f, a, b);
                if texels[other].lake == texels[k].lake {
                    let (x, y) = (root(&mut parent, k as u32), root(&mut parent, other as u32));
                    parent[x.max(y) as usize] = x.min(y);
                }
            }
        }
    }
    let mut bodies = BTreeMap::<u32, Vec<u32>>::new();
    for (k, texel) in texels.iter().enumerate() {
        if texel.lake != NO_LAKE {
            bodies
                .entry(root(&mut parent, k as u32))
                .or_default()
                .push(k as u32);
        }
    }
    bodies.into_values().collect()
}

/// The kinds of Province that the ice carved most (`provinces.toml`'s `past_ice`).
fn icy(kind: ProvinceKind) -> bool {
    matches!(
        kind,
        ProvinceKind::Alpine | ProvinceKind::Fjordland | ProvinceKind::HighlandMoor
    )
}

struct Built {
    map: WorldMap,
    texels: Vec<Texel>,
}

fn all_texels(map: &WorldMap) -> Vec<Texel> {
    let count = 6 * (map.size() as usize).pow(2);
    let mut texels = vec![map.texel_at(0); count];
    machine::par_fill(&mut texels, 1 << 14, machine::threads(), |k| {
        map.texel_at(k)
    });
    texels
}

fn build(seed: u64, size: u32, ice: bool) -> Built {
    let radius = scaling::radius_voxels(RADIUS_KM);
    let started = Instant::now();
    let (map, times) = if ice {
        WorldMap::with_climate_plan(
            seed,
            size,
            radius,
            machine::threads(),
            planet_gen::world_map::ClimateGridPlan::for_radius(radius),
        )
    } else {
        WorldMap::without_past_ice(seed, size, radius, machine::threads())
    };
    println!(
        "seed {seed:#x} {}: built in {:.0}s (stream {:.0}s, ice {:.1}s, thermal {:.0}s, lakes {:.0}s); \
         ice lowered {} texels, {} cirques",
        if ice { "with ice" } else { "without ice" },
        started.elapsed().as_secs_f64(),
        times.stream.as_secs_f64(),
        times.ice.as_secs_f64(),
        times.erode.as_secs_f64(),
        times.lakes.as_secs_f64(),
        times.ice_carved,
        times.ice_cirques,
    );
    let texels = all_texels(&map);
    Built { map, texels }
}

fn report_lakes(seed: u64, built: &Built, label: &str) -> Vec<Vec<u32>> {
    let flat = Flat {
        size: built.map.size() as usize,
    };
    let bodies = lake_bodies(&built.map, &built.texels);
    let mut in_icy = 0usize;
    let mut icy_texels = 0usize;
    for body in &bodies {
        let (face, i, j) = flat.split(body[0] as usize);
        if icy(built.map.province_at(built.map.texel_direction(face, i, j))) {
            in_icy += 1;
            icy_texels += body.len();
        }
    }
    let lake_texels: usize = bodies.iter().map(Vec::len).sum();
    println!(
        "seed {seed:#x} {label}: {} lakes ({lake_texels} texels); in alpine, fjordland and moor \
         Provinces {in_icy} lakes ({icy_texels} texels)",
        bodies.len()
    );
    bodies
}

/// Writes panels side by side with a label over each.
fn write_panels(path: &Path, panels: &[Vec<[u8; 3]>], w: usize, h: usize, labels: &[&str]) {
    let width = w * panels.len();
    let height = h + LABEL_H;
    let mut pixels = vec![[22u8, 24, 28]; width * height];
    for (k, panel) in panels.iter().enumerate() {
        for py in 0..h {
            for px in 0..w {
                pixels[(py + LABEL_H) * width + k * w + px] = panel[py * w + px];
            }
        }
        if k > 0 {
            for py in 0..height {
                pixels[py * width + k * w] = [240, 240, 240];
            }
        }
        // The labels: a 5x7 font of the letters of "before" and "after".
        let scale = 3;
        let text = labels[k];
        let left = k * w + (w - text.len() * 6 * scale) / 2;
        for (c, ch) in text.chars().enumerate() {
            for (ry, bits) in glyph(ch).iter().enumerate() {
                for rx in 0..5 {
                    if bits & (1 << (4 - rx)) != 0 {
                        for sy in 0..scale {
                            for sx in 0..scale {
                                let x = left + c * 6 * scale + rx * scale + sx;
                                let y = 4 + ry * scale + sy;
                                pixels[y * width + x] = [238, 238, 240];
                            }
                        }
                    }
                }
            }
        }
    }
    let file = BufWriter::new(File::create(path).expect("create picture"));
    let mut encoder = png::Encoder::new(file, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    encoder
        .write_header()
        .expect("png header")
        .write_image_data(&pixels.concat())
        .expect("png data");
    println!("wrote {}", path.display());
}

fn glyph(ch: char) -> [u8; 7] {
    match ch {
        'a' => [0, 0, 0b01110, 0b00001, 0b01111, 0b10001, 0b01111],
        'b' => [
            0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b11110,
        ],
        'e' => [0, 0, 0b01110, 0b10001, 0b11111, 0b10000, 0b01110],
        'f' => [
            0b00110, 0b01001, 0b01000, 0b11100, 0b01000, 0b01000, 0b01000,
        ],
        'o' => [0, 0, 0b01110, 0b10001, 0b10001, 0b10001, 0b01110],
        'r' => [0, 0, 0b10110, 0b11001, 0b10000, 0b10000, 0b10000],
        't' => [
            0b01000, 0b01000, 0b11100, 0b01000, 0b01000, 0b01001, 0b00110,
        ],
        _ => [0; 7],
    }
}

/// The ground's colour by height above the sea, grey rock where it is steep and snow high up.
fn ground_color(height_m: f64, slope: f64) -> V3 {
    let green = [0.34, 0.47, 0.27];
    let tan = [0.62, 0.55, 0.36];
    let brown = [0.52, 0.40, 0.29];
    let high = [0.66, 0.66, 0.66];
    let snow = [0.93, 0.93, 0.95];
    let base = if height_m <= 200.0 {
        green
    } else if height_m <= 900.0 {
        mix(green, tan, (height_m - 200.0) / 700.0)
    } else if height_m <= 1700.0 {
        mix(tan, brown, (height_m - 900.0) / 800.0)
    } else if height_m <= 2500.0 {
        mix(brown, high, (height_m - 1700.0) / 800.0)
    } else {
        mix(high, snow, (height_m - 2500.0) / 800.0)
    };
    // The planet's own bare-rock share by slope (`planet/surface.rs`, the strong preset).
    mix(base, [0.43, 0.41, 0.40], (slope - 0.26) / 0.29)
}

const WATER: V3 = [0.10, 0.30, 0.52];

fn lit(color: V3, normal: V3) -> [u8; 3] {
    let shade = 0.45 + 0.68 * dot(normal, norm(SUN)).max(0.0);
    color.map(|c| (c * shade * 255.0).clamp(0.0, 255.0) as u8)
}

/// A hill-shaded window of `side` texels of one face, from `(i0, j0)`.
fn map_window(built: &Built, face: usize, i0: u32, j0: u32, side: u32) -> Vec<[u8; 3]> {
    let flat = Flat {
        size: built.map.size() as usize,
    };
    let texel_m = texel_metres(&built.map);
    let at = |x: i64, y: i64| {
        let most = built.map.size() as i64 - 1;
        built.texels[flat.index(face, x.clamp(0, most) as u32, y.clamp(0, most) as u32)]
    };
    let height = |x: f64, y: f64| {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let h = |a, b| metres(at(a, b).elevation);
        let low = h(x0, y0) + (h(x0 + 1, y0) - h(x0, y0)) * fx;
        let high = h(x0, y0 + 1) + (h(x0 + 1, y0 + 1) - h(x0, y0 + 1)) * fx;
        low + (high - low) * fy
    };
    let mut pixels = vec![[0u8; 3]; MAP_PANEL * MAP_PANEL];
    machine::par_chunks(
        &mut pixels,
        4 * MAP_PANEL,
        machine::threads(),
        |from, chunk| {
            for (offset, slot) in (from..).zip(chunk.iter_mut()) {
                let (px, py) = (offset % MAP_PANEL, offset / MAP_PANEL);
                let x = f64::from(i0) + px as f64 / MAP_PANEL as f64 * f64::from(side);
                // North (larger j) up.
                let y = f64::from(j0)
                    + (MAP_PANEL - 1 - py) as f64 / MAP_PANEL as f64 * f64::from(side);
                let h = height(x, y);
                let dx = (height(x + 0.5, y) - height(x - 0.5, y)) / texel_m;
                let dy = (height(x, y + 0.5) - height(x, y - 0.5)) / texel_m;
                let slope = (dx * dx + dy * dy).sqrt();
                let texel = at(x.round() as i64, y.round() as i64);
                let water = texel.lake != NO_LAKE || texel.elevation < 0;
                *slot = if water {
                    lit(WATER, [0.0, 1.0, 0.0])
                } else {
                    lit(ground_color(h, slope), norm([-dx, 1.0, -dy]))
                };
            }
        },
    );
    pixels
}

fn texel_metres(map: &WorldMap) -> f64 {
    f64::from(map.radius()) / VOXELS_PER_METRE * std::f64::consts::FRAC_PI_2 / f64::from(map.size())
}

/// The window of an alpine Province that the ice lowered most, as `(face, i0, j0, side)`.
fn icy_window(before: &Built, after: &Built) -> (usize, u32, u32, u32) {
    let size = after.map.size();
    let flat = Flat {
        size: size as usize,
    };
    let side = (MAP_WINDOW_M / texel_metres(&after.map)) as u32;
    let mut best = (f64::NEG_INFINITY, 0, 0, 0);
    for face in 0..6 {
        for j0 in (0..size - side).step_by(side as usize / 4) {
            for i0 in (0..size - side).step_by(side as usize / 4) {
                let middle = after
                    .map
                    .texel_direction(face, i0 + side / 2, j0 + side / 2);
                if after.map.province_at(middle) != ProvinceKind::Alpine {
                    continue;
                }
                let mut sum = 0.0;
                for j in (j0..j0 + side).step_by(3) {
                    for i in (i0..i0 + side).step_by(3) {
                        let k = flat.index(face, i, j);
                        if after.texels[k].elevation < 0 {
                            sum -= 100.0;
                        } else {
                            let drop =
                                metres(before.texels[k].elevation - after.texels[k].elevation);
                            sum += drop.min(150.0);
                        }
                    }
                }
                if sum > best.0 {
                    best = (sum, face, i0, j0);
                }
            }
        }
    }
    (best.1, best.2, best.3, side)
}

/// The local frame of a place: `(up, right, north)`.
fn frame(up: V3) -> (V3, V3, V3) {
    let north = if up[1].abs() < 0.95 {
        norm([-up[0] * up[1], 1.0 - up[1] * up[1], -up[2] * up[1]])
    } else {
        tangents(up).1
    };
    (up, norm(cross(north, up)), north)
}

/// The `(x, z)` metres of `direction` in the frame.
fn local(map: &WorldMap, frame: (V3, V3, V3), direction: V3) -> [f64; 2] {
    let radius = f64::from(map.radius()) / VOXELS_PER_METRE;
    let d = dot(direction, frame.0);
    [
        dot(direction, frame.1) / d * radius,
        dot(direction, frame.2) / d * radius,
    ]
}

/// A patch of ground: heights and water levels in metres above the sea (no water where the level
/// is below the ground).
struct Patch {
    ground: Vec<f64>,
    water: Vec<f64>,
}

impl Patch {
    fn of(planet: &Planet, texels: &[Texel], frame: (V3, V3, V3)) -> Patch {
        let map = planet.map();
        let radius = planet.sea_radius() / VOXELS_PER_METRE;
        let direction = |k: usize| {
            let x = -HALF_M + (k % GRID) as f64 * GRID_STEP_M;
            let z = -HALF_M + (k / GRID) as f64 * GRID_STEP_M;
            norm(std::array::from_fn(|a| {
                frame.0[a] + frame.1[a] * x / radius + frame.2[a] * z / radius
            }))
        };
        let mut ground = vec![0.0; GRID * GRID];
        machine::par_chunks(&mut ground, 4 * GRID, machine::threads(), |from, chunk| {
            let mut cache = PictureGround::default();
            for (k, slot) in (from..).zip(chunk.iter_mut()) {
                *slot = planet.ground_height_cached(direction(k), &mut cache) / VOXELS_PER_METRE;
            }
        });
        let flat = Flat {
            size: map.size() as usize,
        };
        let mut water = vec![0.0; GRID * GRID];
        machine::par_fill(&mut water, 4 * GRID, machine::threads(), |k| {
            let (face, i, j) = map.locate(direction(k));
            let own = texels[flat.index(face, i, j)].lake;
            if own != NO_LAKE {
                return metres(own);
            }
            (0..8)
                .filter_map(|slot| map.neighbour8(face, i, j, slot))
                .map(|(f, a, b)| texels[flat.index(f, a, b)].lake)
                .filter(|&lake| lake != NO_LAKE && ground[k] > metres(lake) - 8.0)
                .map(metres)
                .fold(0.0, f64::max)
        });
        Patch { ground, water }
    }

    fn at(grid: &[f64], x: f64, z: f64) -> f64 {
        let u = ((x + HALF_M) / GRID_STEP_M).clamp(0.0, (GRID - 1) as f64);
        let v = ((z + HALF_M) / GRID_STEP_M).clamp(0.0, (GRID - 1) as f64);
        let (i, j) = ((u as usize).min(GRID - 2), (v as usize).min(GRID - 2));
        let (fx, fz) = (u - i as f64, v - j as f64);
        let a = grid[j * GRID + i] + (grid[j * GRID + i + 1] - grid[j * GRID + i]) * fx;
        let b = grid[(j + 1) * GRID + i]
            + (grid[(j + 1) * GRID + i + 1] - grid[(j + 1) * GRID + i]) * fx;
        a + (b - a) * fz
    }

    fn surface(&self, x: f64, z: f64) -> f64 {
        Patch::at(&self.ground, x, z).max(Patch::at(&self.water, x, z))
    }

    fn view(&self, eye: V3, target: V3) -> Vec<[u8; 3]> {
        let forward = norm(std::array::from_fn(|k| target[k] - eye[k]));
        let right = norm(cross([0.0, 1.0, 0.0], forward));
        let up = norm(cross(forward, right));
        let tan_v = (0.5 * FOV_DEG.to_radians()).tan();
        let aspect = GROUND_W as f64 / GROUND_H as f64;
        let mut pixels = vec![[0u8; 3]; GROUND_W * GROUND_H];
        machine::par_chunks(
            &mut pixels,
            4 * GROUND_W,
            machine::threads(),
            |from, chunk| {
                for (offset, slot) in (from..).zip(chunk.iter_mut()) {
                    let x = ((offset % GROUND_W) as f64 + 0.5) / GROUND_W as f64 * 2.0 - 1.0;
                    let y = 1.0 - ((offset / GROUND_W) as f64 + 0.5) / GROUND_H as f64 * 2.0;
                    let dir = norm(std::array::from_fn(|k| {
                        forward[k] + right[k] * x * tan_v * aspect + up[k] * y * tan_v
                    }));
                    let along = |t: f64| -> V3 { std::array::from_fn(|k| eye[k] + dir[k] * t) };
                    let mut t = 1.0;
                    let mut hit = None;
                    while t < 6000.0 {
                        let p = along(t);
                        if p[0].abs() > HALF_M || p[2].abs() > HALF_M {
                            break;
                        }
                        if p[1] <= self.surface(p[0], p[2]) {
                            let (mut low, mut high) = ((t - 3.0).max(0.0), t);
                            for _ in 0..8 {
                                let mid = 0.5 * (low + high);
                                let p = along(mid);
                                if p[1] <= self.surface(p[0], p[2]) {
                                    high = mid;
                                } else {
                                    low = mid;
                                }
                            }
                            hit = Some(high);
                            break;
                        }
                        t += 3.0;
                    }
                    let sky = mix(HORIZON, ZENITH, dir[1] * 1.8);
                    let color = match hit {
                        Some(t) => {
                            let p = along(t);
                            let (x, z) = (p[0], p[2]);
                            let ground = Patch::at(&self.ground, x, z);
                            let shaded = if Patch::at(&self.water, x, z) > ground {
                                lit(WATER, [0.0, 1.0, 0.0])
                            } else {
                                let e = 4.0;
                                let g = &self.ground;
                                let dx = (Patch::at(g, x + e, z) - Patch::at(g, x - e, z)) / 8.0;
                                let dz = (Patch::at(g, x, z + e) - Patch::at(g, x, z - e)) / 8.0;
                                let slope = (dx * dx + dz * dz).sqrt();
                                lit(ground_color(ground, slope), norm([-dx, 1.0, -dz]))
                            };
                            let color = shaded.map(|c| f64::from(c) / 255.0);
                            mix(color, HORIZON, (t - 2500.0) / 4000.0)
                        }
                        None => sky,
                    };
                    *slot = color.map(|c| (c * 255.0).clamp(0.0, 255.0) as u8);
                }
            },
        );
        pixels
    }
}

/// The texel downstream of `k`.
fn downstream(built: &Built, flat: Flat, k: usize) -> Option<usize> {
    let slot = built.texels[k].receiver;
    if slot == NO_RECEIVER {
        return None;
    }
    let (face, i, j) = flat.split(k);
    built
        .map
        .neighbour8(face, i, j, usize::from(slot))
        .map(|(f, a, b)| flat.index(f, a, b))
}

/// The place of a carved valley: a lowered, dry, straight reach of 1.6 km with a flat floor and
/// high walls on both sides. Returns its first, middle and last texel.
fn valley_place(before: &Built, after: &Built) -> [usize; 3] {
    let flat = Flat {
        size: after.map.size() as usize,
    };
    let texel_m = texel_metres(&after.map);
    let reach = (1600.0 / texel_m) as usize;
    let most = after.map.size() as i64 - 1;
    let mut best = (f64::NEG_INFINITY, [0, 0, 0]);
    for k in (0..after.texels.len()).step_by(5) {
        let t = after.texels[k];
        if t.elevation < 2000 || t.lake != NO_LAKE || t.drainage < 40 {
            continue;
        }
        let depth = metres(before.texels[k].elevation - t.elevation);
        if !(30.0..=250.0).contains(&depth) {
            continue;
        }
        let mut path = vec![k];
        for _ in 0..reach {
            let Some(next) = downstream(after, flat, path[path.len() - 1]) else {
                break;
            };
            path.push(next);
        }
        let (face, i, j) = flat.split(k);
        let (f2, i2, j2) = flat.split(path[path.len() - 1]);
        if f2 != face || path.len() <= reach {
            continue;
        }
        let (di, dj) = (f64::from(i2) - f64::from(i), f64::from(j2) - f64::from(j));
        let length = (di * di + dj * dj).sqrt();
        if length < 0.85 * reach as f64 {
            continue;
        }
        // The walls and the floor, read across the reach at three places.
        let mut score = 0.0;
        for at in [path.len() / 4, path.len() / 2, 3 * path.len() / 4] {
            let (_, i, j) = flat.split(path[at]);
            let here = after.texels[path[at]].elevation;
            let across = |far_m: f64| {
                let far = far_m / texel_m;
                let a = (i64::from(i) + (-dj / length * far).round() as i64).clamp(0, most);
                let b = (i64::from(j) + (di / length * far).round() as i64).clamp(0, most);
                metres(after.texels[flat.index(face, a as u32, b as u32)].elevation - here)
            };
            let walls = across(450.0).min(across(-450.0));
            let rough = across(80.0).abs() + across(-80.0).abs();
            score += walls.min(200.0) - rough;
        }
        if score > best.0 {
            best = (score, [k, path[path.len() / 2], path[path.len() - 1]]);
        }
    }
    best.1
}

/// The place of a cirque: a lowered floor at a head with high ground around most of it. Returns
/// the texel and the compass step (in texels) of its open side.
fn cirque_place(before: &Built, after: &Built) -> (usize, [f64; 2]) {
    let flat = Flat {
        size: after.map.size() as usize,
    };
    let out = (400.0 / texel_metres(&after.map)) as i64;
    let most = after.map.size() as i64 - 1;
    let ways: [[f64; 2]; 8] = [
        [1.0, 0.0],
        [0.7, 0.7],
        [0.0, 1.0],
        [-0.7, 0.7],
        [-1.0, 0.0],
        [-0.7, -0.7],
        [0.0, -1.0],
        [0.7, -0.7],
    ];
    let mut best = (f64::NEG_INFINITY, 0, [1.0, 0.0]);
    for k in (0..after.texels.len()).step_by(3) {
        let t = after.texels[k];
        if t.elevation < 4000 || metres(before.texels[k].elevation - t.elevation) < 30.0 {
            continue;
        }
        let (face, i, j) = flat.split(k);
        let around = |way: [f64; 2], far: i64| {
            let a = (i64::from(i) + (way[0] * far as f64) as i64).clamp(0, most);
            let b = (i64::from(j) + (way[1] * far as f64) as i64).clamp(0, most);
            metres(after.texels[flat.index(face, a as u32, b as u32)].elevation - t.elevation)
        };
        // A floor: flat close by.
        if ways.iter().any(|&w| around(w, 3).abs() > 25.0) {
            continue;
        }
        let rises: Vec<f64> = ways.iter().map(|&w| around(w, out)).collect();
        let high = rises.iter().filter(|&&r| r > 70.0).count();
        if high < 5 {
            continue;
        }
        let mut open = 0;
        for w in 1..8 {
            if rises[w] < rises[open] {
                open = w;
            }
        }
        let score = high as f64 * 100.0 + rises.iter().map(|r| r.min(200.0)).sum::<f64>() / 8.0;
        if score > best.0 {
            best = (score, k, ways[open]);
        }
    }
    (best.1, best.2)
}

/// The biggest lake body of at most 2 km² that the ice scoured.
fn lake_place<'a>(before: &Built, after: &Built, bodies: &'a [Vec<u32>]) -> Option<&'a Vec<u32>> {
    let texel_m = texel_metres(&after.map);
    let most = (2.0e6 / (texel_m * texel_m)) as usize;
    bodies
        .iter()
        .filter(|body| body.len() <= most)
        .filter(|body| {
            let lowered: f64 = body
                .iter()
                .map(|&k| {
                    metres(before.texels[k as usize].elevation - after.texels[k as usize].elevation)
                })
                .sum();
            let high = after.texels[body[0] as usize].elevation > 2000;
            high && lowered / body.len() as f64 > 15.0
        })
        .max_by_key(|body| body.len())
}

fn ground_views(out: &Path, seed: u64, before: Built, after: Built, bodies: &[Vec<u32>]) {
    let flat = Flat {
        size: after.map.size() as usize,
    };
    let direction = |built: &Built, k: usize| {
        let (face, i, j) = flat.split(k);
        built.map.texel_direction(face, i, j)
    };
    let [valley_start, valley, valley_end] = valley_place(&before, &after);
    let (cirque, open) = cirque_place(&before, &after);
    let lake = lake_place(&before, &after, bodies);

    // Each view: its name, the middle of its patch, and the eye and target made from the patches.
    let mut views: Vec<(&str, usize, [f64; 2], [f64; 2], f64, f64)> = Vec::new();
    {
        let f = frame(direction(&after, valley));
        let start = local(&after.map, f, direction(&after, valley_start));
        let end = local(&after.map, f, direction(&after, valley_end));
        views.push(("valley", valley, start, end, 120.0, 20.0));
    }
    {
        // The eye outside the open side, looking back into the bowl.
        let (face, i, j) = flat.split(cirque);
        let size = after.map.size() as i64 - 1;
        let a = (i64::from(i) + (open[0] * 10.0) as i64).clamp(0, size) as u32;
        let b = (i64::from(j) + (open[1] * 10.0) as i64).clamp(0, size) as u32;
        let f = frame(direction(&after, cirque));
        let to = local(&after.map, f, after.map.texel_direction(face, a, b));
        let l = (to[0] * to[0] + to[1] * to[1]).sqrt();
        let way = [to[0] / l, to[1] / l];
        views.push((
            "cirque",
            cirque,
            [way[0] * 800.0, way[1] * 800.0],
            [-way[0] * 100.0, -way[1] * 100.0],
            220.0,
            40.0,
        ));
    }
    if let Some(body) = lake {
        let middle = body[body.len() / 2] as usize;
        let f = frame(direction(&after, middle));
        // The long axis: from the middle to the farthest texel.
        let far = body
            .iter()
            .map(|&k| local(&after.map, f, direction(&after, k as usize)))
            .max_by(|a, b| (a[0] * a[0] + a[1] * a[1]).total_cmp(&(b[0] * b[0] + b[1] * b[1])))
            .unwrap_or([1.0, 0.0]);
        let l = (far[0] * far[0] + far[1] * far[1]).sqrt().max(1.0);
        let way = [far[0] / l, far[1] / l];
        views.push((
            "lake",
            middle,
            [way[0] * (l + 500.0), way[1] * (l + 500.0)],
            [-way[0] * 200.0, -way[1] * 200.0],
            220.0,
            0.0,
        ));
    } else {
        println!("seed {seed:#x}: no scoured lake to look across");
    }
    for &(name, k, ..) in &views {
        let (face, i, j) = flat.split(k);
        println!(
            "seed {seed:#x} {name}: face {face} texel ({i}, {j}), {:.0} m, lowered {:.0} m",
            metres(after.texels[k].elevation),
            metres(before.texels[k].elevation - after.texels[k].elevation)
        );
    }
    let frames: Vec<(V3, V3, V3)> = views
        .iter()
        .map(|v| frame(direction(&after, v.1)))
        .collect();
    // The Planet takes the map; the texels stay beside it.
    let patches = |built: Built| -> Vec<Patch> {
        let Built { map, texels } = built;
        let planet = Planet::new(map).without_plants();
        frames
            .iter()
            .map(|&f| Patch::of(&planet, &texels, f))
            .collect()
    };
    let before = patches(before);
    let after = patches(after);
    for (((name, _, eye, target, above, aim), old), new) in views.into_iter().zip(before).zip(after)
    {
        // One camera for both: above whichever ground is higher there.
        let at = |p: [f64; 2], up: f64| {
            [
                p[0],
                old.surface(p[0], p[1]).max(new.surface(p[0], p[1])) + up,
                p[1],
            ]
        };
        let eye = at(eye, above);
        let target = [
            target[0],
            new.surface(target[0], target[1]) + aim,
            target[1],
        ];
        write_panels(
            &out.join(format!("{name}-{seed:x}.png")),
            &[old.view(eye, target), new.view(eye, target)],
            GROUND_W,
            GROUND_H,
            &["before", "after"],
        );
        if name == "valley" {
            // Across the valley at the middle of the patch, at right angles to the line
            // from the eye to what it looks at.
            let along = [target[0] - eye[0], target[2] - eye[2]];
            let l = (along[0] * along[0] + along[1] * along[1]).sqrt();
            let across = [-along[1] / l, along[0] / l];
            let mut csv = File::create(out.join("section.csv")).expect("section.csv");
            writeln!(csv, "distance_m,before_m,after_m").expect("write");
            for k in -150..=150 {
                let d = f64::from(k) * 6.0;
                let (x, z) = (across[0] * d, across[1] * d);
                writeln!(
                    csv,
                    "{d},{:.2},{:.2}",
                    Patch::at(&old.ground, x, z),
                    Patch::at(&new.ground, x, z)
                )
                .expect("write");
            }
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().expect("OUT_DIR"));
    let mut size = 4096;
    let mut ground = false;
    let mut seeds = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--size" => size = args.next().and_then(|s| s.parse().ok()).expect("--size N"),
            "--ground" => ground = true,
            seed => seeds.push(
                u64::from_str_radix(seed.trim_start_matches("0x"), 16).expect("a seed in hex"),
            ),
        }
    }
    std::fs::create_dir_all(&out).expect("OUT_DIR");
    for (n, &seed) in seeds.iter().enumerate() {
        let before = build(seed, size, false);
        let after = build(seed, size, true);
        report_lakes(seed, &before, "without ice");
        let bodies = report_lakes(seed, &after, "with ice");
        let (face, i0, j0, side) = icy_window(&before, &after);
        println!("seed {seed:#x} window: face {face} from ({i0}, {j0}), {side} texels");
        write_panels(
            &out.join(format!("map-{seed:x}.png")),
            &[
                map_window(&before, face, i0, j0, side),
                map_window(&after, face, i0, j0, side),
            ],
            MAP_PANEL,
            MAP_PANEL,
            &["before", "after"],
        );
        if ground && n == 0 {
            ground_views(&out, seed, before, after, &bodies);
        }
    }
}
