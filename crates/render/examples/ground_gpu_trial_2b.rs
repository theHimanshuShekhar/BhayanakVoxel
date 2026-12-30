//! Trial #562 part 2b, not for main: a full-detail Ground height tile (World map lookup, warp,
//! roughness, ridged layer, detail) in whole numbers on the GPU, with a CPU twin that uses the
//! same formulas. Rivers, Glaciers and all later stages are not in it.
//!
//! `cargo run --release -p render --example ground_gpu_trial_2b [-- --adapter N] [--exact]`
//!
//! `--exact` only counts GPU against CPU twin differences: a small set, World map size 1024,
//! buffers under 1 GB, no timing, exit code 1 on any difference.
//!
//! Trial code only: it changes nothing in the game or the generator.

#![allow(clippy::disallowed_methods)]

#[allow(dead_code)]
#[path = "ground_gpu_trial.rs"]
mod part1;

use bytemuck::{Pod, Zeroable};
use planet_gen::planet::Planet;
use planet_gen::trial;
use planet_gen::world_map::{self, WorldMap, cache};
use wgpu::util::DeviceExt;

const WGSL: &str = include_str!("ground_gpu_trial_2b.wgsl");
const PART1_WGSL: &str = include_str!("ground_gpu_trial_tile.wgsl");

const SEED: u64 = 0xB4A7_A9AC;
const TILE: i64 = 64;
const POINTS: usize = (TILE * TILE) as usize;
/// Words the `stages` entry point writes for each point.
const WORDS: usize = 12;
const STAGE_NAMES: [(&str, usize, usize); 7] = [
    ("lookup, no warp", 0, 2),
    ("warp", 2, 5),
    ("lookup, warped", 5, 7),
    ("roughness shares", 7, 9),
    ("ridged layer", 9, 10),
    ("part 1 detail", 10, 11),
    ("full height", 11, 12),
];

// ---------------------------------------------------------------------------------------------
// Tile points.

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Point {
    at: [i32; 3],
    /// 9 bits each of the x, y, z offset from `at` in 1/256 lattice point plus 256, then the
    /// tile level in 4 bits.
    packed: u32,
}

impl Point {
    /// The direction in 1/256 lattice point.
    fn fine(&self) -> [i32; 3] {
        std::array::from_fn(|a| (self.at[a] << 8) + ((self.packed >> (9 * a)) & 511) as i32 - 256)
    }
}

fn normalize(v: [f64; 3]) -> [f64; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / len)
}

/// The unit directions of a tile's points: #561's cube-sphere tile, as in part 1.
fn tile_directions(key: part1::TileKey, sea: f64) -> Vec<[f64; 3]> {
    let size = f64::from(1_u32 << key.level);
    let major = usize::from(key.face / 2);
    let sign = if key.face.is_multiple_of(2) {
        1.0
    } else {
        -1.0
    };
    let mut out = Vec::with_capacity(POINTS);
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
            out.push(normalize(through));
        }
    }
    out
}

fn tile_points(key: part1::TileKey, sea: f64) -> Vec<Point> {
    let sea_lattice = sea / 2.0;
    tile_directions(key, sea)
        .into_iter()
        .map(|up| {
            let at = up.map(|c| (c * sea_lattice).round() as i32);
            let mut packed = u32::from(key.level) << 27;
            for a in 0..3 {
                let fine = (up[a] * sea_lattice * 256.0).round() as i32;
                packed |= ((fine - (at[a] << 8) + 256) as u32) << (9 * a);
            }
            Point { at, packed }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Places.

/// Spawn, a coast, the highest ground, a Glacier and a river, as unit directions.
fn places(planet: &Planet, threads: usize) -> Vec<(&'static str, [f64; 3])> {
    let map = planet.map();
    let n = map.size();
    let spawn = normalize(planet.spawn());
    let rows: Vec<(usize, u32)> = (0..6).flat_map(|f| (0..n).map(move |j| (f, j))).collect();
    // Per row: the highest texel, the coast texel nearest Spawn, the widest river on land.
    let found = machine::par_map(&rows, 8, threads, |&(face, j)| {
        let mut high = (f64::MIN, [0.0; 3]);
        let mut coast = (f64::MAX, [0.0; 3]);
        let mut river = (0_u8, [0.0; 3]);
        for i in 0..n {
            let e = trial::texel_fields(map, face, i as i32, j as i32)[0];
            if e > high.0 {
                high = (e, map.texel_direction(face, i, j));
            }
            if (0.0..100.0).contains(&e)
                && i + 1 < n
                && trial::texel_fields(map, face, i as i32 + 1, j as i32)[0] < 0.0
            {
                let d = map.texel_direction(face, i, j);
                let away: f64 = (0..3).map(|a| (d[a] - spawn[a]).powi(2)).sum();
                if away < coast.0 {
                    coast = (away, d);
                }
            }
            let drainage = map.texel(face, i, j).drainage;
            if e > 2_000.0 && drainage > river.0 {
                river = (drainage, map.texel_direction(face, i, j));
            }
        }
        (high, coast, river)
    });
    let high = found
        .iter()
        .map(|f| f.0)
        .fold((f64::MIN, spawn), |a, b| if b.0 > a.0 { b } else { a });
    let coast = found
        .iter()
        .map(|f| f.1)
        .fold((f64::MAX, spawn), |a, b| if b.0 < a.0 { b } else { a });
    let river = found
        .iter()
        .map(|f| f.2)
        .fold((0, spawn), |a, b| if b.0 > a.0 { b } else { a });
    let ice: Vec<(usize, u32, u32, i16)> = map.glaciers().texels().collect();
    let glacier = ice
        .get(ice.len() / 2)
        .map_or(spawn, |&(f, i, j, _)| map.texel_direction(f, i, j));
    if ice.is_empty() {
        println!("No Glacier on this map: that place is Spawn again.");
    }
    vec![
        ("Spawn", spawn),
        ("coast", coast.1),
        ("highest ground", high.1),
        ("Glacier", glacier),
        ("river", river.1),
    ]
}

/// `count` tiles of level 0 (full detail) around the places, nearest first, in turn.
fn tiles_around(places: &[(&str, [f64; 3])], sea: f64, count: usize) -> Vec<part1::TileKey> {
    let mut offsets: Vec<(i32, i32)> = (-8..=8)
        .flat_map(|j| (-8..=8).map(move |i| (i, j)))
        .collect();
    offsets.sort_by_key(|&(i, j)| (i.abs().max(j.abs()), j, i));
    offsets
        .into_iter()
        .flat_map(|(di, dj)| {
            places.iter().map(move |&(_, dir)| {
                let mut key = part1::tile_key_for_direction(dir, 0, sea);
                key.at = [key.at[0] + di, key.at[1] + dj];
                key
            })
        })
        .take(count)
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The CPU twin: the same whole-number formulas as the shader.

/// floor((d * t + 0x8000) / 65536).
fn scale_q16(d: i32, t: u32) -> i32 {
    ((i64::from(d) * i64::from(t) + 0x8000) >> 16) as i32
}

fn blend(a: i32, b: i32, t: u32) -> i32 {
    a + scale_q16(b - a, t)
}

fn unwarp_q30(q: u32) -> u32 {
    let n = (1_u64 << 30) + 3 * u64::from(q);
    ((n << 30).isqrt() - (1 << 30)) as u32
}

/// The World map as the GPU gets it: 6 faces of `(size + 2)^2` packed texels.
struct Texels {
    log2: u32,
    words: Vec<i32>,
}

/// A texel's elevation in 1/16 Voxel (24 bits) and its roughness (8 bits).
fn pack_texel([elevation, rough, _]: [f64; 3]) -> i32 {
    let elevation = (elevation * 16.0).round() as i32;
    assert!(
        (-(1 << 23)..1 << 23).contains(&elevation),
        "elevation does not fit"
    );
    (elevation << 8) | (rough * 255.0).round() as i32
}

impl Texels {
    fn new(map: &WorldMap, threads: usize) -> Texels {
        let n = map.size();
        let side = n as usize + 2;
        let mut words = vec![0; 6 * side * side];
        machine::par_fill(&mut words, side, threads, |index| {
            let (face, rest) = (index / (side * side), index % (side * side));
            let (i, j) = ((rest % side) as i32 - 1, (rest / side) as i32 - 1);
            pack_texel(trial::texel_fields(map, face, i, j))
        });
        Texels {
            log2: n.trailing_zeros(),
            words,
        }
    }

    fn along(&self, num: i32, depth: u32) -> i32 {
        let ratio = ((u64::from(num.unsigned_abs()) << 30) / u64::from(depth)) as u32;
        let u = unwarp_q30(ratio) as i32;
        let signed = if num < 0 { -u } else { u };
        ((signed as u32).wrapping_add(1 << 30) >> (15 - self.log2)) as i32
    }

    /// (elevation in 1/256 Voxel, roughness in 1/(255 * 256)) at the direction `w`.
    fn lookup(&self, w: [i32; 3]) -> [i32; 2] {
        let a = w.map(i32::abs);
        let axis = if a[0] >= a[1] && a[0] >= a[2] {
            0
        } else if a[1] >= a[2] {
            1
        } else {
            2
        };
        let face = 2 * axis + usize::from(w[axis] < 0);
        let [_, u, v] = trial::FACE_AXES[face];
        let dot = |axis: [i8; 3]| (0..3).map(|k| w[k] * i32::from(axis[k])).sum::<i32>();
        let depth = a[axis] as u32;
        let x = self.along(dot(u), depth) - 0x8000;
        let y = self.along(dot(v), depth) - 0x8000;
        let (tx, ty) = ((x & 0xffff) as u32, (y & 0xffff) as u32);
        let side = (1_usize << self.log2) + 2;
        let index = face * side * side + ((y >> 16) + 1) as usize * side + ((x >> 16) + 1) as usize;
        let w00 = self.words[index];
        let w10 = self.words[index + 1];
        let w01 = self.words[index + side];
        let w11 = self.words[index + side + 1];
        let pair =
            |f: fn(i32) -> i32| blend(blend(f(w00), f(w10), tx), blend(f(w01), f(w11), tx), ty);
        [pair(|w| (w >> 8) << 4), pair(|w| (w & 255) << 8)]
    }
}

/// The numbers the shader reads besides the map: the same for the twin.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    head: [u32; 4],
    /// mix(salt) of octave `k` of part `p` of the warp at `p * 5 + k`, (low, high).
    warp_salts: [[u32; 4]; 15],
    /// The warp octaves' amplitudes in lattice points, and the ridged octaves' in 1/256 Voxel.
    amplitudes: [[i32; 4]; 5],
}

const WARP_CELLS: [i32; 5] = [65536, 16384, 8192, 4096, 1024];
const WARP_METRES: [i32; 5] = [192, 92, 61, 46, 12];
const RIDGE_CELLS: [i32; 5] = [4096, 1024, 256, 64, 16];

fn mix_hash(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn params(map: &WorldMap, log2: u32) -> Params {
    let seed = trial::warp_seed(map);
    let share = trial::ridged_share(map);
    Params {
        head: [log2, 0, 0, 0],
        warp_salts: std::array::from_fn(|n| {
            let (part, k) = (n / 5, n % 5);
            let salt = seed
                ^ (part as u64 + 1).wrapping_mul(0xd6e8_feb8_6659_fd93)
                ^ (k as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let h = mix_hash(salt);
            [h as u32, (h >> 32) as u32, 0, 0]
        }),
        amplitudes: std::array::from_fn(|k| {
            // A lattice point is 10 cm and 2 Voxels.
            let ridge = share[k] * f64::from(RIDGE_CELLS[k]) * 2.0 * 256.0;
            [WARP_METRES[k] * 10, ridge.round() as i32, 0, 0]
        }),
    }
}

/// t * t * (3 - 2t) in Q16.
fn smooth_q16(t: u32) -> u32 {
    if t >= 65536 {
        return 65536;
    }
    let t2 = (t * t + 0x8000) >> 16;
    ((u64::from(t2) * u64::from(196_608 - 2 * t) + 0x8000) >> 16) as u32
}

fn fade_q14(t: i32) -> i32 {
    let t = t as u32;
    let t2 = (t * t + 8192) >> 14;
    let t3 = (t2 * t + 8192) >> 14;
    ((t3 * (6 * t2 + 163_840 - 15 * t) + 8192) >> 14) as i32
}

fn lerp_q14(t: i32, a: i32, b: i32) -> i32 {
    a + (((b - a) * t + 8192) >> 14)
}

/// The warp's displacement at lattice point `at` in 1/256 lattice point.
fn warp_offset(params: &Params, at: [i32; 3], level: u32) -> [i32; 3] {
    let mut total = [0_i32; 3];
    for (k, cell) in WARP_CELLS.into_iter().enumerate() {
        if cell < (2 << level) {
            continue;
        }
        let shift = cell.trailing_zeros();
        let lattice = at.map(|p| p >> shift);
        let fade = at.map(|p| smooth_q16(((p & (cell - 1)) as u32) << (16 - shift)));
        for (part, total) in total.iter_mut().enumerate() {
            let [lo, hi, ..] = params.warp_salts[part * 5 + k];
            let salt = u64::from(lo) | (u64::from(hi) << 32);
            let v: [i32; 8] = std::array::from_fn(|i| {
                let h = (0..3).fold(salt, |h, a| {
                    let c = lattice[a] + ((i >> a) & 1) as i32;
                    mix_hash(h ^ u64::from(c as u32))
                });
                (h >> 40) as i32
            });
            let x = |i: usize| blend(v[i], v[i + 1], fade[0]);
            let y = |i: usize| blend(x(i), x(i + 2), fade[1]);
            let noise = 2 * blend(y(0), y(4), fade[2]) - (1 << 24);
            *total += params.amplitudes[k][0] * ((noise + 32) >> 6);
        }
    }
    total.map(|t| (t + 512) >> 10)
}

/// The octaves' share and the ridged layer's two shares, all Q16.
fn shares(elevation: i32, rough: i32) -> [u32; 3] {
    let calm = elevation.clamp(0, 3_072_000) as u32 * 8 / 375;
    let factor = 22_938 + ((42_598 * calm) >> 16);
    let rs = 22_938 + ((rough as u32 * 42_765 + 0x8000) >> 16);
    let detail = (factor * ((rs + 1) >> 1) + 0x4000) >> 15;
    let high = (elevation - 768_000).clamp(0, 1_280_000) as u32 * 32 / 625;
    [detail, smooth_q16(high), rs]
}

// ---------------------------------------------------------------------------------------------
// The ridged layer's corner vectors: made on the CPU (in f64, as today), rounded to Q14.

/// Per tile and octave a box of cells: (first cell, offset into `corners`), (dims, 0).
struct Ridges {
    boxes: Vec<[i32; 4]>,
    corners: Vec<[u32; 2]>,
    /// Corner vectors made.
    made: usize,
}

fn pack_vector(v: [f64; 3]) -> [u32; 2] {
    let [x, y, z] = v.map(|c| u32::from((c * 16384.0).round() as i32 as u16));
    [x | (y << 16), z]
}

fn ridge_tile(map: &WorldMap, params: &Params, points: &[Point]) -> Ridges {
    let mut out = Ridges {
        boxes: Vec::with_capacity(10),
        corners: Vec::new(),
        made: 0,
    };
    let level = points[0].packed >> 27;
    for (k, cell) in RIDGE_CELLS.into_iter().enumerate() {
        if params.amplitudes[k][1] == 0 || cell < (2 << level) {
            out.boxes.extend([[0; 4]; 2]);
            continue;
        }
        let shift = cell.trailing_zeros();
        let (mut first, mut last) = ([i32::MAX; 3], [i32::MIN; 3]);
        for p in points {
            for a in 0..3 {
                first[a] = first[a].min(p.at[a] >> shift);
                last[a] = last[a].max(p.at[a] >> shift);
            }
        }
        let dims: [usize; 3] = std::array::from_fn(|a| (last[a] - first[a] + 2) as usize);
        let base = out.corners.len();
        let mut used = vec![false; dims[0] * dims[1] * dims[2]];
        let slot = |c: [usize; 3]| c[0] + dims[0] * (c[1] + dims[1] * c[2]);
        for p in points {
            let local: [usize; 3] =
                std::array::from_fn(|a| ((p.at[a] >> shift) - first[a]) as usize);
            for i in 0..8 {
                used[slot(std::array::from_fn(|a| local[a] + ((i >> a) & 1)))] = true;
            }
        }
        out.corners.resize(base + used.len(), [0; 2]);
        for (n, _) in used.iter().enumerate().filter(|(_, u)| **u) {
            let local = [n % dims[0], n / dims[0] % dims[1], n / (dims[0] * dims[1])];
            let corner = std::array::from_fn(|a| (first[a] + local[a] as i32).wrapping_mul(cell));
            out.corners[base + n] = pack_vector(trial::ridged_corner(map, k, corner));
            out.made += 1;
        }
        out.boxes.push([first[0], first[1], first[2], base as i32]);
        out.boxes
            .push([dims[0] as i32, dims[1] as i32, dims[2] as i32, 0]);
    }
    out
}

fn ridges(map: &WorldMap, params: &Params, points: &[Point], threads: usize) -> Ridges {
    let tiles: Vec<&[Point]> = points.chunks(POINTS).collect();
    let parts = machine::par_map(&tiles, 1, threads, |tile| ridge_tile(map, params, tile));
    let mut out = Ridges {
        boxes: Vec::new(),
        corners: Vec::new(),
        made: 0,
    };
    // In tile order, so the buffers are the same at every thread count.
    for part in parts {
        let base = out.corners.len() as i32;
        for (n, mut b) in part.boxes.into_iter().enumerate() {
            if n % 2 == 0 {
                b[3] += base;
            }
            out.boxes.push(b);
        }
        out.corners.extend(part.corners);
        out.made += part.made;
    }
    if out.corners.is_empty() {
        out.corners.push([0; 2]);
    }
    out
}

/// The ridged layer's height at `at` in 1/256 Voxel.
fn ridge(params: &Params, ridges: &Ridges, at: [i32; 3], level: u32, tile: usize) -> i32 {
    let mut total = 0;
    for (k, cell) in RIDGE_CELLS.into_iter().enumerate() {
        let amplitude = params.amplitudes[k][1];
        if amplitude == 0 || cell < (2 << level) {
            continue;
        }
        let shift = cell.trailing_zeros();
        let first = ridges.boxes[(tile * 5 + k) * 2];
        let dims = ridges.boxes[(tile * 5 + k) * 2 + 1];
        let local: [i32; 3] = std::array::from_fn(|a| (at[a] >> shift) - first[a]);
        let base = first[3] + local[0] + dims[0] * (local[1] + dims[1] * local[2]);
        let t = at.map(|p| (p & (cell - 1)) << (14 - shift));
        let a: [i32; 8] = std::array::from_fn(|i| {
            let bit: [i32; 3] = std::array::from_fn(|a| ((i >> a) & 1) as i32);
            let at = base + bit[0] + dims[0] * (bit[1] + dims[1] * bit[2]);
            let [w0, w1] = ridges.corners[at as usize];
            let v = [w0 as u16 as i16, (w0 >> 16) as u16 as i16, w1 as u16 as i16];
            let dot: i32 = (0..3)
                .map(|a| i32::from(v[a]) * (t[a] - bit[a] * 16384))
                .sum();
            (dot + 4096) >> 13
        });
        let u = t.map(fade_q14);
        let near = lerp_q14(u[1], lerp_q14(u[0], a[0], a[1]), lerp_q14(u[0], a[2], a[3]));
        let far = lerp_q14(u[1], lerp_q14(u[0], a[4], a[5]), lerp_q14(u[0], a[6], a[7]));
        let n = lerp_q14(u[2], near, far);
        let fold = (3 * n.abs() - 43_691).abs();
        let shape = ((131_072 - 3 * fold + 1) >> 1).max(0);
        total += scale_q16(amplitude, shape as u32);
    }
    total
}

/// What the twin needs: the same inputs as the shader's.
struct Twin<'a> {
    texels: &'a Texels,
    params: &'a Params,
    salts: [u64; 7],
}

impl Twin<'_> {
    /// Every stage's words of point `index`, as the `stages` entry point writes them.
    fn stages(&self, ridges: &Ridges, index: usize, p: &Point) -> [i32; WORDS] {
        let level = p.packed >> 27;
        let fine = p.fine();
        let plain = self.texels.lookup(fine);
        let moved = warp_offset(self.params, p.at, level);
        let [elevation, rough] = self
            .texels
            .lookup(std::array::from_fn(|a| fine[a] + moved[a]));
        let [detail_share, ridge_share, rs] = shares(elevation, rough);
        let ridged = if ridge_share > 0 {
            ridge(self.params, ridges, p.at, level, index / POINTS)
        } else {
            0
        };
        let detail = part1::fixed_height(&self.salts, p.at, level);
        let height = elevation
            + scale_q16(detail, detail_share)
            + scale_q16(scale_q16(ridged, ridge_share), rs);
        [
            plain[0],
            plain[1],
            moved[0],
            moved[1],
            moved[2],
            elevation,
            rough,
            detail_share as i32,
            ridge_share as i32,
            ridged,
            detail,
            height,
        ]
    }

    fn all(&self, ridges: &Ridges, points: &[Point], threads: usize) -> Vec<[i32; WORDS]> {
        let indices: Vec<usize> = (0..points.len()).collect();
        machine::par_map(&indices, POINTS, threads, |&i| {
            self.stages(ridges, i, &points[i])
        })
    }
}

/// The points at which each stage's words differ, printed; their sum.
fn count_differences(gpu: &[i32], twin: &[[i32; WORDS]]) -> usize {
    println!("| stage | points that differ |");
    println!("|---|--:|");
    let mut differences = 0;
    for (name, from, to) in STAGE_NAMES {
        let differ = gpu
            .as_chunks::<WORDS>()
            .0
            .iter()
            .zip(twin)
            .filter(|(g, t)| g[from..to] != t[from..to])
            .count();
        differences += differ;
        println!("| {name} | {differ} |");
    }
    differences
}

// ---------------------------------------------------------------------------------------------
// Against today's generator.

fn mean_p99_worst(mut values: Vec<f64>) -> (f64, f64, f64) {
    values.sort_by(f64::total_cmp);
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let p99 = values[(values.len() - 1) * 99 / 100];
    (mean, p99, values[values.len() - 1])
}

/// Millimetres of a height in Voxels (5 cm).
const MM: f64 = 50.0;

fn against_today(
    map: &WorldMap,
    sea: f64,
    directions: &[[f64; 3]],
    points: &[Point],
    twin: &[[i32; WORDS]],
    threads: usize,
) {
    let indices: Vec<usize> = (0..points.len()).collect();
    let rows: Vec<[f64; 4]> = machine::par_map(&indices, POINTS, threads, |&i| {
        let up = directions[i];
        let point = up.map(|c| c * sea);
        let w = &twin[i];
        let fine = points[i].fine();
        let plain = trial::fields_unwarped_today(map, up)[0];
        let ours = normalize(std::array::from_fn(|a| f64::from(fine[a] + w[2 + a])));
        let theirs = trial::warped_today(map, point);
        let warp = (0..3)
            .map(|a| (ours[a] - theirs[a]).powi(2))
            .sum::<f64>()
            .sqrt()
            * sea;
        let warped = trial::fields_unwarped_today(map, theirs)[0];
        let height = trial::height_today(map, point, &mut Default::default());
        [
            (f64::from(w[0]) / 256.0 - plain).abs() * MM,
            warp * MM,
            (f64::from(w[5]) / 256.0 - warped).abs() * MM,
            (f64::from(w[11]) / 256.0 - height).abs() * MM,
        ]
    });
    println!("\n## Twin against today (mm)");
    println!("| stage | mean | p99 | worst |");
    println!("|---|--:|--:|--:|");
    let names = [
        "lookup, no warp: elevation",
        "warp: place on the ground",
        "lookup after warp: elevation",
        "full height",
    ];
    for (k, name) in names.into_iter().enumerate() {
        let (mean, p99, worst) = mean_p99_worst(rows.iter().map(|r| r[k]).collect());
        println!("| {name} | {mean:.2} | {p99:.2} | {worst:.2} |");
    }
}

// ---------------------------------------------------------------------------------------------
// GPU.

/// The buffers that stay for a run of the trial, and the two entry points.
struct Trial {
    gpu: part1::Gpu,
    salts: wgpu::Buffer,
    params: wgpu::Buffer,
    map: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    stages: wgpu::ComputePipeline,
    height: wgpu::ComputePipeline,
}

fn shader() -> String {
    // The detail functions of part 1, word for word.
    let from = PART1_WGSL.find("const CELLS").expect("part 1's constants");
    let to = PART1_WGSL.find("@compute").expect("part 1's entry point");
    WGSL.replace("// STAGES", &PART1_WGSL[from..to])
}

fn storage(device: &wgpu::Device, contents: &[u8]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
    })
}

fn empty(device: &wgpu::Device, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage,
        mapped_at_creation: false,
    })
}

/// One batch's buffers.
struct Batch {
    points: wgpu::Buffer,
    boxes: wgpu::Buffer,
    corners: wgpu::Buffer,
    out: wgpu::Buffer,
    staging: wgpu::Buffer,
    bind: wgpu::BindGroup,
    bytes: u64,
}

impl Trial {
    fn new(adapter: usize, texels: &Texels, params: &Params) -> Trial {
        let gpu = part1::make_gpu(adapter, false);
        println!(
            "Using adapter: {} ({:?}, {:?}, driver {} / {})",
            gpu.info.name,
            gpu.info.device_type,
            gpu.info.backend,
            gpu.info.driver,
            gpu.info.driver_info
        );
        let detail = part1::detail_salts(SEED);
        let salts = part1::Salts {
            rows: std::array::from_fn(|k| [detail[k] as u32, (detail[k] >> 32) as u32, 0, 0]),
        };
        let device = &gpu.device;
        let uniform = |contents: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents,
                usage: wgpu::BufferUsages::UNIFORM,
            })
        };
        let salts = uniform(bytemuck::bytes_of(&salts));
        let params = uniform(bytemuck::bytes_of(params));
        let map = storage(device, bytemuck::cast_slice(&texels.words));
        let entries = [
            part1::uniform_entry(0),
            part1::uniform_entry(1),
            part1::storage_entry(2, true),
            part1::storage_entry(3, true),
            part1::storage_entry(4, false),
            part1::storage_entry(5, true),
            part1::storage_entry(6, true),
        ];
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("2b"),
            source: wgpu::ShaderSource::Wgsl(shader().into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("2b"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("2b"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            })
        };
        let stages = pipeline("stages");
        let height = pipeline("height");
        Trial {
            salts,
            params,
            map,
            layout,
            stages,
            height,
            gpu,
        }
    }

    /// Buffers for `points` points of `words` words and `ridges`' sizes; nothing written.
    fn batch(&self, points: usize, ridges: &Ridges, words: usize) -> Batch {
        use wgpu::BufferUsages as Use;
        let device = &self.gpu.device;
        let bytes = (points * words * 4) as u64;
        let input = |size: u64| empty(device, size, Use::STORAGE | Use::COPY_DST);
        let points = input((points * size_of::<Point>()) as u64);
        let boxes = input((ridges.boxes.len() * 16) as u64);
        let corners = input((ridges.corners.len() * 8) as u64);
        let out = empty(device, bytes, Use::STORAGE | Use::COPY_SRC);
        let staging = empty(device, bytes, Use::MAP_READ | Use::COPY_DST);
        let buffers = [
            &self.salts,
            &self.params,
            &points,
            &self.map,
            &out,
            &boxes,
            &corners,
        ];
        let entries: Vec<wgpu::BindGroupEntry<'_>> = (0..)
            .zip(buffers)
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("2b"),
            layout: &self.layout,
            entries: &entries,
        });
        Batch {
            points,
            boxes,
            corners,
            out,
            staging,
            bind,
            bytes,
        }
    }

    fn upload(&self, batch: &Batch, points: &[Point], ridges: &Ridges) {
        let queue = &self.gpu.queue;
        queue.write_buffer(&batch.points, 0, bytemuck::cast_slice(points));
        queue.write_buffer(&batch.boxes, 0, bytemuck::cast_slice(&ridges.boxes));
        queue.write_buffer(&batch.corners, 0, bytemuck::cast_slice(&ridges.corners));
    }

    /// Runs `pipeline`, which writes `words` words for each point, over `points`.
    fn run(
        &self,
        pipeline: &wgpu::ComputePipeline,
        words: usize,
        points: &[Point],
        ridges: &Ridges,
    ) -> Vec<i32> {
        let batch = self.batch(points.len(), ridges, words);
        self.upload(&batch, points, ridges);
        let device = &self.gpu.device;
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &batch.bind, &[]);
            pass.dispatch_workgroups((points.len() as u32).div_ceil(64), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&batch.out, 0, &batch.staging, 0, batch.bytes);
        self.gpu.queue.submit(Some(encoder.finish()));
        bytemuck::pod_collect_to_vec(&part1::read_buffer(device, &batch.staging, batch.bytes))
    }
}

fn fnv(words: &[i32]) -> u64 {
    words.iter().fold(0xcbf2_9ce4_8422_2325, |h, &w| {
        (h ^ u64::from(w as u32)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn all_points(keys: &[part1::TileKey], sea: f64, threads: usize) -> Vec<Point> {
    machine::par_map(keys, 1, threads, |&key| tile_points(key, sea))
        .into_iter()
        .flatten()
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Times.

/// Today's heights of a tile in millimetres of work: the directions, then `height_today`.
fn tile_today(map: &WorldMap, sea: f64, key: part1::TileKey) -> f64 {
    let mut caches = Default::default();
    tile_directions(key, sea)
        .into_iter()
        .map(|up| trial::height_today(map, up.map(|c| c * sea), &mut caches))
        .sum()
}

fn ms(from: std::time::Instant) -> f64 {
    from.elapsed().as_secs_f64() * 1e3
}

fn timings(
    trial_gpu: &Trial,
    map: &WorldMap,
    params: &Params,
    keys: &[part1::TileKey],
    sea: f64,
    threads: usize,
) {
    let timer = part1::Timer::new(&trial_gpu.gpu.device);
    println!("\n## Times (measured; medians of 5 runs after one warm-up; ms)");
    println!(
        "| tiles | CPU points | CPU corners | GPU pass | ask to usable | tiles/s, GPU pass | \
         tiles/s, ask to usable | today, 1 thread | today, {threads} threads |"
    );
    println!("|--:|--:|--:|--:|--:|--:|--:|--:|--:|");
    let mut sizes = Vec::new();
    for count in [64, 256, 591] {
        let keys = &keys[..count];
        let first = ridges(map, params, &all_points(keys, sea, threads), threads);
        let batch = trial_gpu.batch(count * POINTS, &first, 1);
        let job = part1::Job {
            pipeline: &trial_gpu.height,
            bind: &batch.bind,
            output: &batch.out,
            staging: &batch.staging,
        };
        let mut runs: [Vec<f64>; 4] = Default::default();
        for run in 0..6 {
            let asked = std::time::Instant::now();
            let points = all_points(keys, sea, threads);
            let made_points = ms(asked);
            let ridged = ridges(map, params, &points, threads);
            let made_corners = ms(asked) - made_points;
            trial_gpu.upload(&batch, &points, &ridged);
            let groups = (points.len() as u32).div_ceil(64);
            let (gpu_ms, _) =
                part1::timed_dispatch(&trial_gpu.gpu, &timer, &job, groups, batch.bytes);
            if run > 0 {
                for (into, value) in
                    runs.iter_mut()
                        .zip([made_points, made_corners, gpu_ms, ms(asked)])
                {
                    into.push(value);
                }
            }
        }
        let [points_ms, corners_ms, gpu_ms, usable_ms] = runs.map(|mut v| part1::median(&mut v));

        let started = std::time::Instant::now();
        for &key in keys {
            std::hint::black_box(tile_today(map, sea, key));
        }
        let one = ms(started);
        let mut all: Vec<f64> = (0..3)
            .map(|_| {
                let started = std::time::Instant::now();
                std::hint::black_box(machine::par_map(keys, 1, threads, |&key| {
                    tile_today(map, sea, key)
                }));
                ms(started)
            })
            .collect();
        let all = part1::median(&mut all);
        println!(
            "| {count} | {points_ms:.1} | {corners_ms:.1} | {gpu_ms:.2} | {usable_ms:.1} | \
             {:.0} | {:.0} | {one:.0} | {all:.1} |",
            count as f64 / gpu_ms * 1e3,
            count as f64 / usable_ms * 1e3,
        );
        sizes.push((
            count,
            first.made,
            first.corners.len() * 8 + first.boxes.len() * 16,
            count * POINTS * size_of::<Point>(),
        ));
    }
    for (count, made, corners, points) in sizes {
        println!(
            "{count} tiles: {made} corner vectors made, {} KiB of corners and boxes sent, {} KiB \
             of points sent",
            corners / 1024,
            points / 1024
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Main.

fn main() {
    let mut adapter = 0_usize;
    let mut exact = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--adapter" => {
                adapter = args
                    .next()
                    .expect("--adapter N")
                    .parse()
                    .expect("a whole adapter index");
            }
            "--exact" => exact = true,
            other => panic!("`{other}` is not an option"),
        }
    }
    if std::path::Path::new(r"C:\Users\hshekhar\bvx-agent\QUIET").exists() {
        eprintln!("QUIET is present: the PC is not ours for heavy work");
        return;
    }
    let threads = machine::threads();
    println!("CPU threads: {threads}");
    // A map of another size has its own folder: the cache file name does not carry the size.
    let (size, dir) = if exact {
        (1024, cache::default_dir().map(|d| d.join("trial-1024")))
    } else {
        (world_map::WORLD_MAP_SIZE, cache::default_dir())
    };
    let loaded = cache::load_or_build(dir.as_deref(), SEED, size, world_map::WORLD_RADIUS, threads);
    println!(
        "World map {size}: {:?} in {:.2} s",
        loaded.outcome,
        loaded.took.as_secs_f64()
    );
    let planet = Planet::from_shared_map(std::sync::Arc::new(loaded.map));
    let map = planet.map();
    let sea = planet.sea_radius();
    let texels = Texels::new(map, threads);
    println!("Map buffer: {} MiB", (texels.words.len() * 4) >> 20);
    let params = params(map, texels.log2);
    let trial_gpu = Trial::new(adapter, &texels, &params);
    let twin = Twin {
        texels: &texels,
        params: &params,
        salts: part1::detail_salts(SEED),
    };

    let places = places(&planet, threads);
    let keys = tiles_around(&places, sea, if exact { 40 } else { 591 });
    let points = all_points(&keys, sea, threads);
    let ridged = ridges(map, &params, &points, threads);

    // ------------------------------------------------------------ GPU against the CPU twin
    let gpu_words = trial_gpu.run(&trial_gpu.stages, WORDS, &points, &ridged);
    let twin_words = twin.all(&ridged, &points, threads);
    println!(
        "\n## GPU against CPU twin ({} tiles, {} points)",
        keys.len(),
        points.len()
    );
    let mut differences = count_differences(&gpu_words, &twin_words);
    // The pass that is timed: its own entry point, one word for each point.
    let heights = trial_gpu.run(&trial_gpu.height, 1, &points, &ridged);
    let differ = heights
        .iter()
        .zip(&twin_words)
        .filter(|(g, t)| **g != t[11])
        .count();
    println!("| full height, the timed pass | {differ} |");
    differences += differ;
    println!("Output hash of the GPU heights: {:016x}", fnv(&heights));
    println!("Output hash of the GPU words: {:016x}", fnv(&gpu_words));
    println!("Adapter: {}", trial_gpu.gpu.info.name);
    for (name, share) in [("ridged layer", 9), ("ridged share", 8)] {
        let on = twin_words.iter().filter(|w| w[share] != 0).count();
        println!("Points with a {name} above 0: {on}");
    }
    if exact {
        if differences != 0 {
            std::process::exit(1);
        }
        return;
    }

    // ------------------------------------------------------------ twin against today
    let directions: Vec<[f64; 3]> =
        machine::par_map(&keys, 1, threads, |&key| tile_directions(key, sea))
            .into_iter()
            .flatten()
            .collect();
    against_today(map, sea, &directions, &points, &twin_words, threads);
    for (name, place) in places.iter().zip(0..) {
        let first = place * POINTS;
        println!(
            "{}: {:.1} m at its first point",
            name.0,
            f64::from(twin_words[first][11]) / 256.0 / 20.0
        );
    }

    // ------------------------------------------------------------ times
    timings(&trial_gpu, map, &params, &keys, sea, threads);
}
