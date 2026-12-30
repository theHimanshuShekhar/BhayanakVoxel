//! Trial #562, not for main: whole-number GPU ground tile heights and a level-0 brick fill.
//!
//! `cargo run --release -p render --example ground_gpu_trial [-- OPTIONS]`
//!
//! Part 2a adds, for the second-driver check:
//! - `--backend vulkan|dx12` (default vulkan)
//! - `--adapter N`: the adapter at this place in the printed list
//! - `--fallback`: the software adapter (WARP on DX12, lavapipe on Vulkan if installed)
//! - `--exact`: only compare GPU and CPU values, then stop (exit code 1 if any differ)
//! - `--small`: with `--exact`, a small set (every 8th tile, 512 real bricks)
//!
//! 1. Tile heights: the CPU makes each tile point's direction and lattice point in f64 (the
//!    cube-sphere tile definition of #561), uploads `at` and `level`, and the compute shader
//!    evaluates the seven fixed-point detail octaves. The same function runs on the CPU; every
//!    output is compared (must be 0 differences). The fixed sum is also compared with today's f64
//!    detail sum for accuracy.
//! 2. Tile timings: GPU timestamps, end-to-end ask-to-usable wall time, CPU all threads, and the
//!    4 ms per frame budget.
//! 3. Brick fill: a level-0 ground brick filled from tile points by the core of #561's
//!    `brick_from_tiles` (Patch blend, water, sea ice, per-Biome Material by depth; no Province
//!    beds' layers, Caves, Formations or Glaciers), on GPU and CPU, compared every Voxel and timed.
//!
//! Trial code only: it changes nothing in the game or the generator.

#![allow(clippy::disallowed_methods)]

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Instant;

use brick_store::{BrickCoord, Material, VOXELS_PER_METRE, VoxelCoord};
use bytemuck::{Pod, Zeroable};
use planet_gen::biomes;
use planet_gen::planet::{DEEP_ROCK, ICE, PictureGround, Planet, SNOW, WATER};
use planet_gen::world_map::{self, cache};
use wgpu::util::DeviceExt;

const TILE_WGSL: &str = include_str!("ground_gpu_trial_tile.wgsl");
const FILL_WGSL: &str = include_str!("ground_gpu_trial_fill.wgsl");

const SEED: u64 = 0xB4A7_A9AC;
const TILE: i64 = 64;
const CELL: i64 = 1 << 16;
const UNIT: i32 = 256;
const NO_WATER: i32 = i32::MIN;
// A level-0 brick is 7 Voxels across at its corners; the cube-sphere's atan projection stretches
// that by at most sqrt(3) near a cube corner (sea / |p[major]| <= sqrt(3)), so the corner span is
// at most 7*sqrt(3) = 12.13 tile cells, and patch_range adds 4 points: at most 17. 20 leaves room.
const MAX_PATCH: usize = 20;
const PATCH_NODES: usize = MAX_PATCH * MAX_PATCH;
const BRICK_VOXELS: usize = 512;
const F_ONE: u32 = 1 << 14;
const F_HALF: u32 = 1 << 13;

// ---------------------------------------------------------------------------------------------
// Fixed-point detail octaves: the CPU twin of the tile shader.

const CELLS: [i32; 7] = [2048, 1024, 512, 256, 128, 64, 32];
const SHIFTS: [u32; 7] = [11, 10, 9, 8, 7, 6, 5];
const FACTORS: [i32; 7] = [44948, 22474, 11237, 5619, 2809, 1405, 702];

const GRAD_I: [[i32; 3]; 16] = [
    [1, 1, 0],
    [-1, 1, 0],
    [1, -1, 0],
    [-1, -1, 0],
    [1, 0, 1],
    [-1, 0, 1],
    [1, 0, -1],
    [-1, 0, -1],
    [0, 1, 1],
    [0, -1, 1],
    [0, 1, -1],
    [0, -1, -1],
    [1, 1, 0],
    [0, -1, 1],
    [-1, 1, 0],
    [0, -1, -1],
];

const PRIME_X: u64 = 0x5205_402B_9270_C86F;
const PRIME_Y: u64 = 0x598C_D327_0038_17B5;
const PRIME_Z: u64 = 0x5BCC_226E_9FA0_BACB;
const HASH_MULTIPLIER: u64 = 0x53A3_F72D_EEC5_46F5;

const GRADIENTS_F64: [[f64; 3]; 16] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
    [1.0, 1.0, 0.0],
    [0.0, -1.0, 1.0],
    [-1.0, 1.0, 0.0],
    [0.0, -1.0, -1.0],
];
const VALUE_BOUND: f64 = 1.224_744_871_391_59;
const LIFT: f64 = 1.68;
const UNIT_F64: f64 = LIFT / VALUE_BOUND;

fn detail_salts(planet_seed: u64) -> [u64; 7] {
    let seed = planet_seed ^ 0x6a09_e667_f3bc_c908;
    std::array::from_fn(|k| seed ^ ((k as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)))
}

fn fade_fixed(t: u32) -> u32 {
    let t2 = (t * t + F_HALF) >> 14;
    let t3 = (t2 * t + F_HALF) >> 14;
    let poly = 6 * t2 + 10 * F_ONE - 15 * t;
    (t3 * poly + F_HALF) >> 14
}

fn lerp_fixed(t: i32, a: i32, b: i32) -> i32 {
    a + (((b - a) * t + F_HALF as i32) >> 14)
}

fn fixed_noise(seed: u64, at: [i32; 3], k: usize) -> i32 {
    let cell = CELLS[k];
    let shift = SHIFTS[k];
    let lat = at.map(|p| p >> shift);
    let t: [u32; 3] = std::array::from_fn(|a| ((at[a] & (cell - 1)) as u32) << (14 - shift));
    let u = t.map(fade_fixed);
    let base_x = (lat[0] as i64 as u64).wrapping_mul(PRIME_X);
    let base_y = (lat[1] as i64 as u64).wrapping_mul(PRIME_Y);
    let base_z = (lat[2] as i64 as u64).wrapping_mul(PRIME_Z);
    let mut a = [0_i32; 8];
    for (i, slot) in a.iter_mut().enumerate() {
        let cx = if i & 1 != 0 {
            base_x.wrapping_add(PRIME_X)
        } else {
            base_x
        };
        let cy = if i & 2 != 0 {
            base_y.wrapping_add(PRIME_Y)
        } else {
            base_y
        };
        let cz = if i & 4 != 0 {
            base_z.wrapping_add(PRIME_Z)
        } else {
            base_z
        };
        let h = (seed ^ cx ^ cy ^ cz).wrapping_mul(HASH_MULTIPLIER);
        let g = GRAD_I[((h >> 60) & 15) as usize];
        let dx = t[0] as i32 - ((i & 1) as i32) * F_ONE as i32;
        let dy = t[1] as i32 - (((i >> 1) & 1) as i32) * F_ONE as i32;
        let dz = t[2] as i32 - (((i >> 2) & 1) as i32) * F_ONE as i32;
        *slot = g[0] * dx + g[1] * dy + g[2] * dz;
    }
    let ui = u.map(|v| v as i32);
    let x0 = lerp_fixed(ui[0], a[0], a[1]);
    let x1 = lerp_fixed(ui[0], a[2], a[3]);
    let x2 = lerp_fixed(ui[0], a[4], a[5]);
    let x3 = lerp_fixed(ui[0], a[6], a[7]);
    let y0 = lerp_fixed(ui[1], x0, x1);
    let y1 = lerp_fixed(ui[1], x2, x3);
    lerp_fixed(ui[2], y0, y1)
}

fn round_div10(x: i32) -> i32 {
    if x >= 0 { (x + 5) / 10 } else { (x - 5) / 10 }
}

/// The whole-number detail sum of one tile point, in 1/256 Voxel above sea level.
fn fixed_height(salts: &[u64; 7], at: [i32; 3], level: u32) -> i32 {
    let min_cell = 2_i32 << level;
    let mut sum = 0_i32;
    for (k, cell) in CELLS.into_iter().enumerate() {
        if cell < min_cell {
            continue;
        }
        let n = fixed_noise(salts[k], at, k);
        let mag = (n.abs() * FACTORS[k] + 512) >> 10;
        let contrib = if k < 3 {
            2 * mag - cell * UNIT
        } else if n < 0 {
            -mag
        } else {
            mag
        };
        sum += contrib;
    }
    round_div10(sum)
}

fn fade_f64(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp_f64(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

fn f64_noise(seed: u64, at: [i32; 3], k: usize) -> f64 {
    let cell = CELLS[k];
    let shift = SHIFTS[k];
    let lat = at.map(|p| p >> shift);
    let inverse = 1.0 / f64::from(cell);
    let f: [f64; 3] = std::array::from_fn(|a| f64::from(at[a] & (cell - 1)) * inverse);
    let u = f.map(fade_f64);
    let base_x = (lat[0] as i64 as u64).wrapping_mul(PRIME_X);
    let base_y = (lat[1] as i64 as u64).wrapping_mul(PRIME_Y);
    let base_z = (lat[2] as i64 as u64).wrapping_mul(PRIME_Z);
    let mut a = [0.0_f64; 8];
    for (i, slot) in a.iter_mut().enumerate() {
        let cx = if i & 1 != 0 {
            base_x.wrapping_add(PRIME_X)
        } else {
            base_x
        };
        let cy = if i & 2 != 0 {
            base_y.wrapping_add(PRIME_Y)
        } else {
            base_y
        };
        let cz = if i & 4 != 0 {
            base_z.wrapping_add(PRIME_Z)
        } else {
            base_z
        };
        let h = (seed ^ cx ^ cy ^ cz).wrapping_mul(HASH_MULTIPLIER);
        let g = GRADIENTS_F64[((h >> 60) & 15) as usize];
        let dx = f[0] - ((i & 1) as f64);
        let dy = f[1] - (((i >> 1) & 1) as f64);
        let dz = f[2] - (((i >> 2) & 1) as f64);
        *slot = g[0] * dx + g[1] * dy + g[2] * dz;
    }
    let x0 = lerp_f64(u[0], a[0], a[1]);
    let x1 = lerp_f64(u[0], a[2], a[3]);
    let x2 = lerp_f64(u[0], a[4], a[5]);
    let x3 = lerp_f64(u[0], a[6], a[7]);
    let y0 = lerp_f64(u[1], x0, x1);
    let y1 = lerp_f64(u[1], x2, x3);
    lerp_f64(u[2], y0, y1)
}

/// Today's f64 detail sum (the seven octaves, unscaled), in Voxels above sea level.
fn f64_height(salts: &[u64; 7], at: [i32; 3], level: u32) -> f64 {
    let size = f64::from(1_u32 << level);
    let mut total = 0.0;
    for (k, cell) in CELLS.into_iter().enumerate() {
        if f64::from(cell) * 2.0 < 4.0 * size {
            continue;
        }
        let n = f64_noise(salts[k], at, k) * UNIT_F64;
        let shape = if k < 3 { 2.0 * n.abs() - 1.0 } else { n };
        total += f64::from(cell) * 2.0 * 0.05 * shape;
    }
    total
}

// ---------------------------------------------------------------------------------------------
// Tile definition from #561.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct TileKey {
    level: u8,
    face: u8,
    at: [i32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct PointIn {
    at: [i32; 3],
    level: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Salts {
    rows: [[u32; 4]; 7],
}

fn round_i32(x: f64) -> i32 {
    (x + 0.499_999_999_999_999_94_f64.copysign(x)) as i32
}

fn distance(point: [f64; 3]) -> f64 {
    (point[0] * point[0] + point[1] * point[1] + point[2] * point[2]).sqrt()
}

fn normalize(v: [f64; 3]) -> [f64; 3] {
    let len = distance(v);
    v.map(|c| c / len)
}

fn tile_key_of_place(face: u8, level: u8, pi: i64, pj: i64) -> TileKey {
    TileKey {
        level,
        face,
        at: [pi.div_euclid(TILE) as i32, pj.div_euclid(TILE) as i32],
    }
}

fn tile_key_for_direction(up: [f64; 3], level: u8, sea: f64) -> TileKey {
    let major = (0..3)
        .max_by(|&a, &b| up[a].abs().total_cmp(&up[b].abs()))
        .unwrap_or(0);
    let face = (2 * major + usize::from(up[major] < 0.0)) as u8;
    let size = f64::from(1_u32 << level);
    let along = |a: usize| (up[a] / up[major].abs()).atan() * sea / size;
    let pi = along((major + 1) % 3).floor() as i64;
    let pj = along((major + 2) % 3).floor() as i64;
    tile_key_of_place(face, level, pi, pj)
}

fn tile_points(key: TileKey, sea: f64) -> Vec<PointIn> {
    let size = f64::from(1_u32 << key.level);
    let sea_lattice = sea / 2.0;
    let major = usize::from(key.face / 2);
    let sign = if key.face.is_multiple_of(2) {
        1.0
    } else {
        -1.0
    };
    let mut out = Vec::with_capacity((TILE * TILE) as usize);
    for j in 0..TILE {
        for i in 0..TILE {
            let place = [
                i64::from(key.at[0]) * TILE + i,
                i64::from(key.at[1]) * TILE + j,
            ];
            let mut through = [0.0; 3];
            through[major] = sign;
            through[(major + 1) % 3] = (place[0] as f64 * size / sea).tan();
            through[(major + 2) % 3] = (place[1] as f64 * size / sea).tan();
            let up = normalize(through);
            let at = up.map(|c| round_i32(c * sea_lattice));
            out.push(PointIn {
                at,
                level: u32::from(key.level),
            });
        }
    }
    out
}

fn test_tiles(planet: &Planet) -> Vec<TileKey> {
    let sea = planet.sea_radius();
    let mut keys = Vec::new();
    // Every face at levels 0 to 8: the centre, the four edge middles, and the four corners.
    for level in 0..=8_u8 {
        let size = f64::from(1_u32 << level);
        let edge = ((sea * std::f64::consts::FRAC_PI_4 / size).floor() as i64) - 4;
        for face in 0..6_u8 {
            for (pi, pj) in [
                (0, 0),
                (edge, 0),
                (-edge, 0),
                (0, edge),
                (0, -edge),
                (edge, edge),
                (-edge, edge),
                (edge, -edge),
                (-edge, -edge),
            ] {
                keys.push(tile_key_of_place(face, level, pi, pj));
            }
        }
    }
    // The Spawn, face centres and map texels, and cube corners and edges, at levels 0 to 5.
    let map = planet.map();
    let size = map.size();
    let mut dirs = vec![normalize(planet.spawn())];
    for face in 0..6 {
        dirs.push(map.texel_direction(face, size / 2, size / 2));
        dirs.push(map.texel_direction(face, size / 3, size / 5));
        dirs.push(map.texel_direction(face, 106.min(size - 1), 3629.min(size - 1)));
    }
    for x in [-1.0, 1.0] {
        for y in [-1.0, 1.0] {
            for z in [-1.0, 1.0] {
                dirs.push(normalize([x, y, z]));
            }
        }
    }
    for axis in 0..3 {
        for sign in [-1.0, 1.0] {
            for other in [-1.0, 1.0] {
                let mut d = [0.0; 3];
                d[axis] = sign;
                d[(axis + 1) % 3] = other;
                dirs.push(normalize(d));
            }
        }
    }
    for level in 0..=5_u8 {
        for &dir in &dirs {
            keys.push(tile_key_for_direction(dir, level, sea));
        }
    }
    keys.sort_unstable();
    keys.dedup();
    keys
}

// ---------------------------------------------------------------------------------------------
// Fill prototype: core of #561's brick_from_tiles for level 0.

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct NodeGpu {
    height: i32,
    water: i32,
    info: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct BrickGpu {
    corners: [[i32; 4]; 8],
    low: [i32; 2],
    size: [i32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct BiomeRowGpu {
    surface_end: i32,
    subsoil_end: i32,
    bank: i32,
    bedrock: i32,
    turf_depth: i32,
    turf_material: i32,
    layer_count: u32,
    pad0: u32,
    layer_end: [i32; 6],
    layer_material: [i32; 6],
}

fn biome_rows() -> Vec<BiomeRowGpu> {
    let table = biomes::table();
    table
        .ids()
        .map(|id| {
            let row = table.get(id);
            assert!(row.strata.len() <= 6);
            let mut layer_end = [0_i32; 6];
            let mut layer_material = [0_i32; 6];
            for (k, &(end, material)) in row.strata.iter().enumerate() {
                layer_end[k] = end * UNIT;
                layer_material[k] = i32::from(material.0);
            }
            let (turf_depth, turf_material) = match row.turf {
                Some(turf) => (
                    (turf.depth * f64::from(UNIT)).round() as i32,
                    i32::from(turf.material.0),
                ),
                None => (-1, -1),
            };
            BiomeRowGpu {
                surface_end: row.strata[0].0 * UNIT,
                subsoil_end: row.strata[1].0 * UNIT,
                bank: i32::from(row.bank.0),
                bedrock: i32::from(row.bedrock.0),
                turf_depth,
                turf_material,
                layer_count: row.strata.len() as u32,
                pad0: 0,
                layer_end,
                layer_material,
            }
        })
        .collect()
}

fn units_i64(voxels: f64) -> i64 {
    (voxels * f64::from(UNIT)).round() as i64
}

fn units_i32(voxels: f64) -> i32 {
    units_i64(voxels) as i32
}

struct RawCorners {
    at: [[i64; 3]; 8],
    face: u8,
    low: [i64; 2],
    size: [i32; 2],
}

/// #561 `Planet::corners8` and `patch_range` for a level-0 brick.
fn raw_corners(planet: &Planet, coord: BrickCoord) -> RawCorners {
    let first = coord.0.map(|c| f64::from(c) * 8.0);
    let middle: [f64; 3] = std::array::from_fn(|a| first[a] + 3.5);
    let major = (0..3)
        .max_by(|&a, &b| middle[a].abs().total_cmp(&middle[b].abs()))
        .unwrap_or(0);
    let face = (2 * major + usize::from(middle[major] < 0.0)) as u8;
    let sea = planet.sea_radius();
    let scale = sea * CELL as f64;
    let mut at = [[0_i64; 3]; 8];
    for (i, slot) in at.iter_mut().enumerate() {
        let far = [
            f64::from((i & 1) as u8),
            f64::from(((i >> 1) & 1) as u8),
            f64::from(((i >> 2) & 1) as u8),
        ];
        let p: [f64; 3] = std::array::from_fn(|a| first[a] + far[a] * 7.0);
        let along = |a: usize| ((p[a] / p[major].abs()).atan() * scale).round() as i64;
        slot[0] = along((major + 1) % 3);
        slot[1] = along((major + 2) % 3);
        slot[2] = units_i64(distance(p) - sea);
    }
    let mut low = [0_i64; 2];
    let mut high = [0_i64; 2];
    for a in 0..2 {
        let lo = at.iter().map(|c| c[a]).min().unwrap_or(0);
        let hi = at.iter().map(|c| c[a]).max().unwrap_or(0);
        low[a] = lo.div_euclid(CELL) - 1;
        high[a] = hi.div_euclid(CELL) + 2;
    }
    let size = [(high[0] - low[0] + 1) as i32, (high[1] - low[1] + 1) as i32];
    assert!(
        (size[0] as usize) <= MAX_PATCH && (size[1] as usize) <= MAX_PATCH,
        "patch {size:?} is larger than {MAX_PATCH}"
    );
    RawCorners {
        at,
        face,
        low,
        size,
    }
}

fn tile_node(
    planet: &Planet,
    face: u8,
    cell_i: i64,
    cell_j: i64,
    picture: &mut PictureGround,
) -> NodeGpu {
    let sea = planet.sea_radius();
    let major = usize::from(face / 2);
    let sign = if face.is_multiple_of(2) { 1.0 } else { -1.0 };
    let mut through = [0.0; 3];
    through[major] = sign;
    through[(major + 1) % 3] = (cell_i as f64 / sea).tan();
    through[(major + 2) % 3] = (cell_j as f64 / sea).tan();
    let up = normalize(through);
    let point = up.map(|c| c * sea);
    let (height, water) = planet.ground_and_water_cached(point, picture);
    let biome = planet.biome_at(point, 1.0);
    NodeGpu {
        height: units_i32(height),
        water: if water.is_finite() {
            units_i32(water)
        } else {
            NO_WATER
        },
        // `biome_at` is the top Biome; without a public way to ask the column's own Biome, use it
        // for both, and leave the yes-or-no flags to the synthetic bricks (which test every flag).
        info: u32::from(biome.0) | (u32::from(biome.0) << 8),
    }
}

fn make_fill_brick(
    planet: &Planet,
    coord: BrickCoord,
    node_cache: &mut HashMap<(u8, i64, i64), NodeGpu>,
    picture: &mut PictureGround,
) -> (BrickGpu, [NodeGpu; PATCH_NODES]) {
    let raw = raw_corners(planet, coord);
    let origin = [raw.low[0] * CELL, raw.low[1] * CELL];
    let mut corners = [[0_i32; 4]; 8];
    for (i, c) in corners.iter_mut().enumerate() {
        c[0] = (raw.at[i][0] - origin[0]) as i32;
        c[1] = (raw.at[i][1] - origin[1]) as i32;
        c[2] = raw.at[i][2] as i32;
    }
    let mut nodes = [NodeGpu::zeroed(); PATCH_NODES];
    for j in 0..raw.size[1] {
        for i in 0..raw.size[0] {
            let cell_i = raw.low[0] + i64::from(i);
            let cell_j = raw.low[1] + i64::from(j);
            let key = (raw.face, cell_i, cell_j);
            let node = *node_cache
                .entry(key)
                .or_insert_with(|| tile_node(planet, raw.face, cell_i, cell_j, picture));
            nodes[(i + j * raw.size[0]) as usize] = node;
        }
    }
    (
        BrickGpu {
            corners,
            low: [0, 0],
            size: raw.size,
        },
        nodes,
    )
}

fn synthetic_bricks(count: usize, biome_count: u32) -> (Vec<BrickGpu>, Vec<NodeGpu>) {
    let mut rng = 0x1234_5678_9abc_def0_u64;
    let mut next = || -> u32 {
        rng = rng
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (rng >> 32) as u32
    };
    let mut bricks = Vec::with_capacity(count);
    let mut nodes = Vec::with_capacity(count * PATCH_NODES);
    for _ in 0..count {
        let mut brick = BrickGpu {
            corners: [[0; 4]; 8],
            low: [0, 0],
            size: [MAX_PATCH as i32, MAX_PATCH as i32],
        };
        for corner in &mut brick.corners {
            corner[0] = (next() % ((MAX_PATCH as u32) * 65536)) as i32;
            corner[1] = (next() % ((MAX_PATCH as u32) * 65536)) as i32;
            corner[2] = next() as i32 % 40_000 - 20_000;
        }
        bricks.push(brick);
        for _ in 0..PATCH_NODES {
            let height = next() as i32 % 60_000 - 30_000;
            let water = if next() % 4 == 0 {
                NO_WATER
            } else {
                next() as i32 % 20_000 - 10_000
            };
            let biome = next() % biome_count;
            let own = next() % biome_count;
            let flags = next() & 0x3f;
            nodes.push(NodeGpu {
                height,
                water,
                info: biome | (own << 8) | (flags << 16),
            });
        }
    }
    (bricks, nodes)
}

// CPU fill reference, matching the WGSL.

fn blend4_cpu(a0: i32, a1: i32, a2: i32, a3: i32, u: u32, v: u32) -> i32 {
    let u = i64::from(u);
    let v = i64::from(v);
    let low = i64::from(a0) * (CELL - u) + i64::from(a1) * u;
    let high = i64::from(a2) * (CELL - u) + i64::from(a3) * u;
    ((low * (CELL - v) + high * v) >> 32) as i32
}

fn mix7_cpu(from: i32, to: i32, t: i32) -> i32 {
    from + ((to - from) * t).div_euclid(7)
}

fn voxel_at_cpu(brick: &BrickGpu, local: [i32; 3]) -> [i32; 3] {
    std::array::from_fn(|axis| {
        let x0 = mix7_cpu(brick.corners[0][axis], brick.corners[1][axis], local[0]);
        let x2 = mix7_cpu(brick.corners[2][axis], brick.corners[3][axis], local[0]);
        let x4 = mix7_cpu(brick.corners[4][axis], brick.corners[5][axis], local[0]);
        let x6 = mix7_cpu(brick.corners[6][axis], brick.corners[7][axis], local[0]);
        let y0 = mix7_cpu(x0, x2, local[1]);
        let y4 = mix7_cpu(x4, x6, local[1]);
        mix7_cpu(y0, y4, local[2])
    })
}

fn patch_node_cpu(nodes: &[NodeGpu], brick: &BrickGpu, i: i32, j: i32) -> NodeGpu {
    let ci = (i - brick.low[0]).clamp(0, brick.size[0] - 1);
    let cj = (j - brick.low[1]).clamp(0, brick.size[1] - 1);
    nodes[(ci + cj * brick.size[0]) as usize]
}

fn patch_sample_cpu(nodes: &[NodeGpu], brick: &BrickGpu, at: [i32; 3]) -> (i32, i32, NodeGpu) {
    let i = at[0] >> 16;
    let j = at[1] >> 16;
    let u = (at[0] & 0xffff) as u32;
    let v = (at[1] & 0xffff) as u32;
    let n0 = patch_node_cpu(nodes, brick, i, j);
    let n1 = patch_node_cpu(nodes, brick, i + 1, j);
    let n2 = patch_node_cpu(nodes, brick, i, j + 1);
    let n3 = patch_node_cpu(nodes, brick, i + 1, j + 1);
    let height = blend4_cpu(n0.height, n1.height, n2.height, n3.height, u, v);
    let water = if n0.water != NO_WATER
        && n1.water != NO_WATER
        && n2.water != NO_WATER
        && n3.water != NO_WATER
    {
        blend4_cpu(n0.water, n1.water, n2.water, n3.water, u, v)
    } else {
        let east = u >= 32768;
        let north = v >= 32768;
        match (east, north) {
            (false, false) => n0.water,
            (true, false) => n1.water,
            (false, true) => n2.water,
            (true, true) => n3.water,
        }
    };
    let east = u >= 32768;
    let north = v >= 32768;
    let near = match (east, north) {
        (false, false) => n0,
        (true, false) => n1,
        (false, true) => n2,
        (true, true) => n3,
    };
    (height, water, near)
}

const BANK_DEPTH_Q: i32 = 2560;
const SNOW_DEPTH_Q: i32 = 3072;
const ICE_THICKNESS_Q: i32 = 3072;
const FRAYED_DEPTH_Q: i32 = 10240;
const STRATA_DEPTH_Q: i32 = 245760;
const FLAG_BANK: u32 = 1;
const FLAG_ROCKY: u32 = 2;
const FLAG_SNOWY: u32 = 4;
const FLAG_REEF: u32 = 8;
const FLAG_TURFED: u32 = 16;
const FLAG_SEA_ICE: u32 = 32;
const REEF: Material = Material(66);

fn node_material_cpu(node: NodeGpu, depth: i32, biomes: &[BiomeRowGpu]) -> i32 {
    if depth >= STRATA_DEPTH_Q {
        return i32::from(DEEP_ROCK.0);
    }
    let flags = node.info >> 16;
    let biome = node.info & 255;
    let own = (node.info >> 8) & 255;
    let rocky = flags & FLAG_ROCKY != 0;
    let id = if !rocky && depth < FRAYED_DEPTH_Q {
        biome
    } else {
        own
    };
    let row = &biomes[id as usize];
    if flags & FLAG_BANK != 0 && depth < BANK_DEPTH_Q {
        return row.bank;
    }
    if rocky && depth < row.subsoil_end {
        return row.bedrock;
    }
    if flags & FLAG_SNOWY != 0 && depth < SNOW_DEPTH_Q {
        return i32::from(SNOW.0);
    }
    if flags & FLAG_REEF != 0 && depth < row.surface_end {
        return i32::from(REEF.0);
    }
    if flags & FLAG_TURFED != 0 && depth < row.turf_depth {
        return row.turf_material;
    }
    for k in 0..row.layer_count as usize {
        if depth < row.layer_end[k] {
            return row.layer_material[k];
        }
    }
    i32::from(DEEP_ROCK.0)
}

fn fill_voxel_cpu(
    brick: &BrickGpu,
    nodes: &[NodeGpu],
    biomes: &[BiomeRowGpu],
    local_index: usize,
) -> i32 {
    let local = [
        (local_index & 7) as i32,
        ((local_index >> 3) & 7) as i32,
        ((local_index >> 6) & 7) as i32,
    ];
    let at = voxel_at_cpu(brick, local);
    let (height, water, node) = patch_sample_cpu(nodes, brick, at);
    let depth = height - at[2];
    if depth <= 0 {
        if at[2] >= 0 {
            if at[2] <= water {
                i32::from(WATER.0)
            } else {
                -1
            }
        } else if at[2] >= -ICE_THICKNESS_Q && (node.info >> 16) & FLAG_SEA_ICE != 0 {
            i32::from(ICE.0)
        } else {
            i32::from(WATER.0)
        }
    } else {
        node_material_cpu(node, depth, biomes)
    }
}

// ---------------------------------------------------------------------------------------------
// GPU plumbing and timings.

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    info: wgpu::AdapterInfo,
    period_ns: f32,
}

struct Timer {
    query: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
}

impl Timer {
    fn new(device: &wgpu::Device) -> Timer {
        Timer {
            query: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("trial timestamps"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("trial timestamps resolved"),
                size: 16,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            readback: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("trial timestamps readback"),
                size: 16,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        }
    }
}

fn make_gpu(backend: wgpu::Backends, adapter_index: usize, force_fallback: bool) -> Gpu {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backend;
    let instance = wgpu::Instance::new(desc);
    let adapters = pollster::block_on(instance.enumerate_adapters(backend));
    println!("{backend:?} adapters found: {}", adapters.len());
    for (i, adapter) in adapters.iter().enumerate() {
        let info = adapter.get_info();
        println!(
            "- adapter {i}: {} ({:?}, {:?}, driver {} / {}, bus {})",
            info.name,
            info.device_type,
            info.backend,
            info.driver,
            info.driver_info,
            info.device_pci_bus_id
        );
    }
    let adapter = if force_fallback {
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: true,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .expect("a fallback (software) adapter")
    } else {
        adapters
            .into_iter()
            .nth(adapter_index)
            .expect("an adapter at --adapter")
    };
    let info = adapter.get_info();
    // Timings need it; the exactness check does not.
    let features = adapter.features() & wgpu::Features::TIMESTAMP_QUERY;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ground gpu trial"),
        required_features: features,
        required_limits: adapter.limits(),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        ..Default::default()
    }))
    .expect("a device");
    let period_ns = queue.get_timestamp_period();
    Gpu {
        device,
        queue,
        info,
        period_ns,
    }
}

fn read_buffer(device: &wgpu::Device, buffer: &wgpu::Buffer, size: u64) -> Vec<u8> {
    let (tx, rx) = mpsc::channel();
    buffer
        .slice(..size)
        .map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("device poll failed");
    rx.recv().expect("map callback ran").expect("buffer maps");
    let bytes = buffer
        .slice(..size)
        .get_mapped_range()
        .expect("mapped range")
        .to_vec();
    buffer.unmap();
    bytes
}

fn timestamp_ms(bytes: &[u8], period_ns: f32) -> f64 {
    let t0 = u64::from_le_bytes(bytes[0..8].try_into().unwrap());
    let t1 = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
    (t1.saturating_sub(t0)) as f64 * f64::from(period_ns) / 1e6
}

struct Job<'a> {
    pipeline: &'a wgpu::ComputePipeline,
    bind: &'a wgpu::BindGroup,
    output: &'a wgpu::Buffer,
    staging: &'a wgpu::Buffer,
}

/// Runs one timed compute dispatch and returns (GPU timestamp ms, ask-to-usable wall ms).
fn timed_dispatch(
    gpu: &Gpu,
    timer: &Timer,
    job: &Job<'_>,
    groups: u32,
    output_bytes: u64,
) -> (f64, f64) {
    let started = Instant::now();
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("trial dispatch"),
        });
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("trial pass"),
            timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                query_set: &timer.query,
                beginning_of_pass_write_index: Some(0),
                end_of_pass_write_index: Some(1),
            }),
        });
        pass.set_pipeline(job.pipeline);
        pass.set_bind_group(0, job.bind, &[]);
        pass.dispatch_workgroups(groups, 1, 1);
    }
    encoder.resolve_query_set(&timer.query, 0..2, &timer.resolve, 0);
    encoder.copy_buffer_to_buffer(&timer.resolve, 0, &timer.readback, 0, 16);
    encoder.copy_buffer_to_buffer(job.output, 0, job.staging, 0, output_bytes);
    gpu.queue.submit(Some(encoder.finish()));
    let stamps = read_buffer(&gpu.device, &timer.readback, 16);
    let _output = read_buffer(&gpu.device, job.staging, output_bytes);
    let wall_ms = started.elapsed().as_secs_f64() * 1e3;
    (timestamp_ms(&stamps, gpu.period_ns), wall_ms)
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn min(values: &[f64]) -> f64 {
    values.iter().copied().fold(f64::INFINITY, f64::min)
}

fn create_compute(
    device: &wgpu::Device,
    label: &str,
    wgsl: &str,
    entries: &[wgpu::BindGroupLayoutEntry],
) -> (wgpu::ComputePipeline, wgpu::BindGroupLayout) {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries,
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(&pipeline_layout),
        module: &module,
        entry_point: Some("main"),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    });
    (pipeline, layout)
}

fn storage_entry(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

// ---------------------------------------------------------------------------------------------
// Part 2a, item 2: generation on the renderer's own device and queue while it draws. The client
// test `trial_frame_time` includes this file and drives it.

#[allow(dead_code)]
pub mod beside {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    const PACK_WGSL: &str = include_str!("ground_gpu_trial_pack.wgsl");
    /// Words of one packed brick: count, 16 mask words, 4 palette words, 64 index words.
    pub const WORDS: usize = 85;
    /// Bricks of one fill and pack dispatch.
    pub const UNIT_BRICKS: usize = 4096;
    /// Batches that may be in flight at once.
    const RING: usize = 4;

    /// The CPU twin of the pack shader.
    pub fn pack_cpu(voxels: &[i32]) -> [u32; WORDS] {
        let mut out = [0_u32; WORDS];
        let mut palette = [0_i32; 16];
        let (mut used, mut over) = (0_usize, 0_u32);
        for (v, &material) in voxels.iter().enumerate() {
            if material < 0 {
                continue;
            }
            out[1 + (v >> 5)] |= 1 << (v & 31);
            let at = match palette[..used].iter().position(|&m| m == material) {
                Some(at) => at,
                None if used < 16 => {
                    palette[used] = material;
                    used += 1;
                    used - 1
                }
                None => {
                    over = 1;
                    continue;
                }
            };
            out[21 + (v >> 3)] |= (at as u32) << ((v & 7) * 4);
        }
        out[0] = used as u32 | (over << 31);
        for k in 0..4 {
            for b in 0..4 {
                out[17 + k] |= (palette[k * 4 + b] as u32 & 255) << (b * 8);
            }
        }
        out
    }

    struct Slot {
        output: wgpu::Buffer,
        query: wgpu::QuerySet,
        resolve: wgpu::Buffer,
        stamps: wgpu::Buffer,
        /// Maps that have arrived, of 2.
        arrived: Arc<AtomicU32>,
        flight: Option<(Instant, usize)>,
    }

    /// What one batch cost, known once its readback has arrived.
    #[derive(Clone, Copy, Debug)]
    pub struct Done {
        pub units: usize,
        pub compute_ms: f64,
        /// The copy to the readback buffer, to the start of an empty pass after it.
        pub copy_ms: f64,
        /// From the submit to the bytes in the CPU's hands.
        pub delay_ms: f64,
        /// Bricks of the first unit that differ from the CPU twin.
        pub differ: usize,
    }

    pub struct Beside {
        device: wgpu::Device,
        queue: wgpu::Queue,
        period_ns: f32,
        fill: wgpu::ComputePipeline,
        fill_bind: wgpu::BindGroup,
        pack: wgpu::ComputePipeline,
        pack_bind: wgpu::BindGroup,
        packed: wgpu::Buffer,
        slots: Vec<Slot>,
        expected: Vec<u32>,
        pub max_units: usize,
        /// Bricks with more than 16 Materials in one unit.
        pub over_palette: usize,
        /// Bytes of usable data taken in, kept so that the copy is not optimised away.
        taken: Vec<u8>,
    }

    impl Beside {
        pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, planet: &Planet) -> Beside {
            let threads = machine::threads();
            // Real level-0 bricks of a 16^3 cube around the Spawn, resident on the GPU.
            let spawn = planet.spawn();
            let base = VoxelCoord(spawn.map(|c| c.floor() as i32)).brick().0;
            let mut bricks = Vec::with_capacity(UNIT_BRICKS);
            let mut nodes = Vec::with_capacity(UNIT_BRICKS * PATCH_NODES);
            let mut node_cache = HashMap::new();
            let mut picture = PictureGround::default();
            for n in 0..UNIT_BRICKS as i32 {
                let coord = BrickCoord([
                    base[0] + (n & 15) - 8,
                    base[1] + ((n >> 4) & 15) - 8,
                    base[2] + ((n >> 8) & 15) - 8,
                ]);
                let (brick, patch) = make_fill_brick(planet, coord, &mut node_cache, &mut picture);
                bricks.push(brick);
                nodes.extend_from_slice(&patch);
            }
            let rows = biome_rows();
            let mut voxels = vec![0_i32; UNIT_BRICKS * BRICK_VOXELS];
            machine::par_chunks(&mut voxels, BRICK_VOXELS, threads, |from, chunk| {
                let b = from / BRICK_VOXELS;
                let patch = &nodes[b * PATCH_NODES..][..PATCH_NODES];
                for (k, slot) in chunk.iter_mut().enumerate() {
                    *slot = fill_voxel_cpu(&bricks[b], patch, &rows, k);
                }
            });
            let expected: Vec<u32> = voxels.chunks(BRICK_VOXELS).flat_map(pack_cpu).collect();
            let over_palette = expected.chunks(WORDS).filter(|b| b[0] >> 31 == 1).count();

            let limits = device.limits();
            let unit_bytes = (UNIT_BRICKS * WORDS * 4) as u64;
            let fit = (limits.max_storage_buffer_binding_size).min(limits.max_buffer_size);
            let max_units = ((fit / unit_bytes) as usize).min(96);
            let storage = |label, contents: &[u8]| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents,
                    usage: wgpu::BufferUsages::STORAGE,
                })
            };
            let bricks_buf = storage("beside bricks", bytemuck::cast_slice(&bricks));
            let nodes_buf = storage("beside nodes", bytemuck::cast_slice(&nodes));
            let biomes_buf = storage("beside biomes", bytemuck::cast_slice(&rows));
            let buffer = |label, size, usage| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage,
                    mapped_at_creation: false,
                })
            };
            let voxels_buf = buffer(
                "beside voxels",
                (UNIT_BRICKS * BRICK_VOXELS * 4) as u64,
                wgpu::BufferUsages::STORAGE,
            );
            let packed = buffer(
                "beside packed",
                unit_bytes * max_units as u64,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            );
            // One `Unit` for each dispatch, at the offsets a uniform may be bound at.
            let stride = limits.min_uniform_buffer_offset_alignment.max(16) as usize;
            let mut units = vec![0_u8; stride * max_units];
            for k in 0..max_units {
                let unit = [(k * UNIT_BRICKS) as u32, UNIT_BRICKS as u32, 0, 0];
                units[k * stride..][..16].copy_from_slice(bytemuck::cast_slice(&unit));
            }
            let units_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("beside units"),
                contents: &units,
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let (fill, fill_layout) = create_compute(
                device,
                "beside fill",
                FILL_WGSL,
                &[
                    storage_entry(0, true),
                    storage_entry(1, true),
                    storage_entry(2, true),
                    storage_entry(3, false),
                ],
            );
            let mut unit_entry = uniform_entry(2);
            if let wgpu::BindingType::Buffer {
                has_dynamic_offset, ..
            } = &mut unit_entry.ty
            {
                *has_dynamic_offset = true;
            }
            let (pack, pack_layout) = create_compute(
                device,
                "beside pack",
                PACK_WGSL,
                &[storage_entry(0, true), storage_entry(1, false), unit_entry],
            );
            let bind = |layout, resources: Vec<wgpu::BindingResource<'_>>| {
                let entries: Vec<_> = resources
                    .into_iter()
                    .enumerate()
                    .map(|(binding, resource)| wgpu::BindGroupEntry {
                        binding: binding as u32,
                        resource,
                    })
                    .collect();
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("beside"),
                    layout,
                    entries: &entries,
                })
            };
            let fill_bind = bind(
                &fill_layout,
                vec![
                    bricks_buf.as_entire_binding(),
                    nodes_buf.as_entire_binding(),
                    biomes_buf.as_entire_binding(),
                    voxels_buf.as_entire_binding(),
                ],
            );
            let pack_bind = bind(
                &pack_layout,
                vec![
                    voxels_buf.as_entire_binding(),
                    packed.as_entire_binding(),
                    wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &units_buf,
                        offset: 0,
                        size: wgpu::BufferSize::new(16),
                    }),
                ],
            );
            let slots = (0..RING)
                .map(|_| Slot {
                    output: buffer(
                        "beside readback",
                        unit_bytes * max_units as u64,
                        wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    ),
                    query: device.create_query_set(&wgpu::QuerySetDescriptor {
                        label: Some("beside stamps"),
                        ty: wgpu::QueryType::Timestamp,
                        count: 4,
                    }),
                    resolve: buffer(
                        "beside resolve",
                        32,
                        wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                    ),
                    stamps: buffer(
                        "beside stamps readback",
                        32,
                        wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    ),
                    arrived: Arc::new(AtomicU32::new(0)),
                    flight: None,
                })
                .collect();
            Beside {
                device: device.clone(),
                queue: queue.clone(),
                period_ns: queue.get_timestamp_period(),
                fill,
                fill_bind,
                pack,
                pack_bind,
                packed,
                slots,
                expected,
                max_units,
                over_palette,
                taken: Vec::new(),
            }
        }

        /// Submits `units` units, if a slot of the ring is free. Does not wait.
        pub fn ask(&mut self, units: usize) -> bool {
            let units = units.min(self.max_units);
            let Some(slot) = self.slots.iter_mut().find(|s| s.flight.is_none()) else {
                return false;
            };
            let stride = self
                .device
                .limits()
                .min_uniform_buffer_offset_alignment
                .max(16);
            let bytes = (units * UNIT_BRICKS * WORDS * 4) as u64;
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("beside"),
                });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("beside generate"),
                    timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                        query_set: &slot.query,
                        beginning_of_pass_write_index: Some(0),
                        end_of_pass_write_index: Some(1),
                    }),
                });
                for k in 0..units {
                    pass.set_pipeline(&self.fill);
                    pass.set_bind_group(0, &self.fill_bind, &[]);
                    pass.dispatch_workgroups((UNIT_BRICKS * BRICK_VOXELS / 64) as u32, 1, 1);
                    pass.set_pipeline(&self.pack);
                    pass.set_bind_group(0, &self.pack_bind, &[k as u32 * stride]);
                    pass.dispatch_workgroups((UNIT_BRICKS / 64) as u32, 1, 1);
                }
            }
            encoder.copy_buffer_to_buffer(&self.packed, 0, &slot.output, 0, bytes);
            {
                let _after_the_copy = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("beside after copy"),
                    timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                        query_set: &slot.query,
                        beginning_of_pass_write_index: Some(2),
                        end_of_pass_write_index: Some(3),
                    }),
                });
            }
            encoder.resolve_query_set(&slot.query, 0..4, &slot.resolve, 0);
            encoder.copy_buffer_to_buffer(&slot.resolve, 0, &slot.stamps, 0, 32);
            self.queue.submit(Some(encoder.finish()));
            slot.flight = Some((Instant::now(), units));
            slot.arrived.store(0, Ordering::SeqCst);
            for (buffer, size) in [(&slot.output, bytes), (&slot.stamps, 32)] {
                let arrived = slot.arrived.clone();
                buffer
                    .slice(..size)
                    .map_async(wgpu::MapMode::Read, move |result| {
                        result.expect("the readback maps");
                        arrived.fetch_add(1, Ordering::SeqCst);
                    });
            }
            true
        }

        /// Takes in every batch whose readback has arrived. Does not wait.
        pub fn take(&mut self) -> Vec<Done> {
            self.device
                .poll(wgpu::PollType::Poll)
                .expect("device poll failed");
            let mut done = Vec::new();
            for slot in &mut self.slots {
                let Some((asked, units)) = slot.flight else {
                    continue;
                };
                if slot.arrived.load(Ordering::SeqCst) < 2 {
                    continue;
                }
                let bytes = (units * UNIT_BRICKS * WORDS * 4) as u64;
                {
                    let view = slot
                        .output
                        .slice(..bytes)
                        .get_mapped_range()
                        .expect("mapped range");
                    self.taken.clear();
                    self.taken.extend_from_slice(&view);
                }
                let delay_ms = asked.elapsed().as_secs_f64() * 1e3;
                let differ =
                    bytemuck::cast_slice::<u8, u32>(&self.taken[..UNIT_BRICKS * WORDS * 4])
                        .chunks(WORDS)
                        .zip(self.expected.chunks(WORDS))
                        .filter(|(a, b)| a != b)
                        .count();
                let stamps: Vec<u64> = {
                    let view = slot
                        .stamps
                        .slice(..32)
                        .get_mapped_range()
                        .expect("mapped range");
                    view.chunks(8)
                        .map(|c| u64::from_le_bytes(c.try_into().expect("8 bytes")))
                        .collect()
                };
                slot.output.unmap();
                slot.stamps.unmap();
                slot.flight = None;
                let ms = |from: usize, to: usize| {
                    stamps[to].saturating_sub(stamps[from]) as f64 * f64::from(self.period_ns) / 1e6
                };
                done.push(Done {
                    units,
                    compute_ms: ms(0, 1),
                    copy_ms: ms(1, 2),
                    delay_ms,
                    differ,
                });
            }
            done
        }
    }

    fn at_share(sorted: &[f64], share: f64) -> f64 {
        let n = sorted.len();
        if n == 0 {
            return 0.0;
        }
        sorted[((n as f64 * share).ceil() as usize).clamp(1, n) - 1]
    }

    /// Draws `frames` frames for each load and prints one row for each. `draw` draws the frame at
    /// this index, waits for it and gives the renderer's own GPU ms of it.
    pub fn run(beside: &mut Beside, frames: usize, mut draw: impl FnMut(usize) -> f64) {
        eprintln!(
            "TRIAL beside: unit {UNIT_BRICKS} bricks, {} bytes a packed brick, at most {} units, \
             {} of the {UNIT_BRICKS} bricks have more than 16 Materials",
            WORDS * 4,
            beside.max_units,
            beside.over_palette
        );
        eprintln!(
            "TRIAL | load | frame ms median | p95 | p99 | worst | renderer GPU ms median | gen GPU \
             ms a frame median (compute + copy) | p95 | delay ms median | p95 | bricks/s | MiB/s \
             read back | frames with no free slot | bricks that differ |"
        );
        for _ in 0..120 {
            draw(0);
        }
        // A number of units a frame, or `None`: as many as 4 ms holds.
        let loads = [Some(0), Some(1), Some(4), Some(16), Some(48), None, Some(0)];
        for load in loads {
            let mut wall = Vec::with_capacity(frames);
            let mut renderer = Vec::with_capacity(frames);
            let (mut gen_ms, mut compute, mut copy, mut delay) =
                (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            let (mut bricks, mut skipped, mut differ) = (0_usize, 0_usize, 0_usize);
            let mut per_unit_ms: Option<f64> = None;
            let mut budgeted = Vec::new();
            let began = Instant::now();
            for frame in 0..frames {
                let at = Instant::now();
                for done in beside.take() {
                    let total = done.compute_ms + done.copy_ms;
                    gen_ms.push(total);
                    compute.push(done.compute_ms);
                    copy.push(done.copy_ms);
                    delay.push(done.delay_ms);
                    bricks += done.units * UNIT_BRICKS;
                    differ += done.differ;
                    let each = total / done.units as f64;
                    per_unit_ms = Some(per_unit_ms.map_or(each, |m| m * 0.8 + each * 0.2));
                }
                let units = load.unwrap_or_else(|| {
                    per_unit_ms.map_or(1, |each| ((3.8 / each) as usize).max(1))
                });
                if units > 0 {
                    if load.is_none() {
                        budgeted.push(units.min(beside.max_units) as f64);
                    }
                    if !beside.ask(units) {
                        skipped += 1;
                    }
                }
                renderer.push(draw(frame));
                wall.push(at.elapsed().as_secs_f64() * 1e3);
            }
            let seconds = began.elapsed().as_secs_f64();
            // What is still in flight belongs to no row.
            beside
                .device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("device poll failed");
            beside.take();
            for list in [
                &mut wall,
                &mut renderer,
                &mut gen_ms,
                &mut compute,
                &mut copy,
                &mut delay,
                &mut budgeted,
            ] {
                list.sort_by(f64::total_cmp);
            }
            let name = load.map_or_else(
                || format!("4 ms budget ({:.0} units median)", at_share(&budgeted, 0.5)),
                |u| format!("{u} units"),
            );
            eprintln!(
                "TRIAL | {name} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} ({:.2} + {:.2}) | \
                 {:.2} | {:.2} | {:.2} | {:.2} M | {:.0} | {skipped} | {differ} |",
                at_share(&wall, 0.5),
                at_share(&wall, 0.95),
                at_share(&wall, 0.99),
                at_share(&wall, 1.0),
                at_share(&renderer, 0.5),
                at_share(&gen_ms, 0.5),
                at_share(&compute, 0.5),
                at_share(&copy, 0.5),
                at_share(&gen_ms, 0.95),
                at_share(&delay, 0.5),
                at_share(&delay, 0.95),
                bricks as f64 / seconds / 1e6,
                bricks as f64 * (WORDS * 4) as f64 / seconds / 1048576.0,
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// CPU seconds of the process, for the CPU-side timings.

#[cfg(windows)]
fn cpu_seconds() -> f64 {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut core::ffi::c_void;
        fn GetProcessTimes(
            process: *mut core::ffi::c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }
    let zero = FileTime { low: 0, high: 0 };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the four out-pointers are valid locals and the process handle is this process.
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        );
    }
    let seconds = |t: FileTime| (u64::from(t.high) << 32 | u64::from(t.low)) as f64 * 1e-7;
    seconds(kernel) + seconds(user)
}

#[cfg(not(windows))]
fn cpu_seconds() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let after = stat.rfind(')').map_or("", |at| &stat[at + 2..]);
    let mut fields = after.split(' ').skip(11).map(|f| f.parse().unwrap_or(0.0));
    (fields.next().unwrap_or(0.0) + fields.next().unwrap_or(0.0)) / 100.0
}

fn bench_cpu<R>(runs: usize, mut run: impl FnMut() -> R) -> (f64, f64, R) {
    let mut walls = Vec::with_capacity(runs);
    let cpu = cpu_seconds();
    let mut last = None;
    for _ in 0..runs {
        let started = Instant::now();
        let result = run();
        walls.push(started.elapsed().as_secs_f64() * 1e3);
        last = Some(result);
    }
    let cpu_ms = (cpu_seconds() - cpu) * 1e3;
    (median(&mut walls), cpu_ms, last.expect("at least one run"))
}

// ---------------------------------------------------------------------------------------------
// Main.

/// FNV-1a of the values, to compare the CPU twin across machines.
fn hash_values(values: &[i32]) -> u64 {
    values.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, &v| {
        (hash ^ u64::from(v as u32)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn main() {
    let mut adapter_index = 0_usize;
    let mut force_fallback = false;
    let mut backend = wgpu::Backends::VULKAN;
    let (mut exact, mut small) = (false, false);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--adapter" => {
                adapter_index = args
                    .next()
                    .expect("--adapter N")
                    .parse()
                    .expect("a whole adapter index");
            }
            "--fallback" => force_fallback = true,
            "--backend" => {
                backend = match args.next().expect("--backend vulkan|dx12").as_str() {
                    "vulkan" => wgpu::Backends::VULKAN,
                    "dx12" => wgpu::Backends::DX12,
                    other => panic!("--backend is vulkan or dx12, not {other}"),
                };
            }
            "--exact" => exact = true,
            "--small" => small = true,
            other => panic!("`{other}` is not an option"),
        }
    }
    let quiet = std::path::Path::new(r"C:\Users\hshekhar\bvx-agent\QUIET").exists();
    if quiet {
        eprintln!("QUIET is present: the PC is not ours for heavy work");
        return;
    }
    let threads = machine::threads();
    println!("CPU threads: {threads}");

    let loaded = cache::load_or_build(
        cache::default_dir().as_deref(),
        SEED,
        world_map::WORLD_MAP_SIZE,
        world_map::WORLD_RADIUS,
        threads,
    );
    println!(
        "World map: {:?} in {:.2} s",
        loaded.outcome,
        loaded.took.as_secs_f64()
    );
    let planet = Planet::from_shared_map(std::sync::Arc::new(loaded.map));
    let salts64 = detail_salts(SEED);
    let salts_gpu = Salts {
        rows: std::array::from_fn(|k| {
            let s = salts64[k];
            [s as u32, (s >> 32) as u32, 0, 0]
        }),
    };

    let gpu = make_gpu(backend, adapter_index, force_fallback);
    println!(
        "Using adapter: {} ({:?}, {:?}, driver {} / {})",
        gpu.info.name,
        gpu.info.device_type,
        gpu.info.backend,
        gpu.info.driver,
        gpu.info.driver_info
    );
    println!("Timestamp period: {} ns", gpu.period_ns);

    // ------------------------------------------------------------------ tile heights: differential
    let mut keys = test_tiles(&planet);
    if small {
        keys = keys.into_iter().step_by(8).collect();
    }
    let sea = planet.sea_radius();
    let pieces = machine::par_map(&keys, 1, threads, |key| tile_points(*key, sea));
    let points: Vec<PointIn> = pieces.into_iter().flatten().collect();
    let tiles = keys.len();
    let count = points.len();
    println!("\n## Tile heights: differential check");
    println!("| tiles | points |",);
    println!("|--:|--:|");
    println!("| {tiles} | {count} |");

    let salts_buf = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("salts"),
            contents: bytemuck::bytes_of(&salts_gpu),
            usage: wgpu::BufferUsages::UNIFORM,
        });
    let input_bytes = (count * size_of::<PointIn>()) as u64;
    let output_bytes = (count * size_of::<i32>()) as u64;
    let input_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tile points"),
        size: input_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let upload_started = Instant::now();
    gpu.queue
        .write_buffer(&input_buf, 0, bytemuck::cast_slice(&points));
    let upload_ms = upload_started.elapsed().as_secs_f64() * 1e3;
    let output_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tile heights"),
        size: output_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let staging_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("tile heights readback"),
        size: output_bytes,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let (tile_pipeline, tile_layout) = create_compute(
        &gpu.device,
        "tile heights",
        TILE_WGSL,
        &[
            uniform_entry(0),
            storage_entry(1, true),
            storage_entry(2, false),
        ],
    );
    let tile_bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("tile heights"),
        layout: &tile_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: salts_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: input_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: output_buf.as_entire_binding(),
            },
        ],
    });
    let tile_groups = (count as u32).div_ceil(64);

    // Run once for the outputs.
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("tile check"),
        });
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("tile check pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&tile_pipeline);
        pass.set_bind_group(0, &tile_bind, &[]);
        pass.dispatch_workgroups(tile_groups, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output_buf, 0, &staging_buf, 0, output_bytes);
    gpu.queue.submit(Some(encoder.finish()));
    let gpu_bytes = read_buffer(&gpu.device, &staging_buf, output_bytes);
    let gpu_tiles: Vec<i32> = bytemuck::cast_slice(&gpu_bytes).to_vec();

    let mut cpu_tiles = vec![0_i32; count];
    machine::par_fill(&mut cpu_tiles, 4096, threads, |i| {
        let p = points[i];
        fixed_height(&salts64, p.at, p.level)
    });
    let mismatches = gpu_tiles
        .iter()
        .zip(&cpu_tiles)
        .filter(|(a, b)| a != b)
        .count();
    println!("CPU tile heights hash: {:016x}", hash_values(&cpu_tiles));
    println!("DIFFERENCES tile heights: {mismatches} of {count} values");

    let mut f64_values = vec![0.0_f64; count];
    machine::par_fill(&mut f64_values, 4096, threads, |i| {
        let p = points[i];
        f64_height(&salts64, p.at, p.level)
    });
    let mut sum_abs = 0.0_f64;
    let mut worst = 0.0_f64;
    let mut rounded_diff = 0_usize;
    let mut voxel_diff = 0_usize;
    for (fixed, &today) in cpu_tiles.iter().zip(&f64_values) {
        let h = f64::from(*fixed) / f64::from(UNIT);
        let diff = (h - today).abs();
        sum_abs += diff;
        worst = worst.max(diff);
        let today_q = (today * f64::from(UNIT)).round() as i32;
        if *fixed != today_q {
            rounded_diff += 1;
        }
        if (*fixed + UNIT / 2).div_euclid(UNIT) != (today_q + UNIT / 2).div_euclid(UNIT) {
            voxel_diff += 1;
        }
    }
    let mean_abs = sum_abs / count as f64;
    println!("| GPU vs CPU fixed-point differences | {mismatches} |");
    println!(
        "| fixed vs today's f64: mean abs | {:.4} Voxel ({:.2} mm) |",
        mean_abs,
        mean_abs * 50.0
    );
    println!(
        "| fixed vs today's f64: worst abs | {:.4} Voxel ({:.2} mm) |",
        worst,
        worst * 50.0
    );
    println!(
        "| 1/256 Voxel values that differ from rounded f64 | {rounded_diff} ({:.2}%) |",
        100.0 * rounded_diff as f64 / count as f64
    );
    println!(
        "| whole Voxels that differ from rounded f64 | {voxel_diff} ({:.2}%) |",
        100.0 * voxel_diff as f64 / count as f64
    );

    // ------------------------------------------------------------------ tile heights: timings
    let runs = 15;
    let cpu_runs = 5;
    if !exact {
        let timer = Timer::new(&gpu.device);
        println!("\n## Tile heights: timings");
        let tile_job = Job {
            pipeline: &tile_pipeline,
            bind: &tile_bind,
            output: &output_buf,
            staging: &staging_buf,
        };
        for _ in 0..3 {
            let _ = timed_dispatch(&gpu, &timer, &tile_job, tile_groups, output_bytes);
        }
        let mut gpu_ms = Vec::with_capacity(runs);
        let mut wall_ms = Vec::with_capacity(runs);
        for _ in 0..runs {
            let (g, w) = timed_dispatch(&gpu, &timer, &tile_job, tile_groups, output_bytes);
            gpu_ms.push(g);
            wall_ms.push(w);
        }
        let gpu_median = median(&mut gpu_ms);
        let gpu_min = min(&gpu_ms);
        let wall_median = median(&mut wall_ms);
        let mut cpu_out = vec![0_i32; count];
        let (cpu_median, cpu_cpu, _) = bench_cpu(cpu_runs, || {
            machine::par_fill(&mut cpu_out, 4096, threads, |i| {
                let p = points[i];
                fixed_height(&salts64, p.at, p.level)
            });
        });
        let tiles_per_s = tiles as f64 / (gpu_median / 1e3);
        let points_per_s = count as f64 / (gpu_median / 1e3);
        let tiles_4ms = tiles_per_s * 4e-3;
        let tiles_4ms_cpu = tiles as f64 * 4.0 / cpu_median;
        println!(
            "| GPU compute (timestamps), median | {:.3} ms (min {:.3} ms) |",
            gpu_median, gpu_min
        );
        println!("| GPU tiles/s | {:.0} |", tiles_per_s);
        println!("| GPU points/s | {:.0} |", points_per_s);
        println!("| GPU tiles in 4 ms (compute only) | {:.0} |", tiles_4ms);
        println!("| CPU all-threads tiles in 4 ms | {:.0} |", tiles_4ms_cpu);
        println!(
            "| Ask-to-usable wall (submit + copy + readback), median | {:.3} ms |",
            wall_median
        );
        println!(
            "| Upload `write_buffer` of {:.1} MiB | {:.3} ms |",
            input_bytes as f64 / 1048576.0,
            upload_ms
        );
        println!(
            "| CPU all threads ({threads}) fixed-point, median | {:.3} ms (CPU {:.1} s over {cpu_runs} runs) |",
            cpu_median,
            cpu_cpu / 1e3
        );
        let mut f64_out = vec![0.0_f64; count];
        let (f64_median, f64_cpu, ()) = bench_cpu(cpu_runs, || {
            machine::par_fill(&mut f64_out, 4096, threads, |i| {
                let p = points[i];
                f64_height(&salts64, p.at, p.level)
            });
        });
        println!(
            "| CPU all threads ({threads}) today's f64 detail, median | {:.3} ms (CPU {:.1} s over {cpu_runs} runs) |",
            f64_median,
            f64_cpu / 1e3
        );
        println!(
            "| GPU / CPU all-threads fixed-point speed-up | {:.1}x |",
            cpu_median / gpu_median
        );
        println!(
            "| Fixed-point / f64 CPU all-threads | {:.2}x |",
            f64_median / cpu_median
        );

        println!("\n### Tile heights: batch size vs delay");
        println!("| tiles | points | GPU compute ms | ask-to-usable wall ms | compute tiles/s |");
        println!("|--:|--:|--:|--:|--:|");
        let mut tile_sizes: Vec<usize> = [1, 8, 32, 64, 128, 256, 512, tiles]
            .into_iter()
            .filter(|&n| n <= tiles)
            .collect();
        tile_sizes.sort_unstable();
        tile_sizes.dedup();
        for n in tile_sizes {
            let points_in_batch = n * 4096;
            let groups = (points_in_batch as u32).div_ceil(64);
            let bytes = (points_in_batch * 4) as u64;
            for _ in 0..2 {
                let _ = timed_dispatch(&gpu, &timer, &tile_job, groups, bytes);
            }
            let mut g = Vec::with_capacity(7);
            let mut w = Vec::with_capacity(7);
            for _ in 0..7 {
                let (a, b) = timed_dispatch(&gpu, &timer, &tile_job, groups, bytes);
                g.push(a);
                w.push(b);
            }
            let gm = median(&mut g);
            let wm = median(&mut w);
            println!(
                "| {n} | {points_in_batch} | {gm:.3} | {wm:.3} | {:.0} |",
                n as f64 / (gm / 1e3)
            );
        }
    }

    // ------------------------------------------------------------------ brick fill: differential
    println!("\n## Brick fill: differential check");
    let biomes_gpu = biome_rows();
    let spawn = planet.spawn();
    let spawn_voxel = VoxelCoord(spawn.map(|c| c.floor() as i32));
    let base = spawn_voxel.brick().0;
    let real_bricks = if small { 512_usize } else { 4096 };
    let mut bricks = Vec::with_capacity(real_bricks + 128);
    let mut nodes_flat = Vec::with_capacity((real_bricks + 128) * PATCH_NODES);
    let mut node_cache: HashMap<(u8, i64, i64), NodeGpu> = HashMap::new();
    let mut picture = PictureGround::default();
    let mut side = 0_i32;
    while (side * side * side) < real_bricks as i32 {
        side += 1;
    }
    let half = side / 2;
    let mut made = 0_usize;
    'outer: for dz in 0..side {
        for dy in 0..side {
            for dx in 0..side {
                if made >= real_bricks {
                    break 'outer;
                }
                let coord = BrickCoord([
                    base[0] + dx - half,
                    base[1] + dy - half,
                    base[2] + dz - half,
                ]);
                let (brick, nodes) = make_fill_brick(&planet, coord, &mut node_cache, &mut picture);
                bricks.push(brick);
                nodes_flat.extend_from_slice(&nodes);
                made += 1;
            }
        }
    }
    let real_count = bricks.len();
    let (syn_bricks, syn_nodes) = synthetic_bricks(128, biomes::table().len() as u32);
    let synthetic_count = syn_bricks.len();
    bricks.extend_from_slice(&syn_bricks);
    nodes_flat.extend_from_slice(&syn_nodes);
    let brick_count = bricks.len();
    let voxel_count = brick_count * BRICK_VOXELS;
    println!("| real bricks (spawn, level 0) | {real_count} |");
    println!("| synthetic bricks (all flags, edge cases) | {synthetic_count} |");
    println!("| Voxels per brick | {BRICK_VOXELS} |");
    println!("| unique tile points built | {} |", node_cache.len());

    let brick_bytes = (brick_count * size_of::<BrickGpu>()) as u64;
    let node_bytes = (nodes_flat.len() * size_of::<NodeGpu>()) as u64;
    let biome_bytes = (biomes_gpu.len() * size_of::<BiomeRowGpu>()) as u64;
    let fill_out_bytes = (voxel_count * size_of::<i32>()) as u64;
    let bricks_buf = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fill bricks"),
            contents: bytemuck::cast_slice(&bricks),
            usage: wgpu::BufferUsages::STORAGE,
        });
    let nodes_buf = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fill nodes"),
            contents: bytemuck::cast_slice(&nodes_flat),
            usage: wgpu::BufferUsages::STORAGE,
        });
    let biomes_buf = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("fill biomes"),
            contents: bytemuck::cast_slice(&biomes_gpu),
            usage: wgpu::BufferUsages::STORAGE,
        });
    let fill_out_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("fill output"),
        size: fill_out_bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let fill_staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("fill output readback"),
        size: fill_out_bytes,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let (fill_pipeline, fill_layout) = create_compute(
        &gpu.device,
        "brick fill",
        FILL_WGSL,
        &[
            storage_entry(0, true),
            storage_entry(1, true),
            storage_entry(2, true),
            storage_entry(3, false),
        ],
    );
    let fill_bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("brick fill"),
        layout: &fill_layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: bricks_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: nodes_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: biomes_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: fill_out_buf.as_entire_binding(),
            },
        ],
    });
    let fill_groups = (voxel_count as u32).div_ceil(64);
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("fill check"),
        });
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("fill check pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&fill_pipeline);
        pass.set_bind_group(0, &fill_bind, &[]);
        pass.dispatch_workgroups(fill_groups, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&fill_out_buf, 0, &fill_staging, 0, fill_out_bytes);
    gpu.queue.submit(Some(encoder.finish()));
    let fill_gpu_bytes = read_buffer(&gpu.device, &fill_staging, fill_out_bytes);
    let fill_gpu: Vec<i32> = bytemuck::cast_slice(&fill_gpu_bytes).to_vec();

    let mut fill_cpu = vec![0_i32; voxel_count];
    let fill_all = |out: &mut [i32], threads: usize| {
        machine::par_chunks(out, BRICK_VOXELS, threads, |from, chunk| {
            let brick_index = from / BRICK_VOXELS;
            let brick = &bricks[brick_index];
            let nodes = &nodes_flat[brick_index * PATCH_NODES..][..PATCH_NODES];
            for (k, slot) in chunk.iter_mut().enumerate() {
                *slot = fill_voxel_cpu(brick, nodes, &biomes_gpu, k);
            }
        });
    };
    fill_all(&mut fill_cpu, threads);
    let real_mismatch = fill_gpu[..real_count * BRICK_VOXELS]
        .iter()
        .zip(&fill_cpu[..real_count * BRICK_VOXELS])
        .filter(|(a, b)| a != b)
        .count();
    let syn_mismatch = fill_gpu[real_count * BRICK_VOXELS..]
        .iter()
        .zip(&fill_cpu[real_count * BRICK_VOXELS..])
        .filter(|(a, b)| a != b)
        .count();
    println!("CPU brick fill hash: {:016x}", hash_values(&fill_cpu));
    println!(
        "DIFFERENCES real bricks: {real_mismatch} of {} Voxels",
        real_count * BRICK_VOXELS
    );
    println!(
        "DIFFERENCES synthetic bricks: {syn_mismatch} of {} Voxels",
        synthetic_count * BRICK_VOXELS
    );
    if mismatches + real_mismatch + syn_mismatch > 0 {
        println!(
            "EXACTNESS: FAIL on {} ({:?})",
            gpu.info.name, gpu.info.backend
        );
        std::process::exit(1);
    }
    println!(
        "EXACTNESS: PASS on {} ({:?})",
        gpu.info.name, gpu.info.backend
    );
    if exact {
        return;
    }
    let timer = Timer::new(&gpu.device);
    let air = fill_cpu.iter().filter(|&&m| m < 0).count();
    let water = fill_cpu
        .iter()
        .filter(|&&m| m == i32::from(WATER.0))
        .count();
    let solid = voxel_count - air - water;
    println!("| GPU vs CPU Voxel differences, real bricks | {real_mismatch} |");
    println!("| GPU vs CPU Voxel differences, synthetic bricks | {syn_mismatch} |");
    println!("| Voxels: air / water / solid | {air} / {water} / {solid} |");
    println!(
        "| Buffer bytes: bricks {:.2} MiB, nodes {:.2} MiB, biomes {:.2} KiB |",
        brick_bytes as f64 / 1048576.0,
        node_bytes as f64 / 1048576.0,
        biome_bytes as f64 / 1024.0
    );

    // ------------------------------------------------------------------ brick fill: timings
    println!("\n## Brick fill: timings");
    let fill_job = Job {
        pipeline: &fill_pipeline,
        bind: &fill_bind,
        output: &fill_out_buf,
        staging: &fill_staging,
    };
    for _ in 0..3 {
        let _ = timed_dispatch(&gpu, &timer, &fill_job, fill_groups, fill_out_bytes);
    }
    let mut fill_gpu_ms = Vec::with_capacity(runs);
    let mut fill_wall_ms = Vec::with_capacity(runs);
    for _ in 0..runs {
        let (g, w) = timed_dispatch(&gpu, &timer, &fill_job, fill_groups, fill_out_bytes);
        fill_gpu_ms.push(g);
        fill_wall_ms.push(w);
    }
    let fill_gpu_median = median(&mut fill_gpu_ms);
    let fill_gpu_min = min(&fill_gpu_ms);
    let fill_wall_median = median(&mut fill_wall_ms);
    let (fill_cpu_median, fill_cpu_cpu, _) = bench_cpu(cpu_runs, || {
        fill_all(&mut fill_cpu, threads);
    });
    let bricks_per_s = brick_count as f64 / (fill_gpu_median / 1e3);
    let voxels_per_s = voxel_count as f64 / (fill_gpu_median / 1e3);
    println!(
        "| GPU compute (timestamps), median | {:.3} ms (min {:.3} ms) |",
        fill_gpu_median, fill_gpu_min
    );
    println!("| GPU bricks/s | {:.0} |", bricks_per_s);
    println!("| GPU Voxels/s | {:.0} |", voxels_per_s);
    println!(
        "| GPU bricks in 4 ms (compute only) | {:.0} |",
        bricks_per_s * 4e-3
    );
    println!(
        "| CPU all-threads bricks in 4 ms | {:.0} |",
        brick_count as f64 * 4.0 / fill_cpu_median
    );
    println!(
        "| Ask-to-usable wall (submit + copy + readback), median | {:.3} ms |",
        fill_wall_median
    );
    println!(
        "| CPU all threads ({threads}) fill, median | {:.3} ms (CPU {:.1} s over {cpu_runs} runs) |",
        fill_cpu_median,
        fill_cpu_cpu / 1e3
    );
    println!(
        "| GPU / CPU all-threads speed-up | {:.1}x |",
        fill_cpu_median / fill_gpu_median
    );

    println!("\n### Brick fill: batch size vs delay");
    println!("| bricks | Voxels | GPU compute ms | ask-to-usable wall ms | compute bricks/s |");
    println!("|--:|--:|--:|--:|--:|");
    let mut brick_sizes: Vec<usize> = [1, 16, 64, 256, 1024, 4096, brick_count]
        .into_iter()
        .filter(|&n| n <= brick_count)
        .collect();
    brick_sizes.sort_unstable();
    brick_sizes.dedup();
    for n in brick_sizes {
        let voxels_in_batch = n * BRICK_VOXELS;
        let groups = (voxels_in_batch as u32).div_ceil(64);
        let bytes = (voxels_in_batch * 4) as u64;
        for _ in 0..2 {
            let _ = timed_dispatch(&gpu, &timer, &fill_job, groups, bytes);
        }
        let mut g = Vec::with_capacity(7);
        let mut w = Vec::with_capacity(7);
        for _ in 0..7 {
            let (a, b) = timed_dispatch(&gpu, &timer, &fill_job, groups, bytes);
            g.push(a);
            w.push(b);
        }
        let gm = median(&mut g);
        let wm = median(&mut w);
        println!(
            "| {n} | {voxels_in_batch} | {gm:.3} | {wm:.3} | {:.0} |",
            n as f64 / (gm / 1e3)
        );
    }

    // A content hash of the fill output, to make the check repeatable.
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &m in &fill_cpu {
        hash = (hash ^ (m as u32 as u64)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    println!("\nFill output hash: {hash:016x}");
    println!("VOXELS_PER_METRE: {VOXELS_PER_METRE}");
}
