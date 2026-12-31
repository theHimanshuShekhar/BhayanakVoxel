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

#[path = "ground_gpu_trial_2b/fill_beds.rs"]
mod fill_beds;
#[path = "ground_gpu_trial_2b/frame.rs"]
mod frame;
#[path = "ground_gpu_trial_2b/ice_why.rs"]
mod ice_why;
#[path = "ground_gpu_trial_2b/proofs.rs"]
mod proofs;
#[path = "ground_gpu_trial_2b/twin_time.rs"]
mod twin_time;

use std::collections::BTreeSet;

use bytemuck::{Pod, Zeroable};
use planet_gen::planet::Planet;
use planet_gen::trial;
use planet_gen::trial::whole;
use planet_gen::world_map::{self, WorldMap, cache};
use wgpu::util::DeviceExt;

const WGSL: &str = include_str!("ground_gpu_trial_2b.wgsl");
const PART1_WGSL: &str = include_str!("ground_gpu_trial_tile.wgsl");

const SEED: u64 = 0xB4A7_A9AC;
const TILE: i64 = 64;
const POINTS: usize = (TILE * TILE) as usize;
/// Words the `stages` entry point writes for each point.
const WORDS: usize = 24;
const STAGE_NAMES: [(&str, usize, usize); 13] = [
    ("point positions", 12, 18),
    ("lookup, no warp", 0, 2),
    ("warp", 2, 5),
    ("lookup, warped", 5, 7),
    ("roughness shares", 7, 9),
    ("ridged layer", 9, 10),
    ("part 1 detail", 10, 11),
    ("full height", 11, 12),
    ("Glacier ice top", 18, 19),
    ("surface with ice", 19, 20),
    ("strata: Province site", 20, 21),
    ("strata: inside and strength", 21, 23),
    ("strata: step", 23, 24),
];

// ---------------------------------------------------------------------------------------------
// Tile points.

/// All the CPU sends for a tile: the place of its first point, in points of the tile's level
/// along the two face axes, then the face and the level.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Tile {
    origin: [i32; 2],
    face: u32,
    level: u32,
}

impl Tile {
    fn new(key: part1::TileKey) -> Tile {
        Tile {
            origin: key.at.map(|a| a * TILE as i32),
            face: u32::from(key.face),
            level: u32::from(key.level),
        }
    }
}

/// A point of a tile, in whole numbers.
#[derive(Clone, Copy)]
struct Point {
    /// The direction in 1/256 lattice point, at sea level.
    fine: [i32; 3],
    /// The nearest lattice point (2 Voxels).
    at: [i32; 3],
    level: u32,
}

/// (a * b) >> s, rounded.
fn mul_shift(a: u32, b: u32, s: u32) -> u32 {
    ((u64::from(a) * u64::from(b) + (1 << (s - 1))) >> s) as u32
}

/// (sine, cosine) in Q31 of the angle `x` in Q31 radians, `x` at most 1: Taylor series.
fn sin_cos(x: u32) -> (u32, u32) {
    let x2 = mul_shift(x, x, 31);
    let step = |c: u32, rest: u32| c - mul_shift(x2, rest, 31);
    let sine = step(
        357_913_941,
        step(17_895_697, step(426_088, step(5_918, 54))),
    );
    let cosine = step(
        1_073_741_824,
        step(89_478_485, step(2_982_616, step(53_261, 592))),
    );
    (mul_shift(x, step(1 << 31, sine), 31), step(1 << 31, cosine))
}

/// 1 / sqrt(s) in Q30 for `s` in Q31 within [0.75, 1]: three Newton steps.
fn inverse_sqrt(s: u32) -> u32 {
    let mut r = (3_u32 << 29) - (s >> 2);
    for _ in 0..3 {
        let sr2 = mul_shift(s, mul_shift(r, r, 30), 31);
        r = mul_shift(r, (3_u32 << 30) - sr2, 31);
    }
    r
}

/// (negative, sine, cosine) of the angle at point `step` along axis `a` of `tile`.
fn angle_of(params: &Params, tile: &Tile, a: usize, step: i32) -> (bool, u32, u32) {
    let n = (tile.origin[a] + step) << tile.level;
    // Voxels along the arc times 2^51 / radius, to Q31 radians.
    let x = mul_shift(n.unsigned_abs(), params.head[1], 20);
    let (sine, cosine) = sin_cos(x);
    (n < 0, sine, cosine)
}

/// Point `(i, j)` of `tile`: the cube face projection of `tile_directions`, in whole numbers.
fn point_of(params: &Params, tile: &Tile, i: i32, j: i32) -> Point {
    point_at(
        params,
        tile,
        angle_of(params, tile, 0, i),
        angle_of(params, tile, 1, j),
    )
}

/// [`point_of`] with the two angles made: a tile has only 64 of each.
fn point_at(
    params: &Params,
    tile: &Tile,
    (neg1, s1, c1): (bool, u32, u32),
    (neg2, s2, c2): (bool, u32, u32),
) -> Point {
    // (1, tan a, tan b) times cos a * cos b.
    let v = [
        mul_shift(c1, c2, 31),
        mul_shift(s1, c2, 31),
        mul_shift(c1, s2, 31),
    ];
    let square = v.iter().map(|&c| u64::from(c) * u64::from(c)).sum::<u64>();
    let r = inverse_sqrt(((square + (1 << 30)) >> 31) as u32);
    let major = (tile.face / 2) as usize;
    let mut fine = [0; 3];
    for (k, negative) in [!tile.face.is_multiple_of(2), neg1, neg2]
        .into_iter()
        .enumerate()
    {
        let size = mul_shift(mul_shift(v[k], r, 30), params.head[2], 31) as i32;
        fine[(major + k) % 3] = if negative { -size } else { size };
    }
    Point {
        fine,
        at: fine.map(|c| (c + 128) >> 8),
        level: tile.level,
    }
}

fn twin_point(params: &Params, tiles: &[Tile], index: usize) -> Point {
    let (i, j) = (index % TILE as usize, index / TILE as usize % TILE as usize);
    point_of(params, &tiles[index / POINTS], i as i32, j as i32)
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

    /// The face of the direction `w` and the position on it in texels, Q16.
    fn place(&self, w: [i32; 3]) -> (usize, i32, i32) {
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
        (face, self.along(dot(u), depth), self.along(dot(v), depth))
    }

    /// The word of texel `(i, j)` of `face`, `i` and `j` from -1 to the size.
    fn word(&self, face: usize, i: i32, j: i32) -> i32 {
        let side = (1_usize << self.log2) + 2;
        self.words[face * side * side + (j + 1) as usize * side + (i + 1) as usize]
    }

    /// (elevation in 1/256 Voxel, roughness in 1/(255 * 256)) at the direction `w`.
    fn lookup(&self, w: [i32; 3]) -> [i32; 2] {
        self.lookup_at(self.place(w))
    }

    /// [`Texels::lookup`] at a [`Texels::place`].
    fn lookup_at(&self, (face, x, y): (usize, i32, i32)) -> [i32; 2] {
        let (x, y) = (x - 0x8000, y - 0x8000);
        let (tx, ty) = ((x & 0xffff) as u32, (y & 0xffff) as u32);
        let (i, j) = (x >> 16, y >> 16);
        let w00 = self.word(face, i, j);
        let w10 = self.word(face, i + 1, j);
        let w01 = self.word(face, i, j + 1);
        let w11 = self.word(face, i + 1, j + 1);
        let pair =
            |f: fn(i32) -> i32| blend(blend(f(w00), f(w10), tx), blend(f(w01), f(w11), tx), ty);
        [pair(|w| (w >> 8) << 4), pair(|w| (w & 255) << 8)]
    }

    // ---- The slope of the ground, for the ridged layer's corner vectors ----------------------
    //
    // In a face's own frame (normal n, axes u and v) a texel centre is on the cube at
    // n + a u + b v, with (a, b) the map's quadratic warp of its coordinates. The slope as a
    // vector along the ground is then exactly (-(a p + b q), p, q), where p is the elevation's
    // change per unit of `a` along the ground: p = de/di * 3 |cube| size / (4 R (1 + |c_i|)).

    /// The cube coordinate of the centre of texel `i` in Q30 (beyond the face: past 1).
    fn coordinate_q30(&self, i: i32) -> i32 {
        (2 * i + 1 - (1 << self.log2)) << (30 - self.log2)
    }

    /// The slope at the centre of texel `(i, j)` inside `face`: a world vector in Q22.
    fn slope(&self, params: &Params, face: usize, i: i32, j: i32) -> [i32; 3] {
        let c = [self.coordinate_q30(i), self.coordinate_q30(j)];
        let [a, b] = c.map(warp_q30);
        let square = |x: i32| mul_shift(x.unsigned_abs(), x.unsigned_abs(), 30);
        let length = (u64::from((1 << 30) + square(a) + square(b)) << 30).isqrt() as u32;
        let elevation = |di, dj| self.word(face, i + di, j + dj) >> 8;
        let along = |d: i32, c: i32| {
            let ratio = ratio_q30(length, (1 << 30) + c.unsigned_abs());
            let m = mul_shift(params.corner[0], ratio, 30);
            let size = mul_shift(d.unsigned_abs(), m, 14).min(1 << 28) as i32;
            if d < 0 { -size } else { size }
        };
        let p = along(elevation(1, 0) - elevation(-1, 0), c[0]);
        let q = along(elevation(0, 1) - elevation(0, -1), c[1]);
        let normal = -(signed_mul(a, p, 30) + signed_mul(b, q, 30));
        let [n, u, v] = trial::FACE_AXES[face];
        std::array::from_fn(|k| {
            normal * i32::from(n[k]) + p * i32::from(u[k]) + q * i32::from(v[k])
        })
    }

    /// The slope at texel `(i, j)`, which may be one beyond the face's edge: the texel across
    /// it, and at a cube corner the mean of the three around it.
    fn slope_beyond(&self, params: &Params, face: usize, i: i32, j: i32) -> [i32; 3] {
        let last = (1_i32 << self.log2) - 1;
        let (ci, cj) = (i.clamp(0, last), j.clamp(0, last));
        // The texel across the edge: where the centre of the texel beyond it falls on the cube.
        let across = |i: i32, j: i32| {
            let [n, u, v] = trial::FACE_AXES[face];
            let (a, b) = (
                warp_q30(self.coordinate_q30(i)),
                warp_q30(self.coordinate_q30(j)),
            );
            let w = std::array::from_fn(|k| {
                i32::from(n[k]) * (1 << 30) + i32::from(u[k]) * a + i32::from(v[k]) * b
            });
            let (face, x, y) = self.place(w);
            let (i, j) = ((x >> 16).clamp(0, last), (y >> 16).clamp(0, last));
            self.slope(params, face, i, j)
        };
        match (i != ci, j != cj) {
            (false, false) => self.slope(params, face, i, j),
            (true, false) => across(i, cj),
            (false, true) => across(ci, j),
            (true, true) => {
                let (a, b) = (across(i, cj), across(ci, j));
                let inner = self.slope(params, face, ci, cj);
                std::array::from_fn(|k| (inner[k] + a[k] + b[k]) / 3)
            }
        }
    }

    /// The elevation (1/256 Voxel) and the slope (Q22) at the direction `w`, bilinear.
    fn grain(&self, params: &Params, w: [i32; 3]) -> (i32, [i32; 3]) {
        let (face, x, y) = self.place(w);
        let (x, y) = (x - 0x8000, y - 0x8000);
        let (tx, ty) = ((x & 0xffff) as u32, (y & 0xffff) as u32);
        let (i, j) = (x >> 16, y >> 16);
        let s: [[i32; 3]; 4] = std::array::from_fn(|n| {
            self.slope_beyond(params, face, i + (n & 1) as i32, j + (n >> 1) as i32)
        });
        let slope = std::array::from_fn(|k| {
            blend(blend(s[0][k], s[1][k], tx), blend(s[2][k], s[3][k], tx), ty)
        });
        (self.lookup(w)[0], slope)
    }
}

/// floor(num * 2^30 / den).
fn ratio_q30(num: u32, den: u32) -> u32 {
    ((u64::from(num) << 30) / u64::from(den)) as u32
}

/// (a * b) >> s, rounded on the size, with the sign of the product.
fn signed_mul(a: i32, b: i32, s: u32) -> i32 {
    let size = mul_shift(a.unsigned_abs(), b.unsigned_abs(), s) as i32;
    if (a < 0) != (b < 0) { -size } else { size }
}

/// The map's quadratic warp t (2 + |t|) / 3 in Q30.
fn warp_q30(c: i32) -> i32 {
    let t = c.unsigned_abs();
    let size = (mul_shift(t, (1 << 31) + t, 30) / 3) as i32;
    if c < 0 { -size } else { size }
}

fn length_of(v: [i32; 3], extra: u32) -> u32 {
    let square = v
        .iter()
        .map(|&c| u64::from(c.unsigned_abs()) * u64::from(c.unsigned_abs()))
        .sum::<u64>();
    (square << extra).isqrt() as u32
}

/// The direction of the lattice point `corner` in Q30.
fn up_q30(corner: [i32; 3]) -> [i32; 3] {
    // Lengths in 1/1024 lattice point.
    let length = length_of(corner, 20);
    std::array::from_fn(|a| {
        let size = ratio_q30(corner[a].unsigned_abs() << 10, length) as i32;
        if corner[a] < 0 { -size } else { size }
    })
}

/// Where the map is read for the direction `up`: warped as a point at sea level, with the warp's
/// octaves that a tile of `level` keeps.
fn warped(params: &Params, up: [i32; 3], level: u32) -> [i32; 3] {
    let sea = up.map(|c| signed_mul(c, params.corner[2] as i32, 30));
    let moved = warp_offset(params, sea, level);
    std::array::from_fn(|a| signed_mul(up[a], params.corner[1] as i32, 30) + moved[a])
}

/// The ridged corner vector of octave `k` at the lattice point `corner`, in Q14, packed: the
/// formulas of `detail::ridged::corner_vector`.
fn corner_vector(
    texels: &Texels,
    params: &Params,
    level: u32,
    k: usize,
    corner: [i32; 3],
) -> [u32; 2] {
    if corner == [0; 3] {
        return [0; 2];
    }
    let up = up_q30(corner);
    let w = warped(params, up, level);
    let (elevation, slope) = texels.grain(params, w);
    let steepness = length_of(slope, 0);
    let smooth = |x: i32, from: i32, span: i32| {
        smooth_q16(ratio_q30((x - from).clamp(0, span) as u32, span as u32) >> 14)
    };
    let [low, span, high, high_span] = params.limits;
    let strength = mul_shift(
        smooth(steepness as i32, low, span),
        smooth(elevation, high, high_span),
        16,
    );
    if strength == 0 {
        return [0; 2];
    }
    let hash = |h: usize| {
        let [lo, hi, ..] = params.ridge_salts[k * 3 + h];
        let salt = u64::from(lo) | (u64::from(hi) << 32);
        let h = corner
            .into_iter()
            .fold(salt, |h, c| mix_hash(h ^ u64::from(c as u32)));
        (h >> 32) as u32
    };
    let uphill: [i32; 3] = std::array::from_fn(|a| {
        let size = ratio_q30(slope[a].unsigned_abs(), steepness) as i32;
        if slope[a] < 0 { -size } else { size }
    });
    let side: [i32; 3] = std::array::from_fn(|a| {
        let (b, c) = ((a + 1) % 3, (a + 2) % 3);
        signed_mul(up[b], uphill[c], 30) - signed_mul(up[c], uphill[b], 30)
    });
    // (2 h - 1) * 0.84 in Q30.
    let turn = signed_mul((hash(0) ^ 0x8000_0000) as i32, 901_943_132, 31);
    let axis: [i32; 3] = std::array::from_fn(|a| uphill[a] + signed_mul(turn, side[a], 30));
    let along = length_of(axis, 0);
    // 0.4 + 0.6 h, in Q30, times the strength.
    let factor = 429_496_730 + ((u64::from(hash(1)) * 644_245_094) >> 32) as u32;
    let mut size = mul_shift(factor, strength, 16) as i32;
    if hash(2) < 0x8000_0000 {
        size = -size;
    }
    let [x, y, z] = axis.map(|c| {
        let unit = ratio_q30(c.unsigned_abs(), along) as i32;
        let unit = if c < 0 { -unit } else { unit };
        // Q30 times Q30 to Q14.
        u32::from(signed_mul(unit, size, 46) as u16)
    });
    [x | (y << 16), z]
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
    /// The slope's factor 3 size 2^36 / (128 radius); the radius in 1/256 lattice point of the
    /// warp and in lattice points.
    corner: [u32; 4],
    /// The ridged strength: (steepness from, over) in Q22, (height from, over) in 1/256 Voxel.
    limits: [i32; 4],
    /// mix(salt) of hash `h` of octave `k` at `k * 3 + h`, (low, high).
    ridge_salts: [[u32; 4]; 15],
    /// Ice tiles along a face's side.
    ice: [u32; 4],
}

const WARP_CELLS: [i32; 5] = [65536, 16384, 8192, 4096, 1024];
const WARP_METRES: [i32; 5] = [192, 92, 61, 46, 12];
const RIDGE_CELLS: [i32; 5] = [4096, 1024, 256, 64, 16];

fn mix_hash(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn params(map: &WorldMap, log2: u32, sea: f64) -> Params {
    // The only floats: these constants of the Planet, made once.
    assert!(sea.fract() == 0.0 && sea >= 600_000.0, "sea radius {sea}");
    let seed = trial::warp_seed(map);
    let share = trial::ridged_share(map);
    let [slope, height_m] = trial::ridged_limits(map);
    let radius = map.radius();
    let q22 = |x: f64| (x * f64::from(1 << 22)).round() as i32;
    // 20 Voxels a metre, 256 steps a Voxel.
    let q8 = |m: f64| (m * 20.0 * 256.0).round() as i32;
    Params {
        head: [
            log2,
            ((1_u64 << 51) as f64 / sea).round() as u32,
            (sea * 128.0) as u32,
            0,
        ],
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
        corner: [
            ((3_u64 << (log2 + 36)) / (128 * radius as u64)) as u32,
            radius as u32 * 128,
            radius as u32 / 2,
            0,
        ],
        limits: [
            q22(slope.0),
            q22(slope.1) - q22(slope.0),
            q8(height_m.0),
            q8(height_m.1) - q8(height_m.0),
        ],
        ice: [(1 << log2) / ICE_TILE, 0, 0, 0],
        ridge_salts: std::array::from_fn(|n| {
            let (k, h) = (n / 3, n % 3);
            let seed = trial::ridged_seed(map, k);
            let salt = seed ^ (h as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let h = mix_hash(salt);
            [h as u32, (h >> 32) as u32, 0, 0]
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

/// The cell each warp octave was last read in and its corners' values: a cache, so it changes no
/// result.
/// A lattice cell and the three parts' values at its eight corners.
type WarpCell = ([i32; 3], [[i32; 8]; 3]);

#[derive(Default)]
struct WarpCells([Option<WarpCell>; 5]);

/// The warp's displacement at lattice point `at` in 1/256 lattice point.
fn warp_offset(params: &Params, at: [i32; 3], level: u32) -> [i32; 3] {
    warp_offset_in(params, at, level, &mut WarpCells::default())
}

/// [`warp_offset`] with the last cells kept in `cells`.
fn warp_offset_in(params: &Params, at: [i32; 3], level: u32, cells: &mut WarpCells) -> [i32; 3] {
    let mut total = [0_i32; 3];
    for (k, cell) in WARP_CELLS.into_iter().enumerate() {
        if cell < (2 << level) {
            continue;
        }
        let shift = cell.trailing_zeros();
        let lattice = at.map(|p| p >> shift);
        let fade = at.map(|p| smooth_q16(((p & (cell - 1)) as u32) << (16 - shift)));
        if !matches!(&cells.0[k], Some((kept, _)) if *kept == lattice) {
            let values: [[i32; 8]; 3] = std::array::from_fn(|part| {
                let [lo, hi, ..] = params.warp_salts[part * 5 + k];
                let salt = u64::from(lo) | (u64::from(hi) << 32);
                std::array::from_fn(|i| {
                    let h = (0..3).fold(salt, |h, a| {
                        let c = lattice[a] + ((i >> a) & 1) as i32;
                        mix_hash(h ^ u64::from(c as u32))
                    });
                    (h >> 40) as i32
                })
            });
            cells.0[k] = Some((lattice, values));
        }
        let Some((_, values)) = &cells.0[k] else {
            unreachable!("just made")
        };
        for (v, total) in values.iter().zip(&mut total) {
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
// The ridged layer's boxes of cells: all the CPU makes. A shader pass fills their corner vectors.

/// Per tile and octave a box of cells: (first cell, offset into the corner vectors),
/// (dims, the tile's level).
struct Ridges {
    boxes: Vec<[i32; 4]>,
    /// The strata step's cell table (`Strata::cells`).
    cells: Vec<i32>,
    /// Corner vectors in all the boxes.
    corners: usize,
}

/// The boxes of one tile's cells, from its four corner points.
fn ridge_tile(params: &Params, tile: &Tile) -> Ridges {
    let mut out = Ridges {
        boxes: Vec::with_capacity(10),
        cells: Vec::new(),
        corners: 0,
    };
    let level = tile.level;
    let (mut low, mut high) = ([i32::MAX; 3], [i32::MIN; 3]);
    for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let end = TILE as i32 - 1;
        let at = point_of(params, tile, i * end, j * end).at;
        for a in 0..3 {
            low[a] = low[a].min(at[a]);
            high[a] = high[a].max(at[a]);
        }
    }
    // The tile bulges beyond its corners: by less than (its diagonal)^2 / (4 radius), in lattice
    // points; 2 more for the roundings.
    let diagonal = 45_i64 << level;
    let margin = 2 + (diagonal * diagonal / i64::from(params.head[2] >> 6)) as i32;
    for (k, cell) in RIDGE_CELLS.into_iter().enumerate() {
        if params.amplitudes[k][1] == 0 || cell < (2 << level) {
            out.boxes.extend([[0, 0, 0, out.corners as i32], [0; 4]]);
            continue;
        }
        let shift = cell.trailing_zeros();
        let first: [i32; 3] = std::array::from_fn(|a| (low[a] - margin) >> shift);
        let dims: [i32; 3] = std::array::from_fn(|a| ((high[a] + margin) >> shift) - first[a] + 2);
        out.boxes
            .push([first[0], first[1], first[2], out.corners as i32]);
        out.boxes.push([dims[0], dims[1], dims[2], level as i32]);
        out.corners += (dims[0] * dims[1] * dims[2]) as usize;
    }
    out
}

fn ridges(params: &Params, tiles: &[Tile], threads: usize) -> Ridges {
    let parts = machine::par_map(tiles, 8, threads, |tile| ridge_tile(params, tile));
    let mut out = Ridges {
        boxes: Vec::with_capacity(tiles.len() * 10),
        cells: Vec::new(),
        corners: 0,
    };
    // In tile order, so the buffers are the same at every thread count.
    for part in parts {
        let base = out.corners as i32;
        for (n, mut b) in part.boxes.into_iter().enumerate() {
            if n % 2 == 0 {
                b[3] += base;
            }
            out.boxes.push(b);
        }
        out.corners += part.corners;
    }
    out
}

/// The CPU twin of the corner pass: every box's corner vectors in order.
fn twin_corners(
    texels: &Texels,
    params: &Params,
    ridges: &Ridges,
    threads: usize,
) -> Vec<[u32; 2]> {
    let boxes: Vec<(usize, &[[i32; 4]])> = ridges.boxes.chunks(2).enumerate().collect();
    let parts = machine::par_map(&boxes, 1, threads, |&(n, pair)| {
        let (first, dims) = (pair[0], pair[1]);
        let k = n % 5;
        (0..dims[0] * dims[1] * dims[2])
            .map(|m| {
                let local = [m % dims[0], m / dims[0] % dims[1], m / (dims[0] * dims[1])];
                let corner = std::array::from_fn(|a| (first[a] + local[a]) * RIDGE_CELLS[k]);
                corner_vector(texels, params, dims[3] as u32, k, corner)
            })
            .collect::<Vec<_>>()
    });
    parts.into_iter().flatten().collect()
}

// The tiles of the small set may all lie inside a face. These boxes lie on the cube's 8 corners
// and the middle of its 12 edges, where the slope reads texels of the neighbouring face.

fn edge_boxes(params: &Params) -> Ridges {
    let mut out = Ridges {
        boxes: Vec::new(),
        cells: Vec::new(),
        corners: 0,
    };
    let radius = f64::from(params.corner[2]);
    // A box of `side`^3 cells of octave `k` about the lattice point `at`, the only box of its
    // five.
    let mut push = |k: usize, side: i32, at: [i32; 3]| {
        let shift = RIDGE_CELLS[k].trailing_zeros();
        let first = at.map(|c| (c >> shift) - side / 2);
        for octave in 0..5 {
            let offset = out.corners as i32;
            if octave == k {
                out.boxes.push([first[0], first[1], first[2], offset]);
                out.boxes.push([side, side, side, 0]);
                out.corners += (side * side * side) as usize;
            } else {
                out.boxes.extend([[0, 0, 0, offset], [0; 4]]);
            }
        }
    };
    for n in 0..27 {
        let dir = [n % 3 - 1, n / 3 % 3 - 1, n / 9 - 1];
        let off = dir.iter().filter(|&&d| d != 0).count();
        if off < 2 {
            continue;
        }
        let at = dir.map(|d| (f64::from(d) * radius / (off as f64).sqrt()).round() as i32);
        push(0, 8, at);
        if off == 3 {
            // Few places read beyond two edges: finer cells about the point that the warp
            // moves onto the cube corner.
            let up = up_q30(at);
            let moved = warped(params, up, 0);
            let from = std::array::from_fn(|a| {
                let still = signed_mul(up[a], params.corner[1] as i32, 30);
                at[a] - ((moved[a] - still) >> 8)
            });
            push(1, 16, from);
        }
    }
    out
}

/// How many corners of `ridges` read texels beyond one edge of a face, and beyond two.
fn beyond_counts(texels: &Texels, params: &Params, ridges: &Ridges) -> [usize; 2] {
    let size = 1 << texels.log2;
    let mut counts = [0; 2];
    for (n, pair) in ridges.boxes.chunks(2).enumerate() {
        let (first, dims) = (pair[0], pair[1]);
        for m in 0..dims[0] * dims[1] * dims[2] {
            let local = [m % dims[0], m / dims[0] % dims[1], m / (dims[0] * dims[1])];
            let corner = std::array::from_fn(|a| (first[a] + local[a]) * RIDGE_CELLS[n % 5]);
            let (_, x, y) = texels.place(warped(params, up_q30(corner), 0));
            let out = [x, y]
                .into_iter()
                .filter(|&c| {
                    let i = (c - 0x8000) >> 16;
                    i < 0 || i + 1 >= size
                })
                .count();
            if out > 0 {
                counts[out - 1] += 1;
            }
        }
    }
    counts
}

/// The ridged layer's height at `at` in 1/256 Voxel.
fn ridge(
    params: &Params,
    ridges: &Ridges,
    corners: &[[u32; 2]],
    at: [i32; 3],
    level: u32,
    tile: usize,
) -> i32 {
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
        assert!(
            (0..3).all(|a| local[a] >= 0 && local[a] + 1 < dims[a]),
            "a point outside its tile's box"
        );
        let base = first[3] + local[0] + dims[0] * (local[1] + dims[1] * local[2]);
        let t = at.map(|p| (p & (cell - 1)) << (14 - shift));
        let a: [i32; 8] = std::array::from_fn(|i| {
            let bit: [i32; 3] = std::array::from_fn(|a| ((i >> a) & 1) as i32);
            let at = base + bit[0] + dims[0] * (bit[1] + dims[1] * bit[2]);
            let [w0, w1] = corners[at as usize];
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
    corners: Vec<[u32; 2]>,
    ice: &'a Ice,
    strata: &'a Strata<'a>,
}

/// The strata step's tables: the beds once, and the Province cells near each batch's tiles.
struct Strata<'a> {
    tables: whole::Tables<'a>,
    beds: Vec<i32>,
}

impl<'a> Strata<'a> {
    fn new(map: &'a WorldMap) -> Strata<'a> {
        let tables = whole::Tables::new(map);
        let beds = tables.beds();
        Strata { tables, beds }
    }

    /// The cell table of `tiles`. Each component of a point's place is monotone between the
    /// tile's edges and the face's middle lines, so those nine points bound it.
    fn cells(&self, params: &Params, tiles: &[Tile]) -> whole::Cells {
        self.cells_on(params, tiles, machine::threads())
    }

    fn cells_on(&self, params: &Params, tiles: &[Tile], threads: usize) -> whole::Cells {
        let boxes: Vec<_> = tiles
            .iter()
            .map(|tile| {
                self.tables.stepped_at(tile.level).then(|| {
                    let steps = |a: usize| {
                        let middle = (-tile.origin[a]).clamp(0, TILE as i32 - 1);
                        [0, TILE as i32 - 1, middle]
                    };
                    let (mut low, mut high) = ([i32::MAX; 3], [i32::MIN; 3]);
                    for i in steps(0) {
                        for j in steps(1) {
                            let fine = point_of(params, tile, i, j).fine;
                            for a in 0..3 {
                                // Room for the rounding of the projection.
                                low[a] = low[a].min(fine[a] - 16);
                                high[a] = high[a].max(fine[a] + 16);
                            }
                        }
                    }
                    (low, high)
                })
            })
            .collect();
        self.tables.cells_on(&boxes, threads)
    }
}

impl Twin<'_> {
    /// Every stage's words of point `index`, as the `stages` entry point writes them.
    fn stages(&self, ridges: &Ridges, index: usize, tiles: &[Tile]) -> [i32; WORDS] {
        let p = twin_point(self.params, tiles, index);
        let (level, fine) = (p.level, p.fine);
        let plain = self.texels.lookup(fine);
        let moved = warp_offset(self.params, p.at, level);
        let [elevation, rough] = self
            .texels
            .lookup(std::array::from_fn(|a| fine[a] + moved[a]));
        let [detail_share, ridge_share, rs] = shares(elevation, rough);
        let ridged = if ridge_share > 0 {
            ridge(
                self.params,
                ridges,
                &self.corners,
                p.at,
                level,
                index / POINTS,
            )
        } else {
            0
        };
        let detail = part1::fixed_height(&self.salts, p.at, level);
        let height = elevation
            + scale_q16(detail, detail_share)
            + scale_q16(scale_q16(ridged, ridge_share), rs);
        let step = whole::step(
            &self.strata.beds,
            &ridges.cells,
            self.strata.tables.cell_shift(),
            index / POINTS,
            fine,
            height,
            rough,
            level,
        );
        let stepped = height + step.shift;
        let (face, x, y) = self
            .texels
            .place(std::array::from_fn(|a| fine[a] + moved[a]));
        let ice = self.ice.sample(face, x, y);
        let surface = if covers(ice, stepped) { ice } else { stepped };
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
            p.at[0],
            p.at[1],
            p.at[2],
            fine[0],
            fine[1],
            fine[2],
            ice,
            surface,
            step.site,
            step.inside as i32,
            step.strength as i32,
            step.shift,
        ]
    }

    fn all(&self, ridges: &Ridges, tiles: &[Tile], threads: usize) -> Vec<[i32; WORDS]> {
        let indices: Vec<usize> = (0..tiles.len() * POINTS).collect();
        machine::par_map(&indices, POINTS, threads, |&i| {
            self.stages(ridges, i, tiles)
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
    twin: &[[i32; WORDS]],
    threads: usize,
) {
    let indices: Vec<usize> = (0..directions.len()).collect();
    let rows: Vec<[f64; 6]> = machine::par_map(&indices, POINTS, threads, |&i| {
        let up = directions[i];
        let point = up.map(|c| c * sea);
        let w = &twin[i];
        let at: [i32; 3] = std::array::from_fn(|a| w[12 + a]);
        let fine: [i32; 3] = std::array::from_fn(|a| w[15 + a]);
        let exact: [f64; 3] = std::array::from_fn(|a| up[a] * sea / 2.0);
        let off = (0..3)
            .map(|a| (f64::from(fine[a]) / 256.0 - exact[a]).powi(2))
            .sum::<f64>()
            .sqrt();
        let other = (0..3).any(|a| at[a] != exact[a].round() as i32);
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
            // A lattice point is 100 mm.
            off * 100.0,
            f64::from(u8::from(other)),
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
        "point position (against f64, not rounded)",
    ];
    for (k, name) in names.into_iter().enumerate() {
        let (mean, p99, worst) = mean_p99_worst(rows.iter().map(|r| r[k]).collect());
        println!("| {name} | {mean:.2} | {p99:.2} | {worst:.2} |");
    }
    // The same, for the points that round to today's lattice point and for the others.
    for (label, other) in [
        ("today's lattice point", 0.0),
        ("another lattice point", 1.0),
    ] {
        for (name, k) in [("warp", 1), ("full height", 3)] {
            let values: Vec<f64> = rows
                .iter()
                .filter(|r| r[5] == other)
                .map(|r| r[k])
                .collect();
            if !values.is_empty() {
                let (mean, p99, worst) = mean_p99_worst(values);
                println!("| {name}, {label} | {mean:.2} | {p99:.2} | {worst:.2} |");
            }
        }
    }
    let other = rows.iter().filter(|r| r[5] != 0.0).count();
    println!(
        "Points whose lattice point is not today's: {other} of {}",
        rows.len()
    );
}

/// The difference of the whole-number corner vectors from today's, as a length (today's vectors
/// are at most 1 long).
fn corners_against_today(map: &WorldMap, ridges: &Ridges, corners: &[[u32; 2]], threads: usize) {
    let boxes: Vec<(usize, &[[i32; 4]])> = ridges.boxes.chunks(2).enumerate().collect();
    let parts = machine::par_map(&boxes, 1, threads, |&(n, pair)| {
        let (first, dims) = (pair[0], pair[1]);
        let k = n % 5;
        (0..dims[0] * dims[1] * dims[2])
            .map(|m| {
                let local = [m % dims[0], m / dims[0] % dims[1], m / (dims[0] * dims[1])];
                let corner = std::array::from_fn(|a| (first[a] + local[a]) * RIDGE_CELLS[k]);
                let [w0, w1] = corners[(first[3] + m) as usize];
                let ours = [w0 as u16 as i16, (w0 >> 16) as u16 as i16, w1 as u16 as i16];
                let today = trial::ridged_corner(map, k, corner);
                (0..3)
                    .map(|a| (f64::from(ours[a]) / 16384.0 - today[a]).powi(2))
                    .sum::<f64>()
                    .sqrt()
            })
            .collect::<Vec<_>>()
    });
    let values: Vec<f64> = parts.into_iter().flatten().collect();
    if values.is_empty() {
        return;
    }
    let (mean, p99, worst) = mean_p99_worst(values);
    println!(
        "Ridged corner vectors against today's (length of the difference, of at most 1): mean \
         {mean:.6}, p99 {p99:.6}, worst {worst:.6}"
    );
}

// ---------------------------------------------------------------------------------------------
// The Glaciers' ice: sparse tiles of 32 by 32 texels, each texel a top in the map's elevation
// units (25 cm) as an i16. One buffer: a place (or u32::MAX) for every tile of the map, then the
// tiles that have ice, two texels a word.

const ICE_TILE: u32 = 32;
const BARE: i32 = i16::MIN as i32;
const NO_ICE: i32 = i32::MIN;

struct Ice {
    words: Vec<u32>,
    log2: u32,
}

/// The 4 by 4 texels last read, by face and cell: a cache, so it changes no result.
#[derive(Default)]
struct IceBlock(Option<((usize, i32, i32), [i32; 16])>);

impl Ice {
    fn new(map: &WorldMap, log2: u32) -> Ice {
        let n = (1_u32 << log2) / ICE_TILE;
        let tiles = (6 * n * n) as usize;
        let mut words = vec![u32::MAX; tiles];
        let area = (ICE_TILE * ICE_TILE / 2) as usize;
        for (face, i, j, top) in map.glaciers().texels() {
            let tile = face * (n * n) as usize + (j / ICE_TILE * n + i / ICE_TILE) as usize;
            if words[tile] == u32::MAX {
                words[tile] = ((words.len() - tiles) / area) as u32;
                // Two BARE texels.
                words.resize(words.len() + area, 0x8000_8000);
            }
            let local = (j % ICE_TILE) * ICE_TILE + i % ICE_TILE;
            let at = tiles + words[tile] as usize * area + local as usize / 2;
            let word = &mut words[at];
            let shift = 16 * (local & 1);
            *word = (*word & !(0xffff << shift)) | (u32::from(top as u16) << shift);
        }
        Ice { words, log2 }
    }

    /// Made-up ice along every face's edges, for this trial only: no Glacier of this map need
    /// reach one. Every texel within 3 of an edge has a top from a mix of its place, or (one in
    /// four) none.
    fn on_the_seams(log2: u32) -> Ice {
        let size = 1_u32 << log2;
        let n = size / ICE_TILE;
        let tiles = (6 * n * n) as usize;
        let area = (ICE_TILE * ICE_TILE / 2) as usize;
        let mut words = vec![u32::MAX; tiles];
        for tile in 0..tiles {
            let number = tile as u32 % (n * n);
            let (tj, ti) = (number / n, number % n);
            if [ti, tj].into_iter().all(|t| t != 0 && t != n - 1) {
                continue;
            }
            words[tile] = ((words.len() - tiles) / area) as u32;
            for k in 0..area {
                let texel = |half: u32| {
                    let h = mix_hash((tile * area * 2 + k * 2) as u64 + u64::from(half) + 1);
                    let local = k as u32 * 2 + half;
                    let at = [
                        ti * ICE_TILE + local % ICE_TILE,
                        tj * ICE_TILE + local / ICE_TILE,
                    ];
                    let near = at.into_iter().any(|c| c < 3 || c >= size - 3);
                    if near && h & 3 != 0 {
                        u32::from((h >> 32) as u16 % 4000)
                    } else {
                        0x8000
                    }
                };
                words.push(texel(0) | (texel(1) << 16));
            }
        }
        Ice { words, log2 }
    }

    /// The top at texel `(i, j)` of `face`, or BARE.
    fn inside(&self, face: usize, i: i32, j: i32) -> i32 {
        let n = (1_u32 << self.log2) / ICE_TILE;
        let (i, j) = (i as u32, j as u32);
        let tile = face * (n * n) as usize + (j / ICE_TILE * n + i / ICE_TILE) as usize;
        let at = self.words[tile];
        if at == u32::MAX {
            return BARE;
        }
        let local = (j % ICE_TILE) * ICE_TILE + i % ICE_TILE;
        let area = ICE_TILE * ICE_TILE / 2;
        let word = self.words[(6 * n * n + at * area + local / 2) as usize];
        i32::from((word >> (16 * (local & 1))) as u16 as i16)
    }

    /// The top at texel `(i, j)`, which may be up to two beyond the face's edge: straight on
    /// across it; beyond two edges, the texel of the face's corner.
    fn beyond(&self, face: usize, i: i32, j: i32) -> i32 {
        let size = 1_i32 << self.log2;
        let (ci, cj) = (i.clamp(0, size - 1), j.clamp(0, size - 1));
        if (i != ci) == (j != cj) {
            return self.inside(face, ci, cj);
        }
        let [normal, u, v] = trial::FACE_AXES[face].map(|a| a.map(i32::from));
        // Over the edge along `over`, `d` texels; `kept` of `along` stays.
        let (over, d, along, kept) = if i != ci {
            (u.map(|c| c * (i - ci).signum()), (i - ci).abs(), v, cj)
        } else {
            (v.map(|c| c * (j - cj).signum()), (j - cj).abs(), u, ci)
        };
        // The texel's centre in half texels from the next face's middle.
        let w: [i32; 3] = std::array::from_fn(|a| {
            normal[a] * (size - 2 * d + 1) + along[a] * (2 * kept + 1 - size)
        });
        let axis = (0..3).find(|&a| over[a] != 0).unwrap_or(0);
        let next = 2 * axis + usize::from(over[axis] < 0);
        let [_, u, v] = trial::FACE_AXES[next];
        let index = |axis: [i8; 3]| {
            ((0..3).map(|a| w[a] * i32::from(axis[a])).sum::<i32>() + size - 1) >> 1
        };
        self.inside(next, index(u), index(v))
    }

    /// The 4 by 4 texels about the place `(x, y)` (Q16 texels) of `face`, and the position in
    /// the middle cell.
    fn block(&self, face: usize, x: i32, y: i32) -> ([i32; 16], u32, u32) {
        let (x, y) = (x - 0x8000, y - 0x8000);
        let (i, j) = ((x >> 16) - 1, (y >> 16) - 1);
        let block = std::array::from_fn(|n| self.beyond(face, i + n as i32 % 4, j + n as i32 / 4));
        (block, (x & 0xffff) as u32, (y & 0xffff) as u32)
    }

    /// The top of the ice at the place `(x, y)` of `face` in 1/256 Voxel, or NO_ICE: the
    /// formulas of `Glaciers::sample`.
    fn sample(&self, face: usize, x: i32, y: i32) -> i32 {
        self.sample_in(face, x, y, &mut IceBlock::default())
    }

    /// [`Ice::sample`] with the last block of texels kept in `kept`.
    fn sample_in(&self, face: usize, x: i32, y: i32, kept: &mut IceBlock) -> i32 {
        let cell = (face, (x - 0x8000) >> 16, (y - 0x8000) >> 16);
        let (block, fx, fy) = match kept.0 {
            Some((at, block)) if at == cell => (
                block,
                ((x - 0x8000) & 0xffff) as u32,
                ((y - 0x8000) & 0xffff) as u32,
            ),
            _ => {
                let (block, fx, fy) = self.block(face, x, y);
                kept.0 = Some((cell, block));
                (block, fx, fy)
            }
        };
        let mut fill = 0;
        if block.contains(&BARE) {
            if block == [BARE; 16] {
                return NO_ICE;
            }
            let (across_x, across_y) = (spline_q15(fx), spline_q15(fy));
            let weights: [u32; 16] = std::array::from_fn(|n| {
                if block[n] == BARE {
                    0
                } else {
                    across_x[n % 4] * across_y[n / 4]
                }
            });
            let weight: u32 = weights.iter().sum();
            if weight <= 1 << 29 {
                return NO_ICE;
            }
            // The mean in Q12 units.
            for (&top, w) in block.iter().zip(weights) {
                if w != 0 {
                    let part = mul_shift(top.unsigned_abs(), ratio_q30(w, weight), 18) as i32;
                    fill += if top < 0 { -part } else { part };
                }
            }
        }
        let height = |top: i32| if top == BARE { fill } else { top << 12 };
        let rows =
            std::array::from_fn(|y| curve(std::array::from_fn(|x| height(block[y * 4 + x])), fx));
        // Q12 units of 5 Voxels to 1/256 Voxel.
        let top = curve(rows, fy);
        let size = mul_shift(top.unsigned_abs(), 5, 4) as i32;
        if top < 0 { -size } else { size }
    }
}

/// The weights of the uniform cubic B-spline at `t` (Q16) in Q15.
fn spline_q15(t: u32) -> [u32; 4] {
    let s = 65536 - t;
    let square = |t| mul_shift(t, t, 4);
    let (t2, s2) = (square(t), square(s));
    let (t3, s3) = (mul_shift(t2, t, 16), mul_shift(s2, s, 16));
    let middle = |t3: u32, t2: u32| ((1 << 30) + 3 * t3 - 6 * t2) / 6;
    [s3 / 6, middle(t3, t2), middle(s3, s2), t3 / 6].map(|w| w >> 13)
}

/// The monotone cubic (Fritsch and Butland) from `p[1]` to `p[2]` at `t` (Q16).
fn curve(p: [i32; 4], t: u32) -> i32 {
    let [before, rise, after] = [p[1] - p[0], p[2] - p[1], p[3] - p[2]];
    // The harmonic mean 2 u v / (u + v), where both have one sign.
    let slope = |u: i32, v: i32| {
        if !((u > 0 && v > 0) || (u < 0 && v < 0)) {
            return 0;
        }
        let (a, b) = (u.unsigned_abs(), v.unsigned_abs());
        let size = mul_shift(a.min(b), ratio_q30(a.max(b), a + b), 29) as i32;
        if u < 0 { -size } else { size }
    };
    let (from, to) = (slope(before, rise), slope(rise, after));
    let t = t as i32;
    let third = from + to - 2 * rise;
    let second = 3 * rise - 2 * from - to + signed_mul(third, t, 16);
    let first = from + signed_mul(second, t, 16);
    p[1] + signed_mul(first, t, 16)
}

/// Whether the ice top `ice` covers ground `height` (both 1/256 Voxel), with no water.
fn covers(ice: i32, height: i32) -> bool {
    ice > height && (height >= 0 || ice > 0)
}

/// Tiles for the ice: spread over the ice, over its edges and over ice within 2 texels of a
/// face's edge, at levels 4 and 6 (102 m and 410 m).
fn ice_tiles(map: &WorldMap, ice: &Ice, sea: f64, each: usize) -> Vec<part1::TileKey> {
    let size = map.size() as i32;
    let texels: Vec<(usize, u32, u32, i16)> = map.glaciers().texels().collect();
    let edge: Vec<_> = texels
        .iter()
        .copied()
        .filter(|&(f, i, j, _)| {
            [(-1, 0), (1, 0), (0, -1), (0, 1)]
                .into_iter()
                .any(|(di, dj)| ice.beyond(f, i as i32 + di, j as i32 + dj) == BARE)
        })
        .collect();
    let seam: Vec<_> = texels
        .iter()
        .copied()
        .filter(|&(_, i, j, _)| [i, j].into_iter().any(|c| c < 2 || c as i32 >= size - 2))
        .collect();
    println!(
        "Ice on this map: {} texels, {} of them at the ice's edge, {} within 2 of a face's edge",
        texels.len(),
        edge.len(),
        seam.len()
    );
    let mut keys = Vec::new();
    for set in [&texels, &edge, &seam] {
        for n in 0..each.min(set.len()) {
            let (f, i, j, _) = set[n * set.len() / each.min(set.len())];
            let level = if n % 2 == 0 { 4 } else { 6 };
            keys.push(part1::tile_key_for_direction(
                map.texel_direction(f, i, j),
                level,
                sea,
            ));
        }
    }
    keys
}

/// Points with ice, covered by it, using the B-spline's weights, and reading across a face.
fn ice_counts(texels: &Texels, ice: &Ice, words: &[[i32; WORDS]]) -> [usize; 4] {
    let size = 1 << texels.log2;
    let mut counts = [0; 4];
    for w in words {
        let fine: [i32; 3] = std::array::from_fn(|a| w[15 + a] + w[2 + a]);
        let (face, x, y) = texels.place(fine);
        let (block, _, _) = ice.block(face, x, y);
        let has = w[18] != NO_ICE;
        counts[0] += usize::from(has);
        counts[1] += usize::from(covers(w[18], w[11] + w[23]));
        counts[2] += usize::from(has && block.contains(&BARE));
        let [i, j] = [x, y].map(|c| (c - 0x8000) >> 16);
        counts[3] += usize::from(has && [i, j].into_iter().any(|c| c < 1 || c + 2 >= size));
    }
    counts
}

// ---------------------------------------------------------------------------------------------
// GPU.

/// The buffers that stay for a run of the trial, and the two entry points.
struct Trial {
    gpu: part1::Gpu,
    salts: wgpu::Buffer,
    params: wgpu::Buffer,
    map: wgpu::Buffer,
    ice: wgpu::Buffer,
    beds: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    corners: wgpu::ComputePipeline,
    stages: wgpu::ComputePipeline,
    height: wgpu::ComputePipeline,
    height_beds: wgpu::ComputePipeline,
    range: wgpu::ComputePipeline,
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
    tiles: wgpu::Buffer,
    boxes: wgpu::Buffer,
    cells: wgpu::Buffer,
    corners: wgpu::Buffer,
    corner_groups: u32,
    out: wgpu::Buffer,
    staging: wgpu::Buffer,
    bind: wgpu::BindGroup,
    bytes: u64,
}

impl Trial {
    fn new(adapter: usize, texels: &Texels, ice: &Ice, beds: &[i32], params: &Params) -> Trial {
        let gpu = part1::make_gpu(adapter, false);
        println!(
            "Using adapter: {} ({:?}, {:?}, driver {} / {})",
            gpu.info.name,
            gpu.info.device_type,
            gpu.info.backend,
            gpu.info.driver,
            gpu.info.driver_info
        );
        Trial::on(gpu, texels, ice, beds, params)
    }

    /// The trial's buffers and pipelines on `gpu`'s device: the renderer's for the frame time test.
    fn on(gpu: part1::Gpu, texels: &Texels, ice: &Ice, beds: &[i32], params: &Params) -> Trial {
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
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::bytes_of(params),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let map = storage(device, bytemuck::cast_slice(&texels.words));
        let ice = storage(device, bytemuck::cast_slice(&ice.words));
        let beds = storage(device, bytemuck::cast_slice(beds));
        let entries = [
            part1::uniform_entry(0),
            part1::uniform_entry(1),
            part1::storage_entry(2, true),
            part1::storage_entry(3, true),
            part1::storage_entry(4, false),
            part1::storage_entry(5, true),
            part1::storage_entry(6, false),
            part1::storage_entry(7, true),
            part1::storage_entry(8, true),
            part1::storage_entry(9, true),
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
        let corners = pipeline("ridge_corners");
        let stages = pipeline("stages");
        let height = pipeline("height");
        let height_beds = pipeline("height_beds");
        let range = pipeline("range");
        Trial {
            salts,
            params,
            map,
            ice,
            beds,
            layout,
            corners,
            stages,
            height,
            height_beds,
            range,
            gpu,
        }
    }

    /// Buffers for `points` points of `words` words and `ridges`' sizes; nothing written.
    fn batch(&self, points: usize, ridges: &Ridges, words: usize) -> Batch {
        self.batch_sized(points, ridges, points * words)
    }

    /// Buffers for `points` points and `out` words of output.
    fn batch_sized(&self, points: usize, ridges: &Ridges, out: usize) -> Batch {
        use wgpu::BufferUsages as Use;
        let device = &self.gpu.device;
        let bytes = (out * 4) as u64;
        let input = |size: u64| empty(device, size, Use::STORAGE | Use::COPY_DST);
        let tiles = input((points / POINTS * size_of::<Tile>()) as u64);
        let boxes = input((ridges.boxes.len() * 16) as u64);
        let cells = input((ridges.cells.len().max(whole::HEAD_WORDS) * 4) as u64);
        let corners = empty(
            device,
            (ridges.corners.max(1) * 8) as u64,
            Use::STORAGE | Use::COPY_SRC,
        );
        let out = empty(device, bytes, Use::STORAGE | Use::COPY_SRC);
        let staging = empty(device, bytes, Use::MAP_READ | Use::COPY_DST);
        let buffers = [
            &self.salts,
            &self.params,
            &tiles,
            &self.map,
            &out,
            &boxes,
            &corners,
            &self.ice,
            &self.beds,
            &cells,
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
            tiles,
            boxes,
            cells,
            corners,
            corner_groups: (ridges.corners.max(1) as u32).div_ceil(64),
            out,
            staging,
            bind,
            bytes,
        }
    }

    fn upload(&self, batch: &Batch, tiles: &[Tile], ridges: &Ridges) {
        let queue = &self.gpu.queue;
        queue.write_buffer(&batch.tiles, 0, bytemuck::cast_slice(tiles));
        queue.write_buffer(&batch.boxes, 0, bytemuck::cast_slice(&ridges.boxes));
        queue.write_buffer(&batch.cells, 0, bytemuck::cast_slice(&ridges.cells));
    }

    /// The corner pass, then `pipeline`, which writes `words` words for each point of `tiles`.
    /// Returns the output words and the corner vectors.
    fn run(
        &self,
        pipeline: &wgpu::ComputePipeline,
        words: usize,
        tiles: &[Tile],
        ridges: &Ridges,
    ) -> (Vec<i32>, Vec<[u32; 2]>) {
        let points = tiles.len() * POINTS;
        let batch = self.batch(points, ridges, words);
        self.upload(&batch, tiles, ridges);
        let device = &self.gpu.device;
        let size = batch.corners.size();
        let corners = empty(
            device,
            size,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        for (pipeline, groups) in [
            (&self.corners, batch.corner_groups),
            (pipeline, (points as u32).div_ceil(64)),
        ] {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &batch.bind, &[]);
            pass.dispatch_workgroups(groups, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&batch.out, 0, &batch.staging, 0, batch.bytes);
        encoder.copy_buffer_to_buffer(&batch.corners, 0, &corners, 0, size);
        self.gpu.queue.submit(Some(encoder.finish()));
        let out =
            bytemuck::pod_collect_to_vec(&part1::read_buffer(device, &batch.staging, batch.bytes));
        let mut vectors: Vec<[u32; 2]> =
            bytemuck::pod_collect_to_vec(&part1::read_buffer(device, &corners, size));
        vectors.truncate(ridges.corners);
        (out, vectors)
    }

    /// The corner pass alone, with `params` in place of the trial's own for this run.
    fn run_corners(&self, params: &Params, own: &Params, ridges: &Ridges) -> Vec<[u32; 2]> {
        let batch = self.batch(POINTS, ridges, 1);
        self.upload(&batch, &[], ridges);
        let (device, queue) = (&self.gpu.device, &self.gpu.queue);
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(params));
        let size = batch.corners.size();
        let back = empty(
            device,
            size,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.corners);
            pass.set_bind_group(0, &batch.bind, &[]);
            pass.dispatch_workgroups(batch.corner_groups, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&batch.corners, 0, &back, 0, size);
        queue.submit(Some(encoder.finish()));
        let vectors = bytemuck::pod_collect_to_vec(&part1::read_buffer(device, &back, size));
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(own));
        vectors
    }

    /// Both passes with timestamps, and the heights read back: (corner pass, height pass) in ms.
    fn timed(&self, timer: &Timer, batch: &Batch, points: usize) -> [f64; 2] {
        let device = &self.gpu.device;
        let mut encoder = device.create_command_encoder(&Default::default());
        for (n, (pipeline, groups)) in [
            (&self.corners, batch.corner_groups),
            (&self.height, (points as u32).div_ceil(64)),
        ]
        .into_iter()
        .enumerate()
        {
            let first = 2 * n as u32;
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: None,
                timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                    query_set: &timer.query,
                    beginning_of_pass_write_index: Some(first),
                    end_of_pass_write_index: Some(first + 1),
                }),
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &batch.bind, &[]);
            pass.dispatch_workgroups(groups, 1, 1);
        }
        encoder.resolve_query_set(&timer.query, 0..4, &timer.resolve, 0);
        encoder.copy_buffer_to_buffer(&timer.resolve, 0, &timer.readback, 0, 32);
        encoder.copy_buffer_to_buffer(&batch.out, 0, &batch.staging, 0, batch.bytes);
        self.gpu.queue.submit(Some(encoder.finish()));
        let stamps = part1::read_buffer(device, &timer.readback, 32);
        let _heights = part1::read_buffer(device, &batch.staging, batch.bytes);
        [0, 16].map(|from| part1::timestamp_ms(&stamps[from..from + 16], self.gpu.period_ns))
    }
}

/// Four timestamps: the start and end of each pass.
struct Timer {
    query: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
}

impl Timer {
    fn new(device: &wgpu::Device) -> Timer {
        use wgpu::BufferUsages as Use;
        Timer {
            query: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: None,
                ty: wgpu::QueryType::Timestamp,
                count: 4,
            }),
            resolve: empty(device, 32, Use::QUERY_RESOLVE | Use::COPY_SRC),
            readback: empty(device, 32, Use::MAP_READ | Use::COPY_DST),
        }
    }
}

fn fnv(words: &[i32]) -> u64 {
    words.iter().fold(0xcbf2_9ce4_8422_2325, |h, &w| {
        (h ^ u64::from(w as u32)).wrapping_mul(0x0000_0100_0000_01b3)
    })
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

/// [`tile_today`] with the strata step and the Glaciers' ice at each point. The strata step takes
/// the roughness, which this looks up once more.
fn tile_today_whole(map: &WorldMap, strata: &Strata, sea: f64, key: part1::TileKey) -> f64 {
    let mut caches = Default::default();
    let mut ice = Default::default();
    tile_directions(key, sea)
        .into_iter()
        .map(|up| {
            let point = up.map(|c| c * sea);
            let height = trial::height_today(map, point, &mut caches);
            let rough = trial::fields_unwarped_today(map, up)[1];
            height
                + strata.tables.today(up, rough, height, u32::from(key.level))
                + trial::ice_today(map, point, &mut ice)
        })
        .sum()
}

fn ms(from: std::time::Instant) -> f64 {
    from.elapsed().as_secs_f64() * 1e3
}

fn timings(
    trial_gpu: &Trial,
    map: &WorldMap,
    params: &Params,
    strata: &Strata,
    keys: &[part1::TileKey],
    sea: f64,
    threads: usize,
) {
    let timer = Timer::new(&trial_gpu.gpu.device);
    println!("\n## Times (measured; medians of 5 runs after one warm-up; ms)");
    println!(
        "| tiles | CPU tile records | CPU boxes | CPU strata cells | GPU corner pass | GPU \
         height pass | ask to usable | tiles/s, GPU passes | tiles/s, ask to usable | today, 1 \
         thread | today, {threads} threads | today with strata and ice, {threads} threads |"
    );
    println!("|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|");
    let mut sizes = Vec::new();
    for count in [64, 256, 591] {
        let keys = &keys[..count];
        let records: Vec<Tile> = keys.iter().map(|&k| Tile::new(k)).collect();
        let mut first = ridges(params, &records, threads);
        first.cells = strata.cells(params, &records).words;
        let batch = trial_gpu.batch(count * POINTS, &first, 1);
        let mut runs: [Vec<f64>; 6] = Default::default();
        for run in 0..6 {
            let asked = std::time::Instant::now();
            let records: Vec<Tile> = keys.iter().map(|&k| Tile::new(k)).collect();
            let made_records = ms(asked);
            let mut boxes = ridges(params, &records, threads);
            let made_boxes = ms(asked) - made_records;
            boxes.cells = strata.cells(params, &records).words;
            let made_cells = ms(asked) - made_records - made_boxes;
            trial_gpu.upload(&batch, &records, &boxes);
            let [corner_ms, height_ms] = trial_gpu.timed(&timer, &batch, count * POINTS);
            if run > 0 {
                let values = [
                    made_records,
                    made_boxes,
                    made_cells,
                    corner_ms,
                    height_ms,
                    ms(asked),
                ];
                for (into, value) in runs.iter_mut().zip(values) {
                    into.push(value);
                }
            }
        }
        let [
            records_ms,
            boxes_ms,
            cells_ms,
            corner_ms,
            height_ms,
            usable_ms,
        ] = runs.map(|mut v| part1::median(&mut v));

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
        let mut whole: Vec<f64> = (0..5)
            .map(|_| {
                let started = std::time::Instant::now();
                std::hint::black_box(machine::par_map(keys, 1, threads, |&key| {
                    tile_today_whole(map, strata, sea, key)
                }));
                ms(started)
            })
            .collect();
        let whole = part1::median(&mut whole);
        println!(
            "| {count} | {records_ms:.3} | {boxes_ms:.2} | {cells_ms:.2} | {corner_ms:.2} | \
             {height_ms:.2} | {usable_ms:.1} | {:.0} | {:.0} | {one:.0} | {all:.1} | {whole:.1} |",
            count as f64 / (corner_ms + height_ms) * 1e3,
            count as f64 / usable_ms * 1e3,
        );
        sizes.push((
            count,
            first.corners,
            first.boxes.len() * 16,
            count * size_of::<Tile>(),
        ));
    }
    for (count, made, boxes, records) in sizes {
        println!(
            "{count} tiles: {made} corner vectors made on the GPU, {boxes} bytes of boxes and \
             {records} bytes of tile records sent"
        );
    }
}

/// The twin's strata step against `Strata::step` at the same place, height and roughness.
fn strata_against_today(
    strata: &Strata,
    directions: &[[f64; 3]],
    tiles: &[Tile],
    twin: &[[i32; WORDS]],
    threads: usize,
) {
    let indices: Vec<usize> = (0..directions.len()).collect();
    let rows: Vec<f64> = machine::par_map(&indices, POINTS, threads, |&i| {
        let w = &twin[i];
        let today = strata.tables.today(
            directions[i],
            f64::from(w[6]) / 65_280.0,
            f64::from(w[11]) / 256.0,
            tiles[i / POINTS].level,
        );
        (f64::from(w[23]) / 256.0 - today).abs() * MM
    });
    let (mean, p99, worst) = mean_p99_worst(rows);
    println!("Strata step against today, mm: mean {mean:.3}, p99 {p99:.3}, worst {worst:.2}");
}

// ---------------------------------------------------------------------------------------------
// Main.

/// The value after the option `name`.
fn value<T: std::str::FromStr>(args: &mut impl Iterator<Item = String>, name: &str) -> T {
    args.next()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| panic!("{name} needs a value"))
}

fn main() {
    let mut adapter = 0_usize;
    let mut exact = false;
    let mut proofs_only = false;
    let mut fill_cpu = false;
    let mut frame_time = false;
    let mut twin_time_only = false;
    let mut ice_only = false;
    let mut seconds = 40.0;
    let mut options = frame::Options::default();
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
            "--fill-cpu" => fill_cpu = true,
            "--proofs" => proofs_only = true,
            "--frame" => frame_time = true,
            "--feed" => {
                options.feed = Some(match value::<String>(&mut args, &arg).as_str() {
                    "nodes" => frame::Feed::Nodes,
                    "tiles" => frame::Feed::Tiles,
                    "beds" => frame::Feed::Beds,
                    other => panic!("`{other}` is not a feed"),
                });
            }
            "--twin" => twin_time_only = true,
            "--ice" => ice_only = true,
            "--twin-seconds" => seconds = value(&mut args, &arg),
            "--budget" => options.budget_ms = value(&mut args, &arg),
            "--tiles" => options.tiles = value(&mut args, &arg),
            "--layers" => options.layers = value(&mut args, &arg),
            "--bulk" => options.bulk = value(&mut args, &arg),
            "--seconds" => options.seconds = value(&mut args, &arg),
            "--rounds" => options.rounds = value(&mut args, &arg),
            "--slot-mib" => options.slot_mib = value(&mut args, &arg),
            "--regions" => {
                options.regions = value::<String>(&mut args, &arg)
                    .split(',')
                    .map(|n| n.parse().expect("--regions 4,8,16,32"))
                    .collect();
            }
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
    let params = params(map, texels.log2, sea);
    let ice = Ice::new(map, texels.log2);
    println!("Ice buffer: {} KiB", (ice.words.len() * 4) >> 10);
    let strata = Strata::new(map);
    // The strata step's shift: a point's cell is `fine >> ice[1]`.
    let mut params = params;
    params.ice[1] = strata.tables.cell_shift();
    params.ice[2] = proofs::BLOCK;
    println!(
        "Strata beds: {} bytes for {} Provinces",
        strata.beds.len() * 4,
        strata.beds.len() / whole::BED_WORDS
    );
    if frame_time {
        let made = frame::AdapterFree {
            texels: &texels,
            ice: &ice,
            strata: &strata,
            params: &params,
            planet: &planet,
            threads,
        };
        frame::measure(made, &options);
        return;
    }
    if twin_time_only {
        let places = places(&planet, threads);
        let keys = tiles_around(&places, sea, 591);
        let maker = twin_time::Maker {
            texels: &texels,
            params: &params,
            salts: part1::detail_salts(SEED),
            ice: &ice,
            strata: &strata,
        };
        twin_time::split(&maker, &keys);
        if seconds > 0.0 {
            twin_time::measure(&maker, map, sea, &keys, threads, seconds);
        }
        return;
    }
    if ice_only {
        let keys = ice_tiles(map, &ice, sea, if exact { 32 } else { 64 });
        let records: Vec<Tile> = keys.iter().map(|&k| Tile::new(k)).collect();
        let mut ridged = ridges(&params, &records, threads);
        ridged.cells = strata.cells(&params, &records).words;
        let twin = Twin {
            texels: &texels,
            params: &params,
            salts: part1::detail_salts(SEED),
            corners: twin_corners(&texels, &params, &ridged, threads),
            ice: &ice,
            strata: &strata,
        };
        let words = twin.all(&ridged, &records, threads);
        println!(
            "Output hash of the twin's words: {:016x}",
            fnv(words.as_flattened())
        );
        ice_why::explain(&twin, map, sea, &keys, &words, threads);
        return;
    }
    let mut trial_gpu = Trial::new(adapter, &texels, &ice, &strata.beds, &params);
    let places = places(&planet, threads);
    if fill_cpu {
        fill_beds::exact(
            &trial_gpu, &planet, &strata, &params, &texels, &ice, &places, threads, true,
        );
        return;
    }
    if proofs_only {
        proofs::measure(&trial_gpu, &planet, &strata, &params, &places, threads);
        return;
    }
    let keys = tiles_around(&places, sea, if exact { 40 } else { 591 });
    let records: Vec<Tile> = keys.iter().map(|&k| Tile::new(k)).collect();
    let mut ridged = ridges(&params, &records, threads);
    let cells = strata.cells(&params, &records);
    println!(
        "Strata cell table: {} cells, {} bytes",
        cells.cells,
        cells.words.len() * 4
    );
    ridged.cells = cells.words;

    // ------------------------------------------------------------ GPU against the CPU twin
    let (gpu_words, gpu_corners) = trial_gpu.run(&trial_gpu.stages, WORDS, &records, &ridged);
    let twin = Twin {
        texels: &texels,
        params: &params,
        salts: part1::detail_salts(SEED),
        corners: twin_corners(&texels, &params, &ridged, threads),
        ice: &ice,
        strata: &strata,
    };
    let twin_words = twin.all(&ridged, &records, threads);
    println!(
        "\n## GPU against CPU twin ({} tiles, {} points)",
        keys.len(),
        keys.len() * POINTS
    );
    let mut differences = count_differences(&gpu_words, &twin_words);
    let differ = gpu_corners
        .iter()
        .zip(&twin.corners)
        .filter(|(g, t)| g != t)
        .count();
    let vectors = twin.corners.iter().filter(|v| **v != [0; 2]).count();
    println!(
        "| ridged corner vectors (of {}) | {differ} |",
        ridged.corners
    );
    differences += differ + gpu_corners.len().abs_diff(twin.corners.len());
    let [has, covered, ..] = ice_counts(&texels, &ice, &twin_words);
    println!("Points with ice: {has}; covered by it: {covered}");
    // Tiles on the Glaciers themselves: the set above has few.
    let ice_keys = ice_tiles(map, &ice, sea, if exact { 32 } else { 64 });
    if !ice_keys.is_empty() {
        let records: Vec<Tile> = ice_keys.iter().map(|&k| Tile::new(k)).collect();
        let mut ridged = ridges(&params, &records, threads);
        ridged.cells = strata.cells(&params, &records).words;
        let (gpu, _) = trial_gpu.run(&trial_gpu.stages, WORDS, &records, &ridged);
        let twin = Twin {
            texels: &texels,
            params: &params,
            salts: part1::detail_salts(SEED),
            corners: twin_corners(&texels, &params, &ridged, threads),
            ice: &ice,
            strata: &strata,
        };
        let words = twin.all(&ridged, &records, threads);
        println!(
            "\n## Glacier tiles, GPU against CPU twin ({} tiles, {} points)",
            ice_keys.len(),
            ice_keys.len() * POINTS
        );
        differences += count_differences(&gpu, &words);
        println!("Output hash of the GPU words: {:016x}", fnv(&gpu));
        let [has, covered, mixed, seam] = ice_counts(&texels, &ice, &words);
        println!(
            "Points with ice: {has}; covered by it: {covered}; with ice and bare texels about \
             them: {mixed}; with ice and texels across a face's edge: {seam}"
        );
        ice_why::explain(&twin, map, sea, &ice_keys, &words, threads);
    }

    // Made-up ice along the faces' edges: tiles on the cube's corners and edges' middles.
    let seams = Ice::on_the_seams(texels.log2);
    let keys_on_seams: Vec<part1::TileKey> = (0..27)
        .filter_map(|n| {
            let dir = [n % 3 - 1, n / 3 % 3 - 1, n / 9 - 1];
            let off = dir.iter().filter(|&&d| d != 0).count();
            (off >= 2).then(|| {
                let dir = dir.map(|d| f64::from(d) / (off as f64).sqrt());
                [6, 8].map(|level| part1::tile_key_for_direction(dir, level, sea))
            })
        })
        .flatten()
        .collect();
    let seam_records: Vec<Tile> = keys_on_seams.iter().map(|&k| Tile::new(k)).collect();
    let mut ridged_seams = ridges(&params, &seam_records, threads);
    ridged_seams.cells = strata.cells(&params, &seam_records).words;
    let real = std::mem::replace(
        &mut trial_gpu.ice,
        storage(&trial_gpu.gpu.device, bytemuck::cast_slice(&seams.words)),
    );
    let (seam_gpu, _) = trial_gpu.run(&trial_gpu.stages, WORDS, &seam_records, &ridged_seams);
    trial_gpu.ice = real;
    let seam_twin = Twin {
        texels: &texels,
        params: &params,
        salts: part1::detail_salts(SEED),
        corners: twin_corners(&texels, &params, &ridged_seams, threads),
        ice: &seams,
        strata: &strata,
    };
    let seam_words = seam_twin.all(&ridged_seams, &seam_records, threads);
    println!(
        "\n## Made-up ice on the faces' edges, GPU against CPU twin ({} tiles, {} points)",
        keys_on_seams.len(),
        keys_on_seams.len() * POINTS
    );
    differences += count_differences(&seam_gpu, &seam_words);
    let [has, _, mixed, seam] = ice_counts(&texels, &seams, &seam_words);
    println!(
        "Points with ice: {has}; with ice and bare texels about them: {mixed}; with ice and \
         texels across a face's edge: {seam}"
    );

    // From level 10 up, the ridge corners' warp leaves out its finest octaves.
    let coarse_keys: Vec<part1::TileKey> = places
        .iter()
        .flat_map(|&(_, dir)| [10, 12].map(|level| part1::tile_key_for_direction(dir, level, sea)))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let coarse: Vec<Tile> = coarse_keys.iter().map(|&k| Tile::new(k)).collect();
    let mut ridged_coarse = ridges(&params, &coarse, threads);
    ridged_coarse.cells = strata.cells(&params, &coarse).words;
    let (coarse_gpu, _) = trial_gpu.run(&trial_gpu.stages, WORDS, &coarse, &ridged_coarse);
    let coarse_twin = Twin {
        texels: &texels,
        params: &params,
        salts: part1::detail_salts(SEED),
        corners: twin_corners(&texels, &params, &ridged_coarse, threads),
        ice: &ice,
        strata: &strata,
    };
    let coarse_words = coarse_twin.all(&ridged_coarse, &coarse, threads);
    let unwarped = {
        let mut boxes = ridged_coarse.boxes.clone();
        for dims in boxes.iter_mut().skip(1).step_by(2) {
            dims[3] = 0;
        }
        let level_0 = Ridges {
            boxes,
            cells: Vec::new(),
            corners: ridged_coarse.corners,
        };
        twin_corners(&texels, &params, &level_0, threads)
    };
    println!(
        "\n## Levels 10 and 12, GPU against CPU twin ({} tiles, {} points)",
        coarse.len(),
        coarse.len() * POINTS
    );
    differences += count_differences(&coarse_gpu, &coarse_words);
    println!(
        "Corner vectors that differ from the level 0 warp's: {} of {}",
        coarse_twin
            .corners
            .iter()
            .zip(&unwarped)
            .filter(|(a, b)| a != b)
            .count(),
        unwarped.len()
    );

    // The cube's edges and corners, with every corner at full strength so no slope is hidden.
    let edges = edge_boxes(&params);
    let open = Params {
        limits: [0, 1, -(1 << 29), 1],
        ..params
    };
    let gpu_edges = trial_gpu.run_corners(&open, &params, &edges);
    let twin_edges = twin_corners(&texels, &open, &edges, threads);
    let differ = gpu_edges
        .iter()
        .zip(&twin_edges)
        .filter(|(g, t)| g != t)
        .count();
    println!(
        "| corner vectors at cube edges and corners (of {}) | {differ} |",
        edges.corners
    );
    differences += differ + gpu_edges.len().abs_diff(twin_edges.len());
    let [one, two] = beyond_counts(&texels, &params, &edges);
    println!(
        "Of those: {one} read beyond one face edge, {two} beyond two, {} are not zero",
        twin_edges.iter().filter(|v| **v != [0; 2]).count()
    );
    corners_against_today(
        map,
        &edges,
        &twin_corners(&texels, &params, &edges, threads),
        threads,
    );
    // The pass that is timed: its own entry point, one word for each point.
    let (heights, _) = trial_gpu.run(&trial_gpu.height, 1, &records, &ridged);
    let differ = heights
        .iter()
        .zip(&twin_words)
        .filter(|(g, t)| **g != t[19])
        .count();
    println!("| full height, the timed pass | {differ} |");
    differences += differ;
    // The path `--twin` times makes the same heights.
    let maker = twin_time::Maker {
        texels: &texels,
        params: &params,
        salts: part1::detail_salts(SEED),
        ice: &ice,
        strata: &strata,
    };
    let timed: Vec<i32> = maker.tiles(&keys, threads).concat();
    let differ = heights.iter().zip(&timed).filter(|(a, b)| a != b).count()
        + heights.len().abs_diff(timed.len());
    println!("| heights, the CPU twin's timed path | {differ} |");
    differences += differ;
    let (again, ranges) = trial_gpu.ranges(&records, &ridged, proofs::BLOCK);
    let differ = proofs::differences(&again, &ranges, proofs::BLOCK)
        + again.iter().zip(&heights).filter(|(a, b)| a != b).count();
    println!("| least and greatest height per block | {differ} |");
    differences += differ;
    println!("Output hash of the GPU heights: {:016x}", fnv(&heights));
    println!("Output hash of the GPU words: {:016x}", fnv(&gpu_words));
    println!("Adapter: {}", trial_gpu.gpu.info.name);
    println!("Corner vectors that are not zero: {vectors}");
    for (name, share) in [
        ("ridged layer", 9),
        ("ridged share", 8),
        ("strata strength", 22),
        ("strata step", 23),
    ] {
        let on = twin_words.iter().filter(|w| w[share] != 0).count();
        println!("Points with a {name} above 0: {on}");
    }
    if exact {
        differences += fill_beds::exact(
            &trial_gpu, &planet, &strata, &params, &texels, &ice, &places, threads, false,
        );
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
    against_today(map, sea, &directions, &twin_words, threads);
    strata_against_today(&strata, &directions, &records, &twin_words, threads);
    corners_against_today(map, &ridged, &twin.corners, threads);
    for (name, place) in places.iter().zip(0..) {
        let first = place * POINTS;
        println!(
            "{}: {:.1} m at its first point",
            name.0,
            f64::from(twin_words[first][11]) / 256.0 / 20.0
        );
    }

    // ------------------------------------------------------------ times
    timings(&trial_gpu, map, &params, &strata, &keys, sea, threads);

    // The range pass: ask to usable with and without it, median of 21.
    let mut ridged = ridges(&params, &records, threads);
    let median = |f: &dyn Fn()| {
        let mut ms: Vec<f64> = (0..21)
            .map(|_| {
                let t = std::time::Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        ms.sort_by(f64::total_cmp);
        ms[10]
    };
    ridged.cells = strata.cells(&params, &records).words;
    let plain = median(&|| {
        trial_gpu.run(&trial_gpu.height, 1, &records, &ridged);
    });
    let with = median(&|| {
        trial_gpu.ranges(&records, &ridged, proofs::BLOCK);
    });
    println!(
        "{} tiles, heights alone {plain:.2} ms, with least and greatest {with:.2} ms (buffers made each time)",
        records.len()
    );
}
