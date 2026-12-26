//! Pictures and counts of the past ice age's carving (#418 slice 2a): for each seed, the home
//! map is built with and without it, the lakes are counted in both, and an icy mountain Province
//! is drawn before and after as a hill-shaded map window. With `--ground`, the first seed also
//! gets ground views (the real per-brick heights) along a carved valley, into a cirque and across
//! a scoured lake, and `section.csv`, a cross-section of the valley. Each seed's fjords (slice 2b)
//! are measured on the map and the streams that fall into them counted; `--ground` also draws the
//! first seed's longest fjord from its mouth and from its rim, a hanging valley's fall, the river
//! bed below a big fall, and sections along and across the fjord.
//!
//! With `--glaciers`, each seed gets instead the pictures of its Glaciers (slice 3a): a map of the
//! ice on the six faces, a tongue, one from above, a cirque, an end at water and two sections.
//!
//! `cargo run --release -p planet-gen --example ice_view -- OUT_DIR [--size N] [--ground] [--glaciers]
//! [--cirque FACE,I,J] [--valley FACE,I,J] SEED...` (the places replace the picked ones).

// The view's colours, camera and text are a picture, not generator output.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
// A view is a name and the few numbers that place its camera.
#![allow(clippy::type_complexity)]

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use brick_store::{VOXELS_PER_METRE, VoxelCoord, WATER_MATERIAL};
use planet_gen::planet::{PictureGround, Planet, tangents};
use planet_gen::provinces::ProvinceKind;
use planet_gen::world_map::routing::{NO_LAKE, NO_RECEIVER};
use planet_gen::world_map::{
    ELEVATION_UNITS_PER_METRE, FjordReport, GlacierReport, Texel, WorldMap, scaling,
};

const RADIUS_KM: u32 = 100;
/// The side of the map windows, in metres.
const MAP_WINDOW_M: f64 = 14_000.0;
const MAP_PANEL: usize = 800;
/// The ground views' grid over their patch of ground, and the usual half side of the patch.
const GRID: usize = 1025;
const HALF_M: f64 = 2000.0;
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
    fjords: Vec<FjordReport>,
    glaciers: GlacierReport,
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
    let fjords = times.fjords;
    Built {
        map,
        texels,
        fjords,
        glaciers: times.glaciers,
    }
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
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
        '-' => [0, 0, 0, 0b11111, 0, 0, 0],
        'm' => [0, 0, 0b11010, 0b10101, 0b10101, 0b10101, 0b10101],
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
    half: f64,
    ground: Vec<f64>,
    water: Vec<f64>,
    /// The top of a Glacier's ice, far under the ground where there is none.
    ice: Vec<f64>,
}

/// Where a patch has no ice.
const NO_ICE: f64 = -1.0e6;

/// The colour of a Glacier's top in these pictures: one blue, to tell it from snow on rock.
const ICE_BLUE: V3 = [0.55, 0.76, 0.93];

impl Patch {
    /// The patch `half` metres each way from the frame's middle. With `rivers`, the water is read
    /// from the Planet's own Voxels as well, rivers and falls included.
    fn of(
        planet: &Planet,
        texels: &[Texel],
        frame: (V3, V3, V3),
        half: f64,
        rivers: bool,
    ) -> Patch {
        let map = planet.map();
        let radius = planet.sea_radius() / VOXELS_PER_METRE;
        let step = 2.0 * half / (GRID - 1) as f64;
        let direction = |k: usize| {
            let x = -half + (k % GRID) as f64 * step;
            let z = -half + (k / GRID) as f64 * step;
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
            let lake = if own != NO_LAKE {
                metres(own)
            } else {
                (0..8)
                    .filter_map(|slot| map.neighbour8(face, i, j, slot))
                    .map(|(f, a, b)| texels[flat.index(f, a, b)].lake)
                    .filter(|&lake| lake != NO_LAKE && ground[k] > metres(lake) - 8.0)
                    .map(metres)
                    .fold(0.0, f64::max)
            };
            if !rivers {
                return lake;
            }
            // The Voxels over the ground, up to the first that is not water.
            let voxel = |up_m: f64| {
                let r = planet.sea_radius() + up_m * VOXELS_PER_METRE;
                planet.voxel(VoxelCoord(direction(k).map(|c| (c * r).round() as i32)))
            };
            let mut top = ground[k] + 0.25;
            let mut wet = false;
            while top < ground[k] + 12.0 && voxel(top) == Some(WATER_MATERIAL) {
                wet = true;
                top += 0.25;
            }
            if wet { lake.max(top - 0.25) } else { lake }
        });
        let mut ice = vec![NO_ICE; GRID * GRID];
        machine::par_fill(&mut ice, 4 * GRID, machine::threads(), |k| {
            let top = map.fields_at(direction(k)).ice / VOXELS_PER_METRE;
            if top > ground[k] && top > water[k].max(if ground[k] < 0.0 { 0.0 } else { NO_ICE }) {
                top
            } else {
                NO_ICE
            }
        });
        Patch {
            half,
            ground,
            water,
            ice,
        }
    }

    fn read(&self, grid: &[f64], x: f64, z: f64) -> f64 {
        let step = 2.0 * self.half / (GRID - 1) as f64;
        let u = ((x + self.half) / step).clamp(0.0, (GRID - 1) as f64);
        let v = ((z + self.half) / step).clamp(0.0, (GRID - 1) as f64);
        let (i, j) = ((u as usize).min(GRID - 2), (v as usize).min(GRID - 2));
        let (fx, fz) = (u - i as f64, v - j as f64);
        let a = grid[j * GRID + i] + (grid[j * GRID + i + 1] - grid[j * GRID + i]) * fx;
        let b = grid[(j + 1) * GRID + i]
            + (grid[(j + 1) * GRID + i + 1] - grid[(j + 1) * GRID + i]) * fx;
        a + (b - a) * fz
    }

    fn surface(&self, x: f64, z: f64) -> f64 {
        self.read(&self.ground, x, z)
            .max(self.read(&self.water, x, z))
            .max(self.read(&self.ice, x, z))
    }

    /// The shading of the ice at `(x, z)`, where it is what is on top there.
    fn iced(&self, x: f64, z: f64, e: f64) -> Option<[u8; 3]> {
        let top = self.read(&self.ice, x, z);
        if top <= self.read(&self.ground, x, z) || top <= self.read(&self.water, x, z) {
            return None;
        }
        // The slope of the top, with the ground standing in where there is no ice beside.
        let at = |x: f64, z: f64| {
            self.read(&self.ice, x, z)
                .max(self.read(&self.ground, x, z))
        };
        let dx = (at(x + e, z) - at(x - e, z)) / (2.0 * e);
        let dz = (at(x, z + e) - at(x, z - e)) / (2.0 * e);
        Some(lit(ICE_BLUE, norm([-dx, 1.0, -dz])))
    }

    fn view(&self, eye: V3, target: V3) -> Vec<[u8; 3]> {
        let forward = norm(std::array::from_fn(|k| target[k] - eye[k]));
        let right = norm(cross([0.0, 1.0, 0.0], forward));
        let up = norm(cross(forward, right));
        let tan_v = (0.5 * FOV_DEG.to_radians()).tan();
        let aspect = GROUND_W as f64 / GROUND_H as f64;
        let step = (self.half / 700.0).min(3.0);
        let slope_step = (2.0 * self.half / (GRID - 1) as f64).max(1.0);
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
                    while t < 3.0 * self.half {
                        let p = along(t);
                        if p[0].abs() > self.half || p[2].abs() > self.half {
                            break;
                        }
                        if p[1] <= self.surface(p[0], p[2]) {
                            let (mut low, mut high) = ((t - step).max(0.0), t);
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
                        t += step;
                    }
                    let sky = mix(HORIZON, ZENITH, dir[1] * 1.8);
                    let color = match hit {
                        Some(t) => {
                            let p = along(t);
                            let (x, z) = (p[0], p[2]);
                            let ground = self.read(&self.ground, x, z);
                            let e = slope_step;
                            let shaded = if let Some(ice) = self.iced(x, z, e) {
                                ice
                            } else if self.read(&self.water, x, z) > ground + 0.05 {
                                lit(WATER, [0.0, 1.0, 0.0])
                            } else {
                                let g = &self.ground;
                                let dx =
                                    (self.read(g, x + e, z) - self.read(g, x - e, z)) / (2.0 * e);
                                let dz =
                                    (self.read(g, x, z + e) - self.read(g, x, z - e)) / (2.0 * e);
                                let slope = (dx * dx + dz * dz).sqrt();
                                lit(ground_color(ground, slope), norm([-dx, 1.0, -dz]))
                            };
                            let color = shaded.map(|c| f64::from(c) / 255.0);
                            mix(color, HORIZON, (t - 1.25 * self.half) / (2.0 * self.half))
                        }
                        None => sky,
                    };
                    *slot = color.map(|c| (c * 255.0).clamp(0.0, 255.0) as u8);
                }
            },
        );
        pixels
    }

    /// The patch from above, hill shaded, north up.
    fn top(&self, side: usize) -> Vec<[u8; 3]> {
        let step = 2.0 * self.half / side as f64;
        let mut pixels = vec![[0u8; 3]; side * side];
        for (k, slot) in pixels.iter_mut().enumerate() {
            let x = -self.half + ((k % side) as f64 + 0.5) * step;
            let z = self.half - ((k / side) as f64 + 0.5) * step;
            let ground = self.read(&self.ground, x, z);
            *slot = if let Some(ice) = self.iced(x, z, step) {
                ice
            } else if self.read(&self.water, x, z) > ground + 0.05 {
                lit(WATER, [0.0, 1.0, 0.0])
            } else {
                let g = &self.ground;
                let dx = (self.read(g, x + step, z) - self.read(g, x - step, z)) / (2.0 * step);
                let dz = (self.read(g, x, z + step) - self.read(g, x, z - step)) / (2.0 * step);
                lit(
                    ground_color(ground, (dx * dx + dz * dz).sqrt()),
                    norm([-dx, 1.0, -dz]),
                )
            };
        }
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

const WAYS: [[f64; 2]; 8] = [
    [1.0, 0.0],
    [0.7, 0.7],
    [0.0, 1.0],
    [-0.7, 0.7],
    [-1.0, 0.0],
    [-0.7, -0.7],
    [0.0, -1.0],
    [0.7, -0.7],
];

/// The place of a cirque: a lowered floor at a head with high ground around most of it. Returns
/// the texel and the compass step (in texels) of its open side.
fn cirque_place(before: &Built, after: &Built) -> (usize, [f64; 2]) {
    let flat = Flat {
        size: after.map.size() as usize,
    };
    let out = (400.0 / texel_metres(&after.map)) as i64;
    let most = after.map.size() as i64 - 1;
    let ways = WAYS;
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

/// The compass step (in texels) from `k` to its lowest side.
fn open_side(built: &Built, k: usize) -> [f64; 2] {
    let flat = Flat {
        size: built.map.size() as usize,
    };
    let out = (400.0 / texel_metres(&built.map)) as i64;
    let most = built.map.size() as i64 - 1;
    let (face, i, j) = flat.split(k);
    let height = |w: [f64; 2]| {
        let a = (i64::from(i) + (w[0] * out as f64) as i64).clamp(0, most);
        let b = (i64::from(j) + (w[1] * out as f64) as i64).clamp(0, most);
        built.texels[flat.index(face, a as u32, b as u32)].elevation
    };
    *WAYS.iter().min_by_key(|&&w| height(w)).expect("eight ways")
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

#[derive(Clone, Copy, Default)]
struct Places {
    cirque: Option<(usize, u32, u32)>,
    valley: Option<(usize, u32, u32)>,
}

/// The land texel that drains the most straight into `k`.
fn largest_donor(built: &Built, flat: Flat, k: usize) -> Option<usize> {
    let (face, i, j) = flat.split(k);
    (0..8)
        .filter_map(|slot| built.map.neighbour8(face, i, j, slot))
        .map(|(f, a, b)| flat.index(f, a, b))
        .filter(|&n| downstream(built, flat, n) == Some(k))
        .max_by_key(|&n| (built.texels[n].drainage, std::cmp::Reverse(n)))
}

/// The `direction` `east` and `north` metres away, or along `way`.
fn moved(map: &WorldMap, direction: V3, way: V3, metres: f64) -> V3 {
    let radius = f64::from(map.radius()) / VOXELS_PER_METRE;
    norm(std::array::from_fn(|k| {
        direction[k] + way[k] * metres / radius
    }))
}

fn texel_of(built: &Built, direction: V3) -> Texel {
    let flat = Flat {
        size: built.map.size() as usize,
    };
    let (face, i, j) = built.map.locate(direction);
    built.texels[flat.index(face, i, j)]
}

/// A fjord as it came out on the map.
struct Measured {
    /// The distance along its path to each point, in metres.
    run: Vec<f64>,
    /// The unit way across it at each point.
    side: Vec<V3>,
    /// The points from the mouth up that are under the sea without a break.
    wet: usize,
    /// The water's width, the lower wall and the higher one at each of those, in metres.
    width: Vec<f64>,
    walls: Vec<[f64; 2]>,
    /// The deepest floor along the path, in metres under the sea.
    depth: f64,
}

fn measure(built: &Built, fjord: &FjordReport) -> Measured {
    let radius = f64::from(built.map.radius()) / VOXELS_PER_METRE;
    let path = &fjord.path;
    let mut run = vec![0.0];
    for w in path.windows(2) {
        let d: V3 = std::array::from_fn(|k| (w[1][k] - w[0][k]) * radius);
        run.push(run[run.len() - 1] + dot(d, d).sqrt());
    }
    let side: Vec<V3> = (0..path.len())
        .map(|k| {
            let (a, b) = (path[k.saturating_sub(4)], path[(k + 4).min(path.len() - 1)]);
            norm(cross(path[k], std::array::from_fn(|c| b[c] - a[c])))
        })
        .collect();
    let wet = path
        .iter()
        .position(|&d| texel_of(built, d).elevation >= 0)
        .unwrap_or(path.len());
    let step = texel_metres(&built.map);
    let mut width = Vec::new();
    let mut walls = Vec::new();
    for k in 0..wet {
        let mut across = 0.0;
        let mut high = [0.0f64; 2];
        for (s, way) in [1.0, -1.0].into_iter().enumerate() {
            let at = |d: f64| {
                metres(texel_of(built, moved(&built.map, path[k], side[k], way * d)).elevation)
            };
            let mut shore = step;
            while shore < 2000.0 && at(shore) < 0.0 {
                shore += step;
            }
            across += shore - 0.5 * step;
            let mut d = shore;
            while d < shore + 1200.0 {
                high[s] = high[s].max(at(d));
                d += step;
            }
        }
        width.push(across);
        walls.push([high[0].min(high[1]), high[0].max(high[1])]);
    }
    let depth = path
        .iter()
        .map(|&d| -metres(texel_of(built, d).elevation))
        .fold(0.0, f64::max);
    Measured {
        run,
        side,
        wet,
        width,
        walls,
        depth,
    }
}

fn median(values: impl Iterator<Item = f64>) -> f64 {
    let mut values: Vec<f64> = values.collect();
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

/// A stream's fall into a fjord.
struct Fall {
    /// The last land texel over the water.
    texel: usize,
    fjord: usize,
    /// The height of the stream's bed 4 texels (about 150 m) up.
    drop: f64,
    drainage: u8,
}

/// The texels of a catchment of 6.5 km², the smallest river's, as a drainage code.
fn river_code(map: &WorldMap) -> u8 {
    let radius_km = f64::from(map.radius()) / VOXELS_PER_METRE / 1000.0;
    let area =
        4.0 * std::f64::consts::PI * radius_km * radius_km / (6.0 * f64::from(map.size()).powi(2));
    (16.0 * (6.544_984_694_978_736 / area).log2())
        .round()
        .clamp(0.0, 255.0) as u8
}

/// The streams of river size, and the smaller ones too from `least`, that fall 30 m or more into
/// a fjord's water.
fn falls(built: &Built, measured: &[Measured], least: u8) -> Vec<Fall> {
    let flat = Flat {
        size: built.map.size() as usize,
    };
    let radius = f64::from(built.map.radius()) / VOXELS_PER_METRE;
    let mut falls = Vec::new();
    for k in 0..built.texels.len() {
        let t = built.texels[k];
        if t.elevation < 0 || t.drainage < least || t.lake != NO_LAKE {
            continue;
        }
        let Some(r) = downstream(built, flat, k) else {
            continue;
        };
        if built.texels[r].elevation >= 0 {
            continue;
        }
        let (face, i, j) = flat.split(r);
        let at = built.map.texel_direction(face, i, j);
        let near = built.fjords.iter().zip(measured).position(|(f, m)| {
            f.path[..m.wet].iter().any(|&p| {
                let d: V3 = std::array::from_fn(|c| (p[c] - at[c]) * radius);
                dot(d, d) < 800.0 * 800.0
            })
        });
        let Some(fjord) = near else {
            continue;
        };
        let mut up = k;
        for _ in 0..4 {
            match largest_donor(built, flat, up) {
                Some(n) => up = n,
                None => break,
            }
        }
        let drop = metres(built.texels[up].elevation);
        if drop >= 30.0 {
            falls.push(Fall {
                texel: k,
                fjord,
                drop,
                drainage: t.drainage,
            });
        }
    }
    falls
}

fn report_fjords(seed: u64, built: &Built) -> (Vec<Measured>, Vec<Fall>) {
    let measured: Vec<Measured> = built.fjords.iter().map(|f| measure(built, f)).collect();
    let code = river_code(&built.map);
    // Streams from a tenth of a river's catchment make a fall that can be seen.
    let streams = falls(built, &measured, code.saturating_sub(53));
    let rivers = streams.iter().filter(|f| f.drainage >= code).count();
    println!(
        "seed {seed:#x}: {} fjords ({} rare); {} falls of 30 m or more into them from streams of \
         0.65 km2 or more, {rivers} of them rivers",
        built.fjords.len(),
        built.fjords.iter().filter(|f| f.rare).count(),
        streams.len(),
    );
    for (n, (f, m)) in built.fjords.iter().zip(&measured).enumerate() {
        let own: Vec<&Fall> = streams.iter().filter(|fall| fall.fjord == n).collect();
        let (face, i, j) = built.map.locate(f.path[0]);
        println!(
            "seed {seed:#x} fjord {n}{}: mouth face {face} ({i}, {j}); path {:.1} km, water {:.1} km; \
             width {:.0} m; depth {:.0} m (planned {:.0}); walls {:.0} and {:.0} m; {} falls \
             (highest {:.0} m)",
            if f.rare { " (rare)" } else { "" },
            m.run[m.run.len() - 1] / 1000.0,
            if m.wet > 0 {
                m.run[m.wet - 1] / 1000.0
            } else {
                0.0
            },
            median(m.width.iter().copied()),
            m.depth,
            f.depth_m,
            median(m.walls.iter().map(|w| w[0])),
            median(m.walls.iter().map(|w| w[1])),
            own.len(),
            own.iter().map(|f| f.drop).fold(0.0, f64::max),
        );
    }
    (measured, streams)
}

/// A line plot: each series as `(x, y)`, with grid lines labelled every `every` metres.
fn plot(path: &Path, series: &[(V3, Vec<(f64, f64)>)], every: [f64; 2]) {
    const W: usize = 1600;
    const H: usize = 600;
    let all = || series.iter().flat_map(|s| s.1.iter());
    let x0 = all().map(|p| p.0).fold(f64::MAX, f64::min);
    let x1 = all().map(|p| p.0).fold(f64::MIN, f64::max);
    let y0 = all().map(|p| p.1).fold(f64::MAX, f64::min) - 50.0;
    let y1 = all().map(|p| p.1).fold(f64::MIN, f64::max) + 50.0;
    let px = |x: f64| 70 + ((x - x0) / (x1 - x0) * (W - 90) as f64) as usize;
    let py = |y: f64| H - 30 - ((y - y0) / (y1 - y0) * (H - 50) as f64) as usize;
    let mut pixels = vec![[250u8, 250, 250]; W * H];
    let text = |pixels: &mut Vec<[u8; 3]>, at: (usize, usize), words: &str| {
        for (c, ch) in words.chars().enumerate() {
            for (ry, bits) in glyph(ch).iter().enumerate() {
                for rx in 0..5 {
                    if bits & (1 << (4 - rx)) != 0 {
                        for (sx, sy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                            let x = at.0 + c * 12 + rx * 2 + sx;
                            let y = at.1 + ry * 2 + sy;
                            if x < W && y < H {
                                pixels[y * W + x] = [30, 30, 30];
                            }
                        }
                    }
                }
            }
        }
    };
    let mut y = (y0 / every[1]).ceil() * every[1];
    while y <= y1 {
        for x in 70..W - 20 {
            pixels[py(y) * W + x] = if y == 0.0 {
                [90, 130, 200]
            } else {
                [210, 210, 210]
            };
        }
        text(
            &mut pixels,
            (4, py(y).saturating_sub(7)),
            &format!("{y:.0}"),
        );
        y += every[1];
    }
    let mut x = (x0 / every[0]).ceil() * every[0];
    while x <= x1 {
        for y in 20..H - 30 {
            pixels[y * W + px(x)] = [225, 225, 225];
        }
        text(
            &mut pixels,
            (px(x).saturating_sub(20), H - 22),
            &format!("{x:.0}"),
        );
        x += every[0];
    }
    for (color, points) in series {
        let color = color.map(|c| (c * 255.0) as u8);
        for w in points.windows(2) {
            let (a, b) = ((px(w[0].0), py(w[0].1)), (px(w[1].0), py(w[1].1)));
            let steps = a.0.abs_diff(b.0).max(a.1.abs_diff(b.1)).max(1);
            for s in 0..=steps {
                let t = s as f64 / steps as f64;
                let x = (a.0 as f64 + (b.0 as f64 - a.0 as f64) * t) as usize;
                let y = (a.1 as f64 + (b.1 as f64 - a.1 as f64) * t) as usize;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1)] {
                    pixels[(y + dy).min(H - 1) * W + (x + dx).min(W - 1)] = color;
                }
            }
        }
    }
    let file = BufWriter::new(File::create(path).expect("create plot"));
    let mut encoder = png::Encoder::new(file, W as u32, H as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .expect("png header")
        .write_image_data(&pixels.concat())
        .expect("png data");
    println!("wrote {}", path.display());
}

/// The fjord views and sections of the longest fjord outside the rare ones, the highest fall into
/// any and the river bed under a big fall elsewhere.
fn fjord_views(
    out: &Path,
    seed: u64,
    before: &Built,
    after: &Built,
    measured: &[Measured],
    streams: &[Fall],
) -> Vec<Shot> {
    let flat = Flat {
        size: after.map.size() as usize,
    };
    let mut shots = Vec::new();
    let longest = (0..after.fjords.len())
        .filter(|&n| measured[n].wet > 20)
        .max_by_key(|&n| (!after.fjords[n].rare, measured[n].wet));
    if let Some(n) = longest {
        let (f, m) = (&after.fjords[n], &measured[n]);
        let at = |run: f64| {
            m.run
                .iter()
                .position(|&r| r >= run)
                .unwrap_or(m.run.len() - 1)
                .min(m.wet - 1)
        };
        let water = m.run[m.wet - 1];
        println!("seed {seed:#x}: the fjord views are of fjord {n}");
        // Along it from its mouth.
        let middle = at(2800.0_f64.min(0.5 * water));
        shots.push(Shot {
            name: "fjord-mouth",
            middle: f.path[middle],
            half: 4200.0,
            eye: (f.path[0], Height::Sea(260.0)),
            target: (f.path[at(5500.0_f64.min(water))], Height::Sea(60.0)),
            rivers: false,
        });
        // Into it from the higher side's rim.
        let k = at(0.55 * water);
        let width = m.width[k];
        let rim = |way: f64| {
            moved(
                &after.map,
                f.path[k],
                m.side[k],
                way * (0.5 * width + 420.0),
            )
        };
        let way = if texel_of(after, rim(1.0)).elevation >= texel_of(after, rim(-1.0)).elevation {
            1.0
        } else {
            -1.0
        };
        shots.push(Shot {
            name: "fjord-rim",
            middle: f.path[k],
            half: 2500.0,
            eye: (rim(way), Height::Ground(90.0)),
            target: (f.path[at(m.run[k] - 900.0)], Height::Sea(0.0)),
            rivers: false,
        });
        // Sections: along from the mouth to the head, and across at the same place.
        let floor: Vec<(f64, f64)> = f
            .path
            .iter()
            .zip(&m.run)
            .map(|(&d, &r)| (r, metres(texel_of(after, d).elevation)))
            .collect();
        let old: Vec<(f64, f64)> = f
            .path
            .iter()
            .zip(&m.run)
            .map(|(&d, &r)| (r, metres(texel_of(before, d).elevation)))
            .collect();
        let wall = |k: usize| -> Vec<(f64, f64)> {
            (0..m.wet).map(|p| (m.run[p], m.walls[p][k])).collect()
        };
        let surface = vec![(0.0, 0.0), (water, 0.0)];
        plot(
            &out.join(format!("section-along-{seed:x}.png")),
            &[
                ([0.6, 0.6, 0.6], old),
                ([0.1, 0.1, 0.1], floor),
                ([0.2, 0.4, 0.8], surface),
                ([0.8, 0.4, 0.1], wall(0)),
                ([0.7, 0.1, 0.1], wall(1)),
            ],
            [1000.0, 100.0],
        );
        let across = |built: &Built| -> Vec<(f64, f64)> {
            (-200..=200)
                .map(|s| {
                    let d = f64::from(s) * 10.0;
                    let at = moved(&built.map, f.path[k], m.side[k], d);
                    (d, built.map.elevation_at(at) / VOXELS_PER_METRE)
                })
                .collect()
        };
        plot(
            &out.join(format!("section-across-{seed:x}.png")),
            &[
                ([0.6, 0.6, 0.6], across(before)),
                ([0.1, 0.1, 0.1], across(after)),
                (
                    [0.2, 0.4, 0.8],
                    vec![(-0.5 * width, 0.0), (0.5 * width, 0.0)],
                ),
            ],
            [500.0, 200.0],
        );
    }
    // The highest fall with the most water into any fjord, from over the water.
    if let Some(fall) = streams.iter().max_by(|a, b| {
        let score = |f: &Fall| f.drop.min(220.0) * f64::from(f.drainage).powi(2);
        score(a).total_cmp(&score(b))
    }) {
        let (face, i, j) = flat.split(fall.texel);
        let lip = after.map.texel_direction(face, i, j);
        let f = &after.fjords[fall.fjord];
        let nearest = f.path[..measured[fall.fjord].wet]
            .iter()
            .copied()
            .max_by(|&a, &b| dot(a, lip).total_cmp(&dot(b, lip)))
            .expect("a wet point");
        let out_way = norm(std::array::from_fn(|k| nearest[k] - lip[k]));
        println!(
            "seed {seed:#x} hanging fall: face {face} ({i}, {j}) into fjord {}, {:.0} m, drainage {}",
            fall.fjord, fall.drop, fall.drainage
        );
        shots.push(Shot {
            name: "hanging-fall",
            middle: lip,
            half: 1500.0,
            eye: (
                moved(&after.map, lip, out_way, 650.0),
                Height::Sea(fall.drop * 0.6 + 40.0),
            ),
            target: (lip, Height::Sea(fall.drop * 0.4)),
            rivers: true,
        });
    }
    shots
}

/// The biggest fall of a river on land, away from the sea and lakes: its lip and the texel below.
fn river_fall(built: &Built) -> Option<(usize, usize, f64)> {
    let flat = Flat {
        size: built.map.size() as usize,
    };
    let code = river_code(&built.map);
    (0..built.texels.len())
        .filter_map(|k| {
            let t = built.texels[k];
            if t.drainage < code || t.lake != NO_LAKE || t.elevation < 0 {
                return None;
            }
            let r = downstream(built, flat, k)?;
            let below = built.texels[r];
            if below.lake != NO_LAKE || below.elevation < 200 {
                return None;
            }
            let drop = metres(t.elevation - below.elevation);
            (drop >= 25.0).then_some((k, r, drop))
        })
        .max_by(|a, b| {
            let score =
                |f: &(usize, usize, f64)| f.2.min(80.0) * f64::from(built.texels[f.0].drainage);
            score(a).total_cmp(&score(b)).then(b.0.cmp(&a.0))
        })
}

/// The height of an eye or a target.
#[derive(Clone, Copy)]
enum Height {
    Sea(f64),
    Ground(f64),
}

/// A view of the fjords' own: before and after from one camera.
struct Shot {
    name: &'static str,
    middle: V3,
    half: f64,
    eye: (V3, Height),
    target: (V3, Height),
    rivers: bool,
}

#[allow(clippy::too_many_arguments)]
fn ground_views(
    out: &Path,
    seed: u64,
    before: Built,
    after: Built,
    bodies: &[Vec<u32>],
    places: Places,
    measured: &[Measured],
    streams: &[Fall],
) {
    let flat = Flat {
        size: after.map.size() as usize,
    };
    let direction = |built: &Built, k: usize| {
        let (face, i, j) = flat.split(k);
        built.map.texel_direction(face, i, j)
    };
    let index = |(face, i, j): (usize, u32, u32)| flat.index(face, i, j);
    let [valley_start, valley, valley_end] = match places.valley.map(index) {
        // The given middle, 800 m up its largest branches and 800 m down.
        Some(middle) => {
            let reach = (800.0 / texel_metres(&after.map)) as usize;
            let (mut start, mut end) = (middle, middle);
            for _ in 0..reach {
                start = largest_donor(&after, flat, start).unwrap_or(start);
                end = downstream(&after, flat, end).unwrap_or(end);
            }
            [start, middle, end]
        }
        None => valley_place(&before, &after),
    };
    let (cirque, open) = match places.cirque.map(index) {
        Some(k) => (k, open_side(&after, k)),
        None => cirque_place(&before, &after),
    };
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
    let mut frames: Vec<(V3, V3, V3)> = views
        .iter()
        .map(|v| frame(direction(&after, v.1)))
        .collect();
    let mut sizes: Vec<(f64, bool)> = frames.iter().map(|_| (HALF_M, false)).collect();
    let shots = fjord_views(out, seed, &before, &after, measured, streams);
    for shot in &shots {
        frames.push(frame(shot.middle));
        sizes.push((shot.half, shot.rivers));
    }
    let big = river_fall(&after);
    let below = big.map(|(lip, next, drop)| {
        let (a, b) = (direction(&after, lip), direction(&after, next));
        println!(
            "seed {seed:#x} river fall: lip face/texel {:?}, {drop:.0} m, drainage {}",
            flat.split(lip),
            after.texels[lip].drainage
        );
        // The patch's middle a third of the way down the reach below the fall.
        (
            a,
            b,
            frame(norm(std::array::from_fn(|k| b[k] + (b[k] - a[k]) * 0.3))),
        )
    });
    // The Planet takes the map; the texels stay beside it.
    let patches = |built: Built| -> (Vec<Patch>, Planet, Vec<Texel>) {
        let Built { map, texels, .. } = built;
        let planet = Planet::new(map).without_plants();
        let patches = frames
            .iter()
            .zip(&sizes)
            .map(|(&f, &(half, rivers))| Patch::of(&planet, &texels, f, half, rivers))
            .collect();
        (patches, planet, texels)
    };
    let (before, ..) = patches(before);
    let (after, planet, texels) = patches(after);
    if let Some((_, _, f)) = below {
        let patch = Patch::of(&planet, &texels, f, 130.0, true);
        write_panels(
            &out.join(format!("river-fall-top-{seed:x}.png")),
            &[patch.top(800)],
            800,
            800,
            &[""],
        );
        // From above the lip's height downstream, back up at the fall.
        let (a, b, _) = below.expect("the fall");
        let lip = local(planet.map(), f, a);
        let next = local(planet.map(), f, b);
        let l = ((next[0] - lip[0]).powi(2) + (next[1] - lip[1]).powi(2))
            .sqrt()
            .max(1.0);
        let way = [(next[0] - lip[0]) / l, (next[1] - lip[1]) / l];
        let middle = [lip[0] * 0.5 + next[0] * 0.5, lip[1] * 0.5 + next[1] * 0.5];
        let clamp = |p: [f64; 2]| p.map(|c| c.clamp(-125.0, 125.0));
        let eye = clamp([middle[0] + way[0] * 70.0, middle[1] + way[1] * 70.0]);
        let target = clamp(middle);
        let above = patch
            .surface(eye[0], eye[1])
            .max(patch.surface(lip[0], lip[1]));
        write_panels(
            &out.join(format!("river-fall-{seed:x}.png")),
            &[patch.view(
                [eye[0], above + 60.0, eye[1]],
                [target[0], patch.surface(target[0], target[1]), target[1]],
            )],
            GROUND_W,
            GROUND_H,
            &[""],
        );
    }
    let count = views.len();
    for (shot, (old, new)) in shots
        .iter()
        .zip(before[count..].iter().zip(&after[count..]))
    {
        let f = frame(shot.middle);
        let at = |(direction, height): (V3, Height)| {
            let p = local(planet.map(), f, direction);
            let y = match height {
                Height::Sea(y) => y,
                Height::Ground(up) => old.surface(p[0], p[1]).max(new.surface(p[0], p[1])) + up,
            };
            [p[0], y, p[1]]
        };
        let (eye, target) = (at(shot.eye), at(shot.target));
        // Without the ice there is no fjord to stand on: that camera would be under the ground.
        let (panels, labels): (Vec<_>, &[&str]) = if shot.name == "hanging-fall" {
            (vec![new.view(eye, target)], &[""])
        } else {
            (
                vec![old.view(eye, target), new.view(eye, target)],
                &["before", "after"],
            )
        };
        write_panels(
            &out.join(format!("{}-{seed:x}.png", shot.name)),
            &panels,
            GROUND_W,
            GROUND_H,
            labels,
        );
    }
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
                    old.read(&old.ground, x, z),
                    new.read(&new.ground, x, z)
                )
                .expect("write");
            }
        }
    }
}

/// The Glaciers as the pictures find them: the texels whose ice is over their ground, in
/// connected pieces, the largest first.
fn ice_pieces(built: &Built, flat: Flat) -> Vec<Vec<usize>> {
    let mut ice: Vec<usize> = built
        .map
        .glaciers()
        .texels()
        .map(|(face, i, j, top)| (flat.index(face, i, j), top))
        .filter(|&(k, top)| top > built.texels[k].elevation)
        .map(|(k, _)| k)
        .collect();
    ice.sort_unstable();
    let mut seen = vec![false; ice.len()];
    let mut pieces = Vec::new();
    for first in 0..ice.len() {
        if std::mem::replace(&mut seen[first], true) {
            continue;
        }
        let mut piece = vec![ice[first]];
        let mut next = 0;
        while next < piece.len() {
            let (face, i, j) = flat.split(piece[next]);
            next += 1;
            for slot in 0..8 {
                let Some((f, a, b)) = built.map.neighbour8(face, i, j, slot) else {
                    continue;
                };
                if let Ok(at) = ice.binary_search(&flat.index(f, a, b))
                    && !std::mem::replace(&mut seen[at], true)
                {
                    piece.push(ice[at]);
                }
            }
        }
        pieces.push(piece);
    }
    pieces.sort_by_key(|p| (std::cmp::Reverse(p.len()), p[0]));
    pieces
}

/// The sea or a lake.
fn wet(texel: Texel) -> bool {
    texel.lake != NO_LAKE || texel.elevation < 0
}

/// The map of the ice: the six faces, the ice in magenta.
fn ice_map(built: &Built, path: &Path) {
    const FACE: usize = 520;
    let flat = Flat {
        size: built.map.size() as usize,
    };
    let block = built.map.size() as f64 / FACE as f64;
    let texel_m = texel_metres(&built.map);
    let mut iced = vec![false; 6 * FACE * FACE];
    for (face, i, j, top) in built.map.glaciers().texels() {
        if top > built.texels[flat.index(face, i, j)].elevation {
            let at = |v: u32| ((f64::from(v) / block) as usize).min(FACE - 1);
            iced[(face * FACE + at(j)) * FACE + at(i)] = true;
        }
    }
    let mut pixels = vec![[0u8; 3]; 6 * FACE * FACE];
    machine::par_fill(&mut pixels, 4 * FACE, machine::threads(), |k| {
        if iced[k] {
            return [235, 40, 190];
        }
        let (face, px, py) = (k / (FACE * FACE), k % FACE, (k / FACE) % FACE);
        let at = |x: usize, y: usize| {
            let v = |p: usize| (((p as f64 + 0.5) * block) as u32).min(built.map.size() - 1);
            built.texels[flat.index(face, v(x), v(y))]
        };
        let texel = at(px, py);
        if wet(texel) {
            return lit(WATER, [0.0, 1.0, 0.0]);
        }
        let h = |x, y| metres(at(x, y).elevation);
        let run = 2.0 * block * texel_m;
        let dx = (h((px + 1).min(FACE - 1), py) - h(px.saturating_sub(1), py)) / run;
        let dy = (h(px, (py + 1).min(FACE - 1)) - h(px, py.saturating_sub(1))) / run;
        lit(
            ground_color(h(px, py), (dx * dx + dy * dy).sqrt()),
            norm([-dx, 1.0, -dy]),
        )
    });
    let panels: Vec<Vec<[u8; 3]>> = pixels.chunks(FACE * FACE).map(<[_]>::to_vec).collect();
    write_panels(path, &panels, FACE, FACE, &[""; 6]);
}

/// The pictures of one seed's Glaciers: a map, a tongue from down its valley, one from above, a
/// cirque, an end at water, and sections along and across.
fn glacier_views(out: &Path, seed: u64, built: Built) {
    let flat = Flat {
        size: built.map.size() as usize,
    };
    ice_map(&built, &out.join(format!("ice-map-{seed:x}.png")));
    let pieces = ice_pieces(&built, flat);
    if pieces.is_empty() {
        println!("seed {seed:#x}: no ice");
        return;
    }
    let texel_m = texel_metres(&built.map);
    let ground = |k: usize| metres(built.texels[k].elevation);
    let direction = |k: usize| {
        let (face, i, j) = flat.split(k);
        built.map.texel_direction(face, i, j)
    };
    let low = |p: &[usize]| {
        *p.iter()
            .min_by_key(|&&k| built.texels[k].elevation)
            .unwrap()
    };
    let high = |p: &[usize]| {
        *p.iter()
            .max_by_key(|&&k| built.texels[k].elevation)
            .unwrap()
    };
    let wet_cells = |p: &[usize]| -> Vec<usize> {
        p.iter()
            .copied()
            .filter(|&k| wet(built.texels[k]))
            .collect()
    };
    let big = pieces
        .iter()
        .find(|p| wet_cells(p).is_empty())
        .unwrap_or(&pieces[0]);
    // A small piece in a bowl: how many of 16 ways out from its middle meet a wall 60 m up.
    let bowl = |p: &[usize]| {
        let (face, i, j) = flat.split(p[p.len() / 2]);
        let most = built.map.size() as i64 - 1;
        let mean = p.iter().map(|&k| ground(k)).sum::<f64>() / p.len() as f64;
        (0..16)
            .filter(|&way| {
                let angle = f64::from(way) * std::f64::consts::TAU / 16.0;
                (2..=12).any(|step| {
                    let out = f64::from(step) * 50.0 / texel_m;
                    let a = (i64::from(i) + (angle.cos() * out) as i64).clamp(0, most) as u32;
                    let b = (i64::from(j) + (angle.sin() * out) as i64).clamp(0, most) as u32;
                    ground(flat.index(face, a, b)) > mean + 60.0
                })
            })
            .count()
    };
    let cell_km2 = texel_m * texel_m / 1e6;
    let cirque = pieces
        .iter()
        .filter(|p| (0.1..0.8).contains(&(p.len() as f64 * cell_km2)) && wet_cells(p).is_empty())
        // Compact: its head within 700 m of its foot.
        .filter(|p| {
            let (a, b) = (direction(high(p)), direction(low(p)));
            let radius = f64::from(built.map.radius()) / VOXELS_PER_METRE;
            (0..3).map(|n| (a[n] - b[n]).powi(2)).sum::<f64>().sqrt() * radius < 700.0
        })
        .max_by_key(|p| (bowl(p), p.len()));
    // A small Glacier with a wide front: its end at water is what the view shows.
    let water = pieces
        .iter()
        .filter(|p| p.len() as f64 * cell_km2 < 4.0 && wet_cells(p).len() > 8)
        .max_by_key(|p| wet_cells(p).len())
        .or_else(|| pieces.iter().find(|p| wet_cells(p).len() > 8));

    // The frames to draw, before the Planet takes the map.
    let map = &built.map;
    let centre = |f: (V3, V3, V3), cells: &[usize]| -> [f64; 2] {
        let mut sum = [0.0; 2];
        for &k in cells {
            let p = local(map, f, direction(k));
            sum = [sum[0] + p[0], sum[1] + p[1]];
        }
        sum.map(|s| s / cells.len().max(1) as f64)
    };
    let unit = |v: [f64; 2]| {
        let l = (v[0] * v[0] + v[1] * v[1]).sqrt().max(1e-9);
        [v[0] / l, v[1] / l]
    };
    let near = |cells: &[usize], of: usize, metres_near: f64| -> Vec<usize> {
        let f = frame(direction(of));
        cells
            .iter()
            .copied()
            .filter(|&k| {
                let p = local(map, f, direction(k));
                p[0].hypot(p[1]) < metres_near
            })
            .collect()
    };
    let describe = |name: &str, piece: &[usize]| {
        let (lo, hi) = (low(piece), high(piece));
        println!(
            "seed {seed:#x} {name}: {} texels ({:.2} km²), tongue at face/i/j {:?} {:.0} m, head \
             {:?} {:.0} m, {} texels over water",
            piece.len(),
            piece.len() as f64 * cell_km2,
            flat.split(lo),
            ground(lo),
            flat.split(hi),
            ground(hi),
            wet_cells(piece).len()
        );
    };
    // Each view: its name, its frame, its half width, eye and target in the frame's metres, and
    // the eye's and target's height above what is there.
    let mut views: Vec<(&str, (V3, V3, V3), f64, [f64; 2], [f64; 2], f64, f64)> = Vec::new();
    {
        describe("tongue", big);
        let tongue = low(big);
        let f = frame(direction(tongue));
        let at = local(map, f, direction(tongue));
        let up = centre(f, &near(big, tongue, 1200.0));
        let way = unit([up[0] - at[0], up[1] - at[1]]);
        let step = |d: f64| [at[0] + way[0] * d, at[1] + way[1] * d];
        views.push(("tongue", f, 1600.0, step(-700.0), step(350.0), 180.0, 0.0));
    }
    let above = {
        let f = frame(direction(big[big.len() / 2]));
        let middle = centre(f, big);
        let f = frame(norm(std::array::from_fn(|a| {
            let radius = f64::from(map.radius()) / VOXELS_PER_METRE;
            f.0[a] + f.1[a] * middle[0] / radius + f.2[a] * middle[1] / radius
        })));
        let extent = big
            .iter()
            .map(|&k| {
                let p = local(map, f, direction(k));
                p[0].abs().max(p[1].abs())
            })
            .fold(0.0, f64::max);
        (f, (extent + 300.0).clamp(1200.0, 4000.0))
    };
    if let Some(piece) = cirque {
        describe("cirque", piece);
        let f = frame(direction(piece[piece.len() / 2]));
        let at = local(map, f, direction(high(piece)));
        let to = local(map, f, direction(low(piece)));
        let middle = centre(f, piece);
        let way = unit([to[0] - at[0], to[1] - at[1]]);
        let step = |d: f64| [middle[0] + way[0] * d, middle[1] + way[1] * d];
        views.push(("cirque", f, 1600.0, step(800.0), step(-100.0), 350.0, 0.0));
    } else {
        println!("seed {seed:#x}: no cirque of ice");
    }
    if let Some(piece) = water {
        describe("water", piece);
        let cells = wet_cells(piece);
        let middle = cells[cells.len() / 2];
        let f = frame(direction(middle));
        let cliff = centre(f, &near(&cells, middle, 300.0));
        // Out over the water: toward the water near by with no ice.
        let (face, i, j) = flat.split(middle);
        let reach = (500.0 / texel_m) as i64;
        let most = map.size() as i64 - 1;
        let mut open = Vec::new();
        for dj in -reach..=reach {
            for di in -reach..=reach {
                let a = (i64::from(i) + di).clamp(0, most) as u32;
                let b = (i64::from(j) + dj).clamp(0, most) as u32;
                let k = flat.index(face, a, b);
                if wet(built.texels[k]) && piece.binary_search(&k).is_err() && !piece.contains(&k) {
                    open.push(k);
                }
            }
        }
        let out_at = centre(f, &open);
        let way = unit([out_at[0] - cliff[0], out_at[1] - cliff[1]]);
        let step = |d: f64| [cliff[0] + way[0] * d, cliff[1] + way[1] * d];
        views.push(("water", f, 1200.0, step(450.0), step(-50.0), 90.0, 10.0));
        // The same end from high up, where the whole of its front shows.
        views.push((
            "water-above",
            f,
            1200.0,
            step(500.0),
            step(-100.0),
            450.0,
            0.0,
        ));
        views.push(("water-front", f, 1200.0, step(600.0), step(0.0), 45.0, 10.0));
    } else {
        println!("seed {seed:#x}: no Glacier ends at water");
    }
    // The same end from above: the outline of the ice over the water.
    let water_at = water.map(|piece| {
        let cells = wet_cells(piece);
        frame(direction(cells[cells.len() / 2]))
    });
    // The line down the largest Glacier: from its head along the routing, past its end.
    let mut line = vec![high(big)];
    let mut past = 0;
    while past < 20 && line.len() < 4000 {
        let Some(next) = downstream(&built, flat, *line.last().unwrap()) else {
            break;
        };
        past += usize::from(!big.contains(&next));
        line.push(next);
    }
    let line: Vec<V3> = line.iter().map(|&k| direction(k)).collect();

    let Built { map, texels, .. } = built;
    let planet = Planet::new(map).without_plants();
    for (name, f, half, eye, target, above_m, aim) in views {
        let patch = Patch::of(&planet, &texels, f, half, name != "cirque");
        let at = |p: [f64; 2], up: f64| [p[0], patch.surface(p[0], p[1]) + up, p[1]];
        write_panels(
            &out.join(format!("{name}-{seed:x}.png")),
            &[patch.view(at(eye, above_m), at(target, aim))],
            GROUND_W,
            GROUND_H,
            &[""],
        );
    }
    let mut tops = vec![("above", above)];
    tops.extend(water_at.map(|f| ("water-map", (f, 900.0))));
    for (name, (f, half)) in tops {
        let patch = Patch::of(&planet, &texels, f, half, false);
        write_panels(
            &out.join(format!("{name}-{seed:x}.png")),
            &[patch.top(900)],
            900,
            900,
            &[""],
        );
    }

    // Sections: the ground and the ice's top, in metres above the sea.
    let radius = planet.sea_radius() / VOXELS_PER_METRE;
    let mut cache = PictureGround::default();
    let mut sample = |d: V3| {
        let ground = planet.ground_height_cached(d, &mut cache) / VOXELS_PER_METRE;
        let ice = planet.map().fields_at(d).ice / VOXELS_PER_METRE;
        (ground, (ice > ground).then_some(ice))
    };
    const GROUND: V3 = [0.45, 0.33, 0.22];
    const ICE: V3 = [0.15, 0.50, 0.90];
    let mut section = |name: &str, points: &[(f64, V3)]| {
        // The ice as one line for each stretch of it, so that nothing is drawn where there is none.
        let (mut ground, mut ice) = (Vec::new(), vec![Vec::new()]);
        let mut thick = 0.0f64;
        for &(x, d) in points {
            let (g, top) = sample(d);
            ground.push((x, g));
            match (top, ice.last_mut()) {
                (Some(top), Some(run)) => {
                    run.push((x, top));
                    thick = thick.max(top - g);
                }
                (None, Some(run)) if !run.is_empty() => ice.push(Vec::new()),
                _ => {}
            }
        }
        println!("seed {seed:#x} {name}: thickest {thick:.0} m");
        let span = points.last().map_or(1.0, |p| p.0) - points[0].0;
        let heights = ground.iter().chain(ice.iter().flatten()).map(|p| p.1);
        let rise = heights.clone().fold(f64::MIN, f64::max) - heights.fold(f64::MAX, f64::min);
        let every = [
            if span > 3000.0 { 500.0 } else { 100.0 },
            if rise > 1000.0 { 500.0 } else { 50.0 },
        ];
        let mut lines = vec![(GROUND, ground)];
        lines.extend(
            (ice.into_iter())
                .filter(|run| !run.is_empty())
                .map(|run| (ICE, run)),
        );
        plot(&out.join(format!("{name}-{seed:x}.png")), &lines, every);
    };
    let mut along = Vec::new();
    let mut run = 0.0;
    for pair in line.windows(2) {
        let gone = (0..3)
            .map(|a| (pair[1][a] - pair[0][a]).powi(2))
            .sum::<f64>()
            .sqrt()
            * radius;
        for s in 0..8 {
            let t = f64::from(s) / 8.0;
            let d = norm(std::array::from_fn(|a| {
                pair[0][a] + (pair[1][a] - pair[0][a]) * t
            }));
            along.push((run + gone * t, d));
        }
        run += gone;
    }
    if along.len() > 1 {
        section("section-along", &along);
    }
    // Across, a third of the way up from the end, at right angles to the line there.
    if line.len() > 30 {
        let k = (line.len() - 20) * 2 / 3;
        let f = frame(line[k]);
        let tangent = |d: V3| [dot(d, f.1) / dot(d, f.0), dot(d, f.2) / dot(d, f.0)];
        let (a, b) = (tangent(line[k - 6]), tangent(line[k + 6]));
        let way = unit([b[0] - a[0], b[1] - a[1]]);
        let across: Vec<(f64, V3)> = (-250..=250)
            .map(|s| {
                let x = f64::from(s) * 2.0;
                let d = norm(std::array::from_fn(|n| {
                    f.0[n] + (f.1[n] * -way[1] + f.2[n] * way[0]) * x / radius
                }));
                (x, d)
            })
            .collect();
        section("section-across", &across);
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(args.next().expect("OUT_DIR"));
    let mut size = 4096;
    let mut ground = false;
    let mut glaciers = false;
    let mut seeds = Vec::new();
    let mut places = Places::default();
    while let Some(arg) = args.next() {
        let mut place = || {
            let text = args.next().expect("FACE,I,J");
            let mut parts = text.split(',').map(|p| p.parse::<u32>().expect("FACE,I,J"));
            let mut next = || parts.next().expect("FACE,I,J");
            (next() as usize, next(), next())
        };
        match arg.as_str() {
            "--cirque" => places.cirque = Some(place()),
            "--valley" => places.valley = Some(place()),
            "--size" => size = args.next().and_then(|s| s.parse().ok()).expect("--size N"),
            "--ground" => ground = true,
            "--glaciers" => glaciers = true,
            seed => seeds.push(
                u64::from_str_radix(seed.trim_start_matches("0x"), 16).expect("a seed in hex"),
            ),
        }
    }
    std::fs::create_dir_all(&out).expect("OUT_DIR");
    for (n, &seed) in seeds.iter().enumerate() {
        if glaciers {
            let after = build(seed, size, true);
            println!(
                "seed {seed:#x}: {:?}, {} bytes",
                after.glaciers,
                after.map.glaciers().bytes()
            );
            glacier_views(&out, seed, after);
            continue;
        }
        let before = build(seed, size, false);
        let after = build(seed, size, true);
        report_lakes(seed, &before, "without ice");
        let bodies = report_lakes(seed, &after, "with ice");
        let (measured, streams) = report_fjords(seed, &after);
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
            ground_views(
                &out, seed, before, after, &bodies, places, &measured, &streams,
            );
        }
    }
}
