// Tile heights (#562): the ground, the strata step and the Glaciers' surface at every point of
// a batch of tiles. The twin of `planet_gen::heights` (the definition): the same whole-number
// formulas, so the same bytes. No floats.

struct Params {
    // x: log2 of the World map size. y: 2^50 / sea radius in Voxels. z: the sea radius in 1/256
    // lattice point. w: `fine >> w` is a point's Province cell.
    head: vec4<u32>,
    // The salts of the seven detail octaves, (low, high).
    salts: array<vec4<u32>, 7>,
    // The warp: mix(salt) of octave k of part p at [p * 5 + k], (low, high).
    warp_salts: array<vec4<u32>, 15>,
    // The warp octaves' amplitudes in lattice points, and the ridged octaves' in 1/256 Voxel.
    amplitudes: array<vec4<i32>, 5>,
    // x: 3 size 2^36 / (128 radius), the slope's factor. y: the radius in 1/256 lattice point of
    // the warp. z: that radius in lattice points. w: pages along a face's side.
    corner: vec4<u32>,
    // The ridged strength: (steepness from, over) in Q22, (height from, over) in 1/256 Voxel.
    limits: vec4<i32>,
    // mix(salt) of hash h of octave k at [k * 3 + h], (low, high).
    ridge_salts: array<vec4<u32>, 15>,
    // x, y: the Relief's stretch over and under the sea, Q16. z: ice tiles along a face's side.
    stretch: vec4<i32>,
}

@group(0) @binding(0) var<uniform> params: Params;
// x: tiles in the batch. y: where the cell table starts in `strata`.
@group(0) @binding(1) var<uniform> batch: vec4<u32>;
// First the tiles: the place of a tile's first point along the two face axes (in points of its
// level), then the face and the level. Then, for each tile and ridged octave, (x, y, z of the
// first cell, where its corners start) and (cells along each axis, level).
@group(0) @binding(2) var<storage, read> work: array<vec4<i32>>;
// Pages of 64 by 64 texels of the World map with a texel's border about each face: elevation in
// 1/16 Voxel (high 24 bits), roughness (low 8).
@group(0) @binding(3) var<storage, read> pool: array<i32>;
// Where in `pool` each page of each face is, or 0xffffffff.
@group(0) @binding(4) var<storage, read> page_table: array<u32>;
// Two words a point: the ground and the ice.
@group(0) @binding(5) var<storage, read_write> out: array<i32>;
// A corner vector: x and y in the first word, z in the second, i16 in Q14.
// The first pass writes them, the second reads them.
@group(0) @binding(6) var<storage, read_write> corners: array<vec2<u32>>;
// A place (or 0xffffffff) for every tile of 32 by 32 texels, then the tiles with ice, two i16
// tops a word.
@group(0) @binding(7) var<storage, read> glacier: array<u32>;
// The strata's beds (14 words each), then the batch's cell table: per tile 8 words (first cell,
// cells along each axis, where its list of records starts, 0), the lists, the records (8
// corners of 3 words, a count, the sites).
@group(0) @binding(8) var<storage, read> strata: array<i32>;
// One word a tile: not 0 if the pass lacked something, and its heights are not to be used.
@group(0) @binding(9) var<storage, read_write> status: array<atomic<u32>>;

// Set by a read that finds nothing.
var<private> lacking: bool;

const CELLS: array<i32, 7> = array<i32, 7>(2048, 1024, 512, 256, 128, 64, 32);
const SHIFTS: array<u32, 7> = array<u32, 7>(11u, 10u, 9u, 8u, 7u, 6u, 5u);
const FACTORS: array<i32, 7> = array<i32, 7>(44948, 22474, 11237, 5619, 2809, 1405, 702);

const GRAD: array<vec3<i32>, 16> = array<vec3<i32>, 16>(
    vec3<i32>(1, 1, 0),
    vec3<i32>(-1, 1, 0),
    vec3<i32>(1, -1, 0),
    vec3<i32>(-1, -1, 0),
    vec3<i32>(1, 0, 1),
    vec3<i32>(-1, 0, 1),
    vec3<i32>(1, 0, -1),
    vec3<i32>(-1, 0, -1),
    vec3<i32>(0, 1, 1),
    vec3<i32>(0, -1, 1),
    vec3<i32>(0, 1, -1),
    vec3<i32>(0, -1, -1),
    vec3<i32>(1, 1, 0),
    vec3<i32>(0, -1, 1),
    vec3<i32>(-1, 1, 0),
    vec3<i32>(0, -1, -1),
);

const PRIME_X_LO: u32 = 0x9270c86fu;
const PRIME_X_HI: u32 = 0x5205402bu;
const PRIME_Y_LO: u32 = 0x003817b5u;
const PRIME_Y_HI: u32 = 0x598cd327u;
const PRIME_Z_LO: u32 = 0x9fa0bacbu;
const PRIME_Z_HI: u32 = 0x5bcc226eu;
const HASH_MULTIPLIER_LO: u32 = 0xeec546f5u;
const HASH_MULTIPLIER_HI: u32 = 0x53a3f72du;

// 32x32 -> 64 bit multiply from four 16-bit partial products: (low, high) words.
fn mul_wide(a: u32, b: u32) -> vec2<u32> {
    let a0 = a & 0xffffu;
    let a1 = a >> 16u;
    let b0 = b & 0xffffu;
    let b1 = b >> 16u;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = (p00 >> 16u) + (p01 & 0xffffu) + (p10 & 0xffffu);
    let lo = (p00 & 0xffffu) | (mid << 16u);
    let hi = p11 + (p01 >> 16u) + (p10 >> 16u) + (mid >> 16u);
    return vec2<u32>(lo, hi);
}

fn mul64(a_lo: u32, a_hi: u32, b_lo: u32, b_hi: u32) -> vec2<u32> {
    let lo = a_lo * b_lo;
    let hi = mul_wide(a_lo, b_lo).y + a_lo * b_hi + a_hi * b_lo;
    return vec2<u32>(lo, hi);
}

fn add64(a_lo: u32, a_hi: u32, b_lo: u32, b_hi: u32) -> vec2<u32> {
    let lo = a_lo + b_lo;
    let carry = select(0u, 1u, lo < a_lo);
    return vec2<u32>(lo, a_hi + b_hi + carry);
}

fn sign_extend(p: i32) -> vec2<u32> {
    let lo = bitcast<u32>(p);
    let hi = select(0u, 0xffffffffu, p < 0);
    return vec2<u32>(lo, hi);
}

fn fade_fixed(t: u32) -> u32 {
    let t2 = (t * t + 8192u) >> 14u;
    let t3 = (t2 * t + 8192u) >> 14u;
    let poly = 6u * t2 + 163840u - 15u * t;
    return (t3 * poly + 8192u) >> 14u;
}

fn lerp_fixed(t: i32, a: i32, b: i32) -> i32 {
    return a + (((b - a) * t + 8192) >> 14);
}

fn noise_fixed(seed_lo: u32, seed_hi: u32, at: vec3<i32>, k: u32) -> i32 {
    let cell = CELLS[k];
    let shift = SHIFTS[k];
    let lat_x = at.x >> (shift & 31u);
    let lat_y = at.y >> (shift & 31u);
    let lat_z = at.z >> (shift & 31u);
    let t_shift = (14u - shift) & 31u;
    let t = vec3<u32>(
        u32(at.x & (cell - 1)) << t_shift,
        u32(at.y & (cell - 1)) << t_shift,
        u32(at.z & (cell - 1)) << t_shift,
    );
    let u = vec3<u32>(fade_fixed(t.x), fade_fixed(t.y), fade_fixed(t.z));

    let sx = sign_extend(lat_x);
    let sy = sign_extend(lat_y);
    let sz = sign_extend(lat_z);
    let px = mul64(sx.x, sx.y, PRIME_X_LO, PRIME_X_HI);
    let py = mul64(sy.x, sy.y, PRIME_Y_LO, PRIME_Y_HI);
    let pz = mul64(sz.x, sz.y, PRIME_Z_LO, PRIME_Z_HI);
    let px1 = add64(px.x, px.y, PRIME_X_LO, PRIME_X_HI);
    let py1 = add64(py.x, py.y, PRIME_Y_LO, PRIME_Y_HI);
    let pz1 = add64(pz.x, pz.y, PRIME_Z_LO, PRIME_Z_HI);

    let ti = vec3<i32>(i32(t.x), i32(t.y), i32(t.z));
    var a: array<i32, 8>;
    for (var i = 0u; i < 8u; i = i + 1u) {
        let cx = select(px, px1, (i & 1u) != 0u);
        let cy = select(py, py1, (i & 2u) != 0u);
        let cz = select(pz, pz1, (i & 4u) != 0u);
        let s_lo = seed_lo ^ cx.x ^ cy.x ^ cz.x;
        let s_hi = seed_hi ^ cx.y ^ cy.y ^ cz.y;
        let h = mul64(s_lo, s_hi, HASH_MULTIPLIER_LO, HASH_MULTIPLIER_HI);
        let g = GRAD[(h.y >> 28u) & 15u];
        let dx = ti.x - i32(i & 1u) * 16384;
        let dy = ti.y - i32((i >> 1u) & 1u) * 16384;
        let dz = ti.z - i32((i >> 2u) & 1u) * 16384;
        a[i] = g.x * dx + g.y * dy + g.z * dz;
    }
    let ui = vec3<i32>(i32(u.x), i32(u.y), i32(u.z));
    let x0 = lerp_fixed(ui.x, a[0], a[1]);
    let x1 = lerp_fixed(ui.x, a[2], a[3]);
    let x2 = lerp_fixed(ui.x, a[4], a[5]);
    let x3 = lerp_fixed(ui.x, a[6], a[7]);
    let y0 = lerp_fixed(ui.y, x0, x1);
    let y1 = lerp_fixed(ui.y, x2, x3);
    return lerp_fixed(ui.z, y0, y1);
}

// ---- 32-bit helpers -------------------------------------------------------------------------

// floor((d * t + 0x8000) / 65536), for t <= 65536, without a 64-bit product.
fn scale_q16(d: i32, t: u32) -> i32 {
    let hi = d >> 16u;
    let lo = bitcast<u32>(d) & 0xffffu;
    return hi * i32(t) + i32((lo * t + 0x8000u) >> 16u);
}

fn blend(a: i32, b: i32, t: u32) -> i32 {
    return a + scale_q16(b - a, t);
}

// floor(num * 2^30 / den), for num <= den < 2^31.
fn ratio_q30(num: u32, den: u32) -> u32 {
    var rem = num;
    var q = 0u;
    if (rem >= den) {
        rem = rem - den;
        q = 1u;
    }
    for (var i = 0u; i < 30u; i = i + 1u) {
        rem = rem << 1u;
        q = q << 1u;
        if (rem >= den) {
            rem = rem - den;
            q = q | 1u;
        }
    }
    return q;
}

// floor(sqrt(hi * 2^32 + lo)).
fn isqrt64(n: vec2<u32>) -> u32 {
    var root = 0u;
    for (var bit = 0u; bit < 32u; bit = bit + 1u) {
        let candidate = root | (0x80000000u >> bit);
        let square = mul_wide(candidate, candidate);
        if (square.y < n.y || (square.y == n.y && square.x <= n.x)) {
            root = candidate;
        }
    }
    return root;
}

// sqrt(1 + 3q) - 1 with q and the result in Q30: an integer square root of (2^30 + 3q) * 2^30.
fn unwarp_q30(q: u32) -> u32 {
    let three = mul_wide(q, 3u);
    let n = add64(1u << 30u, 0u, three.x, three.y);
    return isqrt64(vec2<u32>(n.x << 30u, (n.y << 30u) | (n.x >> 2u))) - (1u << 30u);
}

// ---- World map lookup -----------------------------------------------------------------------

const FACE_U: array<vec3<i32>, 6> = array<vec3<i32>, 6>(
    vec3<i32>(0, 0, -1),
    vec3<i32>(0, 0, 1),
    vec3<i32>(1, 0, 0),
    vec3<i32>(1, 0, 0),
    vec3<i32>(1, 0, 0),
    vec3<i32>(-1, 0, 0),
);
const FACE_V: array<vec3<i32>, 6> = array<vec3<i32>, 6>(
    vec3<i32>(0, 1, 0),
    vec3<i32>(0, 1, 0),
    vec3<i32>(0, 0, -1),
    vec3<i32>(0, 0, 1),
    vec3<i32>(0, 1, 0),
    vec3<i32>(0, 1, 0),
);

// The texel position in Q16 along one face axis.
fn along(num: i32, depth: u32) -> i32 {
    let u = unwarp_q30(ratio_q30(u32(abs(num)), depth));
    var s = i32(u);
    if (num < 0) {
        s = -s;
    }
    return i32((bitcast<u32>(s) + (1u << 30u)) >> (15u - params.head.x));
}

// The face of the direction `w` (any length below 2^31) and the position on it in texels, Q16.
struct Place {
    face: u32,
    x: i32,
    y: i32,
}

fn place(w: vec3<i32>) -> Place {
    let a = abs(w);
    var axis = 2u;
    if (a.x >= a.y && a.x >= a.z) {
        axis = 0u;
    } else if (a.y >= a.z) {
        axis = 1u;
    }
    var face = 2u * axis;
    if (w[axis] < 0) {
        face = face + 1u;
    }
    let u = FACE_U[face];
    let v = FACE_V[face];
    let depth = u32(a[axis]);
    return Place(
        face,
        along(w.x * u.x + w.y * u.y + w.z * u.z, depth),
        along(w.x * v.x + w.y * v.y + w.z * v.z, depth),
    );
}

// The word of texel (i, j) of `face`, i and j from -1 to the size.
fn texel(face: u32, i: i32, j: i32) -> i32 {
    let n = params.corner.w;
    let x = u32(i + 1);
    let y = u32(j + 1);
    let page = page_table[face * n * n + (y / 64u) * n + x / 64u];
    if (page == 0xffffffffu) {
        lacking = true;
        return 0;
    }
    return pool[page * 4096u + (y % 64u) * 64u + x % 64u];
}

// (elevation in 1/256 Voxel, roughness in 1/(255 * 256)) at the direction `w`.
fn lookup(w: vec3<i32>) -> vec2<i32> {
    let p = place(w);
    let x = p.x - 0x8000;
    let y = p.y - 0x8000;
    let tx = u32(x & 0xffff);
    let ty = u32(y & 0xffff);
    let i = x >> 16u;
    let j = y >> 16u;
    let w00 = texel(p.face, i, j);
    let w10 = texel(p.face, i + 1, j);
    let w01 = texel(p.face, i, j + 1);
    let w11 = texel(p.face, i + 1, j + 1);
    let elevation = blend(
        blend((w00 >> 8u) << 4u, (w10 >> 8u) << 4u, tx),
        blend((w01 >> 8u) << 4u, (w11 >> 8u) << 4u, tx),
        ty,
    );
    let rough = blend(
        blend((w00 & 255) << 8u, (w10 & 255) << 8u, tx),
        blend((w01 & 255) << 8u, (w11 & 255) << 8u, tx),
        ty,
    );
    return vec2<i32>(elevation, rough);
}

// ---- Point positions --------------------------------------------------------------------------

// (a * b) >> s, rounded, for 0 < s < 32.
fn mul_shift(a: u32, b: u32, s: u32) -> u32 {
    let p = mul_wide(a, b);
    let r = add64(p.x, p.y, 1u << (s - 1u), 0u);
    return (r.x >> s) | (r.y << (32u - s));
}

fn mul_q31(a: u32, b: u32) -> u32 {
    return mul_shift(a, b, 31u);
}

// (sine, cosine) in Q31 of the angle x in Q31 radians, x at most 1: Taylor series.
fn sin_cos(x: u32) -> vec2<u32> {
    let x2 = mul_q31(x, x);
    var s = 5918u - mul_q31(x2, 54u);
    s = 426088u - mul_q31(x2, s);
    s = 17895697u - mul_q31(x2, s);
    s = 357913941u - mul_q31(x2, s);
    s = 0x80000000u - mul_q31(x2, s);
    var c = 53261u - mul_q31(x2, 592u);
    c = 2982616u - mul_q31(x2, c);
    c = 89478485u - mul_q31(x2, c);
    c = 1073741824u - mul_q31(x2, c);
    c = 0x80000000u - mul_q31(x2, c);
    return vec2<u32>(mul_q31(x, s), c);
}

// 1 / sqrt(s) in Q30 for s in Q31 within [0.75, 1]: three Newton steps.
fn inverse_sqrt(s: u32) -> u32 {
    var r = (3u << 29u) - (s >> 2u);
    for (var i = 0u; i < 3u; i = i + 1u) {
        let sr2 = mul_q31(s, mul_shift(r, r, 30u));
        r = mul_q31(r, (3u << 30u) - sr2);
    }
    return r;
}

struct Point {
    at: vec3<i32>,
    fine: vec3<i32>,
    level: u32,
}

fn point_of(index: u32) -> Point {
    let tile = work[index / 4096u];
    let face = u32(tile.z);
    let level = u32(tile.w);
    let step = vec2<i32>(i32(index % 64u), i32((index / 64u) % 64u));
    let n = (tile.xy + step) << vec2<u32>(level);
    // Voxels along the arc times 2^50 / radius, to Q31 radians.
    let a = sin_cos(mul_shift(u32(abs(n.x)), params.head.y, 19u));
    let b = sin_cos(mul_shift(u32(abs(n.y)), params.head.y, 19u));
    // (1, tan a, tan b) times cos a * cos b.
    let v = vec3<u32>(mul_q31(a.y, b.y), mul_q31(a.x, b.y), mul_q31(a.y, b.x));
    var square = vec2<u32>(0u);
    for (var k = 0u; k < 3u; k = k + 1u) {
        let p = mul_wide(v[k], v[k]);
        square = add64(square.x, square.y, p.x, p.y);
    }
    let half = add64(square.x, square.y, 1u << 30u, 0u);
    let r = inverse_sqrt((half.x >> 31u) | (half.y << 1u));
    let negative = vec3<bool>((face & 1u) != 0u, n.x < 0, n.y < 0);
    var fine = vec3<i32>(0);
    for (var k = 0u; k < 3u; k = k + 1u) {
        let size = i32(mul_q31(mul_shift(v[k], r, 30u), params.head.z));
        fine[(face / 2u + k) % 3u] = select(size, -size, negative[k]);
    }
    return Point((fine + vec3<i32>(128)) >> vec3<u32>(8u), fine, level);
}

// ---- Warp -------------------------------------------------------------------------------------

const WARP_CELLS: array<i32, 5> = array<i32, 5>(65536, 16384, 8192, 4096, 1024);
const WARP_SHIFTS: array<u32, 5> = array<u32, 5>(16u, 14u, 13u, 12u, 10u);
const MIX1: vec2<u32> = vec2<u32>(0x1ce4e5b9u, 0xbf58476du);
const MIX2: vec2<u32> = vec2<u32>(0x133111ebu, 0x94d049bbu);

fn xor_shift(z: vec2<u32>, s: u32) -> vec2<u32> {
    return vec2<u32>(z.x ^ ((z.x >> s) | (z.y << (32u - s))), z.y ^ (z.y >> s));
}

// The splitmix64 finalizer of `planet_gen`'s `hash`, on two 32-bit words.
fn mix_hash(value: vec2<u32>) -> vec2<u32> {
    var z = xor_shift(value, 30u);
    z = mul64(z.x, z.y, MIX1.x, MIX1.y);
    z = xor_shift(z, 27u);
    z = mul64(z.x, z.y, MIX2.x, MIX2.y);
    return xor_shift(z, 31u);
}

fn mix_in(h: vec2<u32>, c: i32) -> vec2<u32> {
    return mix_hash(vec2<u32>(h.x ^ bitcast<u32>(c), h.y));
}

// t * t * (3 - 2t) in Q16, for t <= 65536.
fn smooth_q16(t: u32) -> u32 {
    if (t >= 65536u) {
        return 65536u;
    }
    let t2 = (t * t + 0x8000u) >> 16u;
    let p = mul_wide(t2, 196608u - 2u * t);
    let r = add64(p.x, p.y, 0x8000u, 0u);
    return (r.x >> 16u) | (r.y << 16u);
}

// The displacement at lattice point `at` in 1/256 lattice point.
fn warp_offset(at: vec3<i32>, level: u32) -> vec3<i32> {
    var total = vec3<i32>(0);
    for (var k = 0u; k < 5u; k = k + 1u) {
        let cell = WARP_CELLS[k];
        if (cell < (2i << level)) {
            continue;
        }
        let shift = WARP_SHIFTS[k];
        let lattice = at >> vec3<u32>(shift);
        let frac = vec3<u32>(at & vec3<i32>(cell - 1)) << vec3<u32>(16u - shift);
        let fx = smooth_q16(frac.x);
        let fy = smooth_q16(frac.y);
        let fz = smooth_q16(frac.z);
        for (var part = 0u; part < 3u; part = part + 1u) {
            let salt = params.warp_salts[part * 5u + k].xy;
            var v: array<i32, 8>;
            for (var x = 0u; x < 2u; x = x + 1u) {
                let hx = mix_in(salt, lattice.x + i32(x));
                for (var y = 0u; y < 2u; y = y + 1u) {
                    let hy = mix_in(hx, lattice.y + i32(y));
                    for (var z = 0u; z < 2u; z = z + 1u) {
                        // The top 24 bits: a corner value in [0, 1) in Q24.
                        v[x + 2u * y + 4u * z] = i32(mix_in(hy, lattice.z + i32(z)).y >> 8u);
                    }
                }
            }
            let near = blend(blend(v[0], v[1], fx), blend(v[2], v[3], fx), fy);
            let far = blend(blend(v[4], v[5], fx), blend(v[6], v[7], fx), fy);
            let noise = 2 * blend(near, far, fz) - (1 << 24u);
            total[part] = total[part] + params.amplitudes[k].x * ((noise + 32) >> 6u);
        }
    }
    return (total + vec3<i32>(512)) >> vec3<u32>(10u);
}

// ---- Roughness --------------------------------------------------------------------------------

// The octaves' share (Q16) from the elevation (1/256 Voxel) and roughness (1/(255 * 256)), and
// the ridged layer's two shares.
struct Shares {
    detail: u32,
    ridged: u32,
    rough: u32,
}

fn shares(elevation: i32, rough: i32) -> Shares {
    // 0.35 at sea level to 1 at 600 m (12 000 Voxels).
    let calm = u32(clamp(elevation, 0, 3072000)) * 8u / 375u;
    let factor = 22938u + ((42598u * calm) >> 16u);
    let rs = 22938u + ((u32(rough) * 42765u + 0x8000u) >> 16u);
    let detail = (factor * ((rs + 1u) >> 1u) + 0x4000u) >> 15u;
    // None below 150 m, all from 400 m.
    let high = u32(clamp(elevation - 768000, 0, 1280000)) * 32u / 625u;
    return Shares(detail, smooth_q16(high), rs);
}

// ---- Ridged layer -----------------------------------------------------------------------------

const RIDGE_CELLS: array<i32, 5> = array<i32, 5>(4096, 1024, 256, 64, 16);
const RIDGE_SHIFTS: array<u32, 5> = array<u32, 5>(12u, 10u, 8u, 6u, 4u);

fn unpack_vector(w: vec2<u32>) -> vec3<i32> {
    return vec3<i32>(
        bitcast<i32>(w.x << 16u) >> 16u,
        bitcast<i32>(w.x) >> 16u,
        bitcast<i32>(w.y << 16u) >> 16u,
    );
}

// The layer's height in 1/256 Voxel.
fn ridge(at: vec3<i32>, level: u32, tile: u32) -> i32 {
    var total = 0;
    for (var k = 0u; k < 5u; k = k + 1u) {
        let cell = RIDGE_CELLS[k];
        let amplitude = params.amplitudes[k].y;
        if (amplitude == 0 || cell < (2i << level)) {
            continue;
        }
        let shift = RIDGE_SHIFTS[k];
        let first = work[batch.x + (tile * 5u + k) * 2u];
        let dims = work[batch.x + (tile * 5u + k) * 2u + 1u];
        let local = (at >> vec3<u32>(shift)) - first.xyz;
        let base = first.w + local.x + dims.x * (local.y + dims.y * local.z);
        // Q14 fractions.
        let t = (at & vec3<i32>(cell - 1)) << vec3<u32>(14u - shift);
        var a: array<i32, 8>;
        for (var i = 0u; i < 8u; i = i + 1u) {
            let bit = vec3<i32>(vec3<u32>(i & 1u, (i >> 1u) & 1u, i >> 2u));
            let v = unpack_vector(corners[base + bit.x + dims.x * (bit.y + dims.y * bit.z)]);
            let d = t - bit * 16384;
            // Q28 to Q15.
            a[i] = (v.x * d.x + v.y * d.y + v.z * d.z + 4096) >> 13u;
        }
        let u = vec3<i32>(
            i32(fade_fixed(u32(t.x))),
            i32(fade_fixed(u32(t.y))),
            i32(fade_fixed(u32(t.z))),
        );
        let near = lerp_fixed(u.y, lerp_fixed(u.x, a[0], a[1]), lerp_fixed(u.x, a[2], a[3]));
        let far = lerp_fixed(u.y, lerp_fixed(u.x, a[4], a[5]), lerp_fixed(u.x, a[6], a[7]));
        let n = lerp_fixed(u.z, near, far);
        // 1 - 1.5 * | 1.5 |n| - 2/3 |: 1.5 |n| in Q16 is 3 |n| in Q15.
        let fold = abs(3 * abs(n) - 43691);
        let shape = max(0, (131072 - 3 * fold + 1) >> 1u);
        total = total + scale_q16(amplitude, u32(shape));
    }
    return total;
}

// ---- Ridged corner vectors --------------------------------------------------------------------
//
// The first pass. In a face's own frame (normal n, axes u and v) a texel centre is on the cube
// at n + a u + b v, with (a, b) the map's quadratic warp of its coordinates. The slope as a
// vector along the ground is then exactly (-(a p + b q), p, q), where p is the elevation's
// change per unit of `a` along the ground: p = de/di * 3 |cube| size / (4 R (1 + |c_i|)).

// (a * b) >> s, rounded on the size, with the sign of the product, 0 < s < 32.
fn signed_mul(a: i32, b: i32, s: u32) -> i32 {
    let size = i32(mul_shift(u32(abs(a)), u32(abs(b)), s));
    return select(size, -size, (a < 0) != (b < 0));
}

fn signed_ratio(a: i32, den: u32) -> i32 {
    let size = i32(ratio_q30(u32(abs(a)), den));
    return select(size, -size, a < 0);
}

// floor(sqrt(v . v * 4^half)).
fn length_of(v: vec3<i32>, half: u32) -> u32 {
    var square = vec2<u32>(0u);
    for (var k = 0u; k < 3u; k = k + 1u) {
        let p = mul_wide(u32(abs(v[k])), u32(abs(v[k])));
        square = add64(square.x, square.y, p.x, p.y);
    }
    if (half > 0u) {
        let s = 2u * half;
        square = vec2<u32>(square.x << s, (square.y << s) | (square.x >> (32u - s)));
    }
    return isqrt64(square);
}

// The cube coordinate of the centre of texel i in Q30 (beyond the face: past 1).
fn coordinate_q30(i: i32) -> i32 {
    return (2 * i + 1 - (1i << params.head.x)) << (30u - params.head.x);
}

// The map's quadratic warp t (2 + |t|) / 3 in Q30.
fn warp_q30(c: i32) -> i32 {
    let t = u32(abs(c));
    let size = i32(mul_shift(t, 0x80000000u + t, 30u) / 3u);
    return select(size, -size, c < 0);
}

// p or q in Q22 from the elevation difference d in 1/16 Voxel.
fn along_slope(d: i32, c: i32, length: u32) -> i32 {
    let ratio = ratio_q30(length, (1u << 30u) + u32(abs(c)));
    let m = mul_shift(params.corner.x, ratio, 30u);
    let size = i32(min(mul_shift(u32(abs(d)), m, 14u), 1u << 28u));
    return select(size, -size, d < 0);
}

fn face_normal(face: u32) -> vec3<i32> {
    var n = vec3<i32>(0);
    n[face / 2u] = 1 - 2 * i32(face & 1u);
    return n;
}

// The slope at the centre of texel (i, j) inside `face`: a world vector in Q22.
fn slope(face: u32, i: i32, j: i32) -> vec3<i32> {
    let ci = coordinate_q30(i);
    let cj = coordinate_q30(j);
    let a = warp_q30(ci);
    let b = warp_q30(cj);
    let aa = mul_shift(u32(abs(a)), u32(abs(a)), 30u);
    let bb = mul_shift(u32(abs(b)), u32(abs(b)), 30u);
    let l2 = (1u << 30u) + aa + bb;
    let length = isqrt64(vec2<u32>(l2 << 30u, l2 >> 2u));
    let p = along_slope((texel(face, i + 1, j) >> 8u) - (texel(face, i - 1, j) >> 8u), ci, length);
    let q = along_slope((texel(face, i, j + 1) >> 8u) - (texel(face, i, j - 1) >> 8u), cj, length);
    let normal = -(signed_mul(a, p, 30u) + signed_mul(b, q, 30u));
    return face_normal(face) * normal + FACE_U[face] * p + FACE_V[face] * q;
}

// The slope at texel (i, j), which may be one beyond the face's edge: the texel across it, and
// at a cube corner the mean of the three around it.
fn slope_beyond(face: u32, i: i32, j: i32) -> vec3<i32> {
    let last = (1i << params.head.x) - 1;
    let ci = clamp(i, 0, last);
    let cj = clamp(j, 0, last);
    let out = vec2<bool>(i != ci, j != cj);
    // Which texels to read: itself, those across one edge each, and the inner one at a corner.
    var sum = vec3<i32>(0);
    var count = 0;
    for (var n = 0u; n < 3u; n = n + 1u) {
        var f = face;
        var at = vec2<i32>(ci, cj);
        if (n < 2u) {
            if (n == 1u && !(out.x && out.y)) {
                continue;
            }
            if (out.x || out.y) {
                var beyond = vec2<i32>(ci, j);
                if (out.x && n == 0u) {
                    beyond = vec2<i32>(i, cj);
                }
                // Where the centre of the texel beyond the edge falls on the cube.
                let w = face_normal(face) * (1i << 30u)
                    + FACE_U[face] * warp_q30(coordinate_q30(beyond.x))
                    + FACE_V[face] * warp_q30(coordinate_q30(beyond.y));
                let p = place(w);
                f = p.face;
                at = clamp(vec2<i32>(p.x >> 16u, p.y >> 16u), vec2<i32>(0), vec2<i32>(last));
            }
        } else if (!(out.x && out.y)) {
            continue;
        }
        sum = sum + slope(f, at.x, at.y);
        count = count + 1;
    }
    return sum / count;
}

struct Grain {
    elevation: i32,
    slope: vec3<i32>,
}

// The elevation (1/256 Voxel) and the slope (Q22) at the direction `w`, bilinear.
fn grain(w: vec3<i32>) -> Grain {
    let p = place(w);
    let x = p.x - 0x8000;
    let y = p.y - 0x8000;
    let tx = u32(x & 0xffff);
    let ty = u32(y & 0xffff);
    var s: array<vec3<i32>, 4>;
    for (var n = 0u; n < 4u; n = n + 1u) {
        s[n] = slope_beyond(p.face, (x >> 16u) + i32(n & 1u), (y >> 16u) + i32(n >> 1u));
    }
    var g = vec3<i32>(0);
    for (var k = 0u; k < 3u; k = k + 1u) {
        g[k] = blend(blend(s[0][k], s[1][k], tx), blend(s[2][k], s[3][k], tx), ty);
    }
    return Grain(lookup(w).x, g);
}

fn smooth_span(x: i32, low: i32, span: i32) -> u32 {
    return smooth_q16(ratio_q30(u32(clamp(x - low, 0, span)), u32(span)) >> 14u);
}

fn corner_hash(k: u32, h: u32, corner: vec3<i32>) -> u32 {
    let salt = params.ridge_salts[k * 3u + h].xy;
    return mix_in(mix_in(mix_in(salt, corner.x), corner.y), corner.z).y;
}

// The ridged corner vector of octave k at the lattice point `corner`, in Q14, packed.
// `level` is the tile's: its warp leaves out the octaves too fine for it.
fn corner_vector(k: u32, corner: vec3<i32>, level: u32) -> vec2<u32> {
    if (all(corner == vec3<i32>(0))) {
        return vec2<u32>(0u);
    }
    // Lengths in 1/1024 lattice point.
    let length = length_of(corner, 10u);
    var up = vec3<i32>(0);
    for (var a = 0u; a < 3u; a = a + 1u) {
        let size = i32(ratio_q30(u32(abs(corner[a])) << 10u, length));
        up[a] = select(size, -size, corner[a] < 0);
    }
    // Warped as a point at sea level.
    var sea = vec3<i32>(0);
    for (var a = 0u; a < 3u; a = a + 1u) {
        sea[a] = signed_mul(up[a], i32(params.corner.z), 30u);
    }
    let moved = warp_offset(sea, level);
    var w = vec3<i32>(0);
    for (var a = 0u; a < 3u; a = a + 1u) {
        w[a] = signed_mul(up[a], i32(params.corner.y), 30u) + moved[a];
    }
    let g = grain(w);
    let steepness = length_of(g.slope, 0u);
    let strength = mul_shift(
        smooth_span(i32(steepness), params.limits.x, params.limits.y),
        smooth_span(g.elevation, params.limits.z, params.limits.w),
        16u,
    );
    if (strength == 0u) {
        return vec2<u32>(0u);
    }
    var uphill = vec3<i32>(0);
    for (var a = 0u; a < 3u; a = a + 1u) {
        uphill[a] = signed_ratio(g.slope[a], steepness);
    }
    // (2 h - 1) * 0.84 in Q30.
    let turn = signed_mul(bitcast<i32>(corner_hash(k, 0u, corner) ^ 0x80000000u), 901943132, 31u);
    var axis = vec3<i32>(0);
    for (var a = 0u; a < 3u; a = a + 1u) {
        let b = (a + 1u) % 3u;
        let c = (a + 2u) % 3u;
        let side = signed_mul(up[b], uphill[c], 30u) - signed_mul(up[c], uphill[b], 30u);
        axis[a] = uphill[a] + signed_mul(turn, side, 30u);
    }
    let long = length_of(axis, 0u);
    // 0.4 + 0.6 h, in Q30, times the strength.
    let factor = 429496730u + mul_wide(corner_hash(k, 1u, corner), 644245094u).y;
    var size = i32(mul_shift(factor, strength, 16u));
    if (corner_hash(k, 2u, corner) < 0x80000000u) {
        size = -size;
    }
    var v = vec3<u32>(0u);
    for (var a = 0u; a < 3u; a = a + 1u) {
        // Q30 times Q30 to Q14.
        let unit = signed_ratio(axis[a], long);
        let product = mul_wide(u32(abs(unit)), u32(abs(size)));
        let q14 = i32((product.y + (1u << 13u)) >> 14u);
        v[a] = bitcast<u32>(select(q14, -q14, (unit < 0) != (size < 0))) & 0xffffu;
    }
    return vec2<u32>(v.x | (v.y << 16u), v.z);
}

// One corner vector a thread: the box of `index` is the last one that starts at or before it.
const BARE: i32 = -32768;

fn no_ice() -> i32 {
    return bitcast<i32>(0x80000000u);
}

// The top at texel (i, j) of `face`, or BARE.
fn ice_inside(face: u32, i: i32, j: i32) -> i32 {
    let n = u32(params.stretch.z);
    let x = u32(i);
    let y = u32(j);
    let at = glacier[face * n * n + (y / 32u) * n + x / 32u];
    if (at == 0xffffffffu) {
        return BARE;
    }
    let local = (y % 32u) * 32u + x % 32u;
    let word = glacier[6u * n * n + at * 512u + local / 2u];
    return bitcast<i32>((word >> (16u * (local & 1u))) << 16u) >> 16u;
}

// The texel one step from (i, j) of `face` towards `side` (-i, +i, -j, +j), over the face's edge
// if need be, as (face, i, j): `world_map::step`.
fn texel_step(at: vec3<i32>, side: u32) -> vec3<i32> {
    let size = 1 << params.head.x;
    let face = u32(at.x);
    let along_i = side < 2u;
    let delta = select(-1, 1, (side & 1u) == 1u);
    let moved = select(at.z, at.y, along_i) + delta;
    if (moved >= 0 && moved < size) {
        if (along_i) {
            return vec3<i32>(at.x, moved, at.z);
        }
        return vec3<i32>(at.x, at.y, moved);
    }
    let kept_index = select(at.y, at.z, along_i);
    var over = FACE_V[face];
    var kept = FACE_U[face];
    if (along_i) {
        over = FACE_U[face];
        kept = FACE_V[face];
    }
    over = over * delta;
    var axis = 2u;
    if (over.x != 0) {
        axis = 0u;
    } else if (over.y != 0) {
        axis = 1u;
    }
    var next = 2u * axis;
    if (over[axis] < 0) {
        next = next + 1u;
    }
    let normal = face_normal(face);
    var out = vec3<i32>(i32(next), 0, 0);
    for (var k = 0u; k < 2u; k = k + 1u) {
        var tangent = FACE_U[next];
        if (k == 1u) {
            tangent = FACE_V[next];
        }
        let d = tangent.x * kept.x + tangent.y * kept.y + tangent.z * kept.z;
        var c = kept_index;
        if (d == 0) {
            let towards = tangent.x * normal.x + tangent.y * normal.y + tangent.z * normal.z;
            c = select(0, size - 1, towards > 0);
        } else if (d < 0) {
            c = size - 1 - kept_index;
        }
        out[k + 1u] = c;
    }
    return out;
}

// The top at texel (i, j), which may be up to two beyond the face's edge: the texel across it, and
// beyond two edges the texel of the face's corner. Across, this is the CPU's `across` step for
// step: beyond the first texel it takes the neighbour farthest from the last one by their numbers,
// which across an edge is not always straight on.
fn ice_beyond(face: u32, i: i32, j: i32) -> i32 {
    let size = 1 << params.head.x;
    let ci = clamp(i, 0, size - 1);
    let cj = clamp(j, 0, size - 1);
    if ((i != ci) == (j != cj)) {
        return ice_inside(face, ci, cj);
    }
    var side = select(0u, 1u, i > ci);
    var over = abs(i - ci);
    if (i == ci) {
        side = select(2u, 3u, j > cj);
        over = abs(j - cj);
    }
    var previous = vec3<i32>(i32(face), ci, cj);
    var at = texel_step(previous, side);
    for (var more = 1; more < over; more = more + 1) {
        var best = vec3<i32>(-1);
        var farthest = -1;
        for (var s = 0u; s < 4u; s = s + 1u) {
            let n = texel_step(at, s);
            if (n.x == at.x && any(n != previous)) {
                let far = abs(n.y - previous.y) + abs(n.z - previous.z);
                if (far >= farthest) {
                    farthest = far;
                    best = n;
                }
            }
        }
        if (farthest < 0) {
            break;
        }
        previous = at;
        at = best;
    }
    return ice_inside(u32(at.x), at.y, at.z);
}

// The weights of the uniform cubic B-spline at t (Q16) in Q15.
fn spline_q15(t: u32) -> vec4<u32> {
    let s = 65536u - t;
    let t2 = mul_shift(t, t, 4u);
    let s2 = mul_shift(s, s, 4u);
    let t3 = mul_shift(t2, t, 16u);
    let s3 = mul_shift(s2, s, 16u);
    return vec4<u32>(
        s3 / 6u,
        ((1u << 30u) + 3u * t3 - 6u * t2) / 6u,
        ((1u << 30u) + 3u * s3 - 6u * s2) / 6u,
        t3 / 6u,
    ) >> vec4<u32>(13u);
}

// The harmonic mean 2 u v / (u + v), where both have one sign.
fn curve_slope(u: i32, v: i32) -> i32 {
    if (!((u > 0 && v > 0) || (u < 0 && v < 0))) {
        return 0;
    }
    let a = u32(abs(u));
    let b = u32(abs(v));
    let size = i32(mul_shift(min(a, b), ratio_q30(max(a, b), a + b), 29u));
    return select(size, -size, u < 0);
}

// The monotone cubic (Fritsch and Butland) from p.y to p.z at t (Q16).
fn curve(p: vec4<i32>, t: i32) -> i32 {
    let before = p.y - p.x;
    let rise = p.z - p.y;
    let after = p.w - p.z;
    let start = curve_slope(before, rise);
    let end = curve_slope(rise, after);
    let third = start + end - 2 * rise;
    let second = 3 * rise - 2 * start - end + signed_mul(third, t, 16u);
    let first = start + signed_mul(second, t, 16u);
    return p.y + signed_mul(first, t, 16u);
}

// The top of the ice at the place p in 1/256 Voxel, or no_ice().
fn ice_sample(p: Place) -> i32 {
    if (params.stretch.z == 0) {
        return no_ice();
    }
    let x = p.x - 0x8000;
    let y = p.y - 0x8000;
    let i = (x >> 16u) - 1;
    let j = (y >> 16u) - 1;
    var block: array<i32, 16>;
    var bare = 0u;
    for (var n = 0u; n < 16u; n = n + 1u) {
        block[n] = ice_beyond(p.face, i + i32(n % 4u), j + i32(n / 4u));
        bare = bare + u32(block[n] == BARE);
    }
    let fx = x & 0xffff;
    let fy = y & 0xffff;
    var fill = 0;
    if (bare > 0u) {
        if (bare == 16u) {
            return no_ice();
        }
        let across_x = spline_q15(u32(fx));
        let across_y = spline_q15(u32(fy));
        var weight = 0u;
        for (var n = 0u; n < 16u; n = n + 1u) {
            if (block[n] != BARE) {
                weight = weight + across_x[n % 4u] * across_y[n / 4u];
            }
        }
        if (weight <= (1u << 29u)) {
            return no_ice();
        }
        // The mean in Q12 units.
        for (var n = 0u; n < 16u; n = n + 1u) {
            let w = across_x[n % 4u] * across_y[n / 4u];
            if (block[n] != BARE && w != 0u) {
                let part = i32(mul_shift(u32(abs(block[n])), ratio_q30(w, weight), 18u));
                fill = fill + select(part, -part, block[n] < 0);
            }
        }
    }
    var rows: vec4<i32>;
    for (var r = 0u; r < 4u; r = r + 1u) {
        var row: vec4<i32>;
        for (var c = 0u; c < 4u; c = c + 1u) {
            let top = block[r * 4u + c];
            row[c] = select(top << 12u, fill, top == BARE);
        }
        rows[r] = curve(row, fx);
    }
    // Q12 units of 5 Voxels to 1/256 Voxel.
    let top = curve(rows, fy);
    let size = i32(mul_shift(u32(abs(top)), 5u, 4u));
    return select(size, -size, top < 0);
}

// The seven detail octaves, in 1/256 Voxel.
fn detail_height(at: vec3<i32>, level: u32) -> i32 {
    let min_cell = 2i << level;
    var sum: i32 = 0;
    for (var k = 0u; k < 7u; k = k + 1u) {
        let cell = CELLS[k];
        if (cell < min_cell) {
            continue;
        }
        let seed = params.salts[k];
        let n = noise_fixed(seed.x, seed.y, at, k);
        let mag = (abs(n) * FACTORS[k] + 512) >> 10;
        var contrib: i32;
        if (k < 3u) {
            contrib = 2 * mag - cell * 256;
        } else if (n < 0) {
            contrib = -mag;
        } else {
            contrib = mag;
        }
        sum = sum + contrib;
    }
    if (sum >= 0) {
        return (sum + 5) / 10;
    }
    return (sum - 5) / 10;
}

struct Step {
    site: i32,
    inside: u32,
    strength: u32,
    shift: i32,
}

struct Pair {
    index: i32,
    u: u32,
    length: u32,
    soft: u32,
}

const Q24: i32 = 16777216;

// The share `u` of a pair moved, less `u` itself, both Q24.
fn remap_move(u: u32, soft: u32) -> i32 {
    let half = soft >> 1u;
    let p1 = half + mul_shift(u32(Q24) - soft, 456340275u, 30u);
    let p2 = u32(Q24) - p1;
    let slope = ratio_q30(half, p1);
    if (u < p1) {
        return -i32(u - mul_shift(u, slope, 30u));
    }
    if (u > p2) {
        let v = u32(Q24) - u;
        return i32(v - mul_shift(v, slope, 30u));
    }
    return i32(half + mul_shift(u - p1, 111848107u, 24u)) - i32(u);
}

// The top 24 bits of the hash of [index, which, 0] under a mixed key.
fn draw(key: vec2<u32>, index: i32, which: i32) -> u32 {
    return mix_in(mix_in(mix_in(key, index), which), 0).y >> 8u;
}

fn jitter(key: vec2<u32>, index: i32) -> i32 {
    return signed_mul(i32(draw(key, index, 0)) - (Q24 >> 1u), 39322, 16u);
}

fn pair_of(key: vec2<u32>, t: i32, inverse: u32, w: i32) -> Pair {
    var index = w / t;
    var rest = w - index * t;
    if (rest < 0) {
        index = index - 1;
        rest = rest + t;
    }
    var f = i32(mul_shift(u32(rest), inverse, 16u));
    var from_at = jitter(key, index);
    var to_at: i32;
    if (f < from_at) {
        index = index - 1;
        f = f + Q24;
        to_at = Q24 + from_at;
        from_at = jitter(key, index);
    } else {
        to_at = Q24 + jitter(key, index + 1);
        if (f >= to_at) {
            index = index + 1;
            f = f - Q24;
            from_at = to_at - Q24;
            to_at = Q24 + jitter(key, index + 1);
        }
    }
    let length = u32(to_at - from_at);
    let soft = 5033165u + mul_shift(draw(key, index, 1), 13107u, 16u);
    return Pair(index, ratio_q30(u32(f - from_at), length) >> 6u, length, soft);
}

fn bed_shift(key: vec2<u32>, t: i32, inverse: u32, w: i32) -> i32 {
    let p = pair_of(key, t, inverse, w);
    let in_pairs = signed_mul(remap_move(p.u, p.soft), i32(p.length), 24u);
    return signed_mul(in_pairs, t, 28u);
}

fn size_fade(thickness: u32, level: u32) -> u32 {
    return u32(clamp(i32((thickness << 2u) >> min(level, 31u)) - 65536, 0, 65536));
}

fn less64(a: vec2<u32>, b: vec2<u32>) -> bool {
    return a.y < b.y || (a.y == b.y && a.x < b.x);
}

// The Province of a point in cell `cell` of tile `tile`, and how far inside it is (Q16): the
// lookup part of the step (`whole::place`).
fn place_of(fine: vec3<i32>, tile: u32, cell: vec3<i32>) -> vec2<u32> {
    let head = tile * 8u;
    let shift = params.head.w;
    let at = (cell.z * strata[batch.y + u32(head + 4u)] + cell.y) * strata[batch.y + u32(head + 3u)] + cell.x;
    let record = u32(strata[batch.y + u32(u32(strata[batch.y + u32(head + 6u)] + at))]);
    let count = u32(strata[batch.y + u32(record + 24u)]);
    var site = u32(strata[batch.y + u32(record + 25u)]);
    var inside = 65536u;
    if (count > 1u) {
        var t: vec3<u32>;
        for (var a = 0u; a < 3u; a = a + 1u) {
            let part = bitcast<u32>(fine[a]) & ((1u << shift) - 1u);
            if (shift >= 16u) {
                t[a] = part >> (shift - 16u);
            } else {
                t[a] = part << (16u - shift);
            }
        }
        var q: vec3<i32>;
        for (var k = 0u; k < 3u; k = k + 1u) {
            let c = record + k;
            let x0 = blend(strata[batch.y + u32(c)], strata[batch.y + u32(c + 3u)], t.x);
            let x1 = blend(strata[batch.y + u32(c + 6u)], strata[batch.y + u32(c + 9u)], t.x);
            let x2 = blend(strata[batch.y + u32(c + 12u)], strata[batch.y + u32(c + 15u)], t.x);
            let x3 = blend(strata[batch.y + u32(c + 18u)], strata[batch.y + u32(c + 21u)], t.x);
            q[k] = blend(blend(x0, x1, t.y), blend(x2, x3, t.y), t.z);
        }
        var first = vec2<u32>(0xffffffffu);
        var second = vec2<u32>(0xffffffffu);
        for (var n = 0u; n < count; n = n + 1u) {
            let i = u32(strata[batch.y + u32(record + 25u + n)]);
            var d = vec2<u32>(0u);
            for (var k = 0u; k < 3u; k = k + 1u) {
                let apart = u32(abs(q[k] - strata[i * 14u + 8u + k]));
                let p = mul_wide(apart, apart);
                d = add64(d.x, d.y, p.x, p.y);
            }
            if (less64(d, first)) {
                site = i;
                second = first;
                first = d;
            } else if (less64(d, second)) {
                second = d;
            }
        }
        inside = smooth_q16(min(isqrt64(second) - isqrt64(first), 16384u) * 4u);
    }
    return vec2<u32>(site, inside);
}

fn strata_step(fine: vec3<i32>, height: i32, rough: i32, level: u32, tile: u32) -> Step {
    let none = Step(-1, 0u, 0u, 0);
    let head = tile * 8u;
    let margin = max(height - 10240, 0) >> 1u;
    let over = u32(clamp(rough - 19584, 0, 13056));
    let gentle = smooth_q16(over * 65536u / 13056u);
    if (margin == 0 || gentle == 0u || strata[batch.y + u32(head + 3u)] == 0) {
        return none;
    }
    let shift = params.head.w;
    var cell: vec3<i32>;
    for (var a = 0u; a < 3u; a = a + 1u) {
        cell[a] = (fine[a] >> shift) - strata[batch.y + u32(head + a)];
        if (cell[a] < 0 || cell[a] >= strata[batch.y + u32(head + 3u + a)]) {
            // A point outside its tile's cells: the CPU stops at this, so no byte of it is used.
            lacking = true;
            return Step(-2, 0u, 0u, 0);
        }
    }
    let found = place_of(fine, tile, cell);
    let site = found.x;
    let inside = found.y;
    let bed = site * 14u;
    let thickness = u32(strata[bed + 4u]);
    let strength = mul_shift(
        mul_shift(mul_shift(u32(strata[bed + 3u]), inside, 16u), gentle, 16u),
        size_fade(thickness, level),
        16u,
    );
    var moved = 0;
    if (strength > 0u) {
        var plane = 0;
        for (var k = 0u; k < 3u; k = k + 1u) {
            plane = plane + signed_mul(fine[k], strata[bed + k], 29u);
        }
        let key = vec2<u32>(u32(strata[bed + 6u]), u32(strata[bed + 7u]));
        let step = bed_shift(key, i32(thickness), u32(strata[bed + 5u]), (height - plane) << 4u);
        moved = clamp(signed_mul(step, i32(strength), 16u), -margin, margin);
    }
    return Step(i32(site), inside, strength, moved);
}

// ---- The entry points -------------------------------------------------------------------------

@compute @workgroup_size(64)
fn ridge_corners(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    // The last octave of the batch whose corners start at or before this one.
    var low = 0u;
    var high = batch.x * 5u - 1u;
    while (low < high) {
        let mid = (low + high + 1u) / 2u;
        if (u32(work[batch.x + mid * 2u].w) <= index) {
            low = mid;
        } else {
            high = mid - 1u;
        }
    }
    let first = work[batch.x + low * 2u];
    let dims = work[batch.x + low * 2u + 1u].xyz;
    let level = u32(work[batch.x + low * 2u + 1u].w);
    let n = i32(index) - first.w;
    if (n >= dims.x * dims.y * dims.z) {
        return;
    }
    let local = vec3<i32>(n % dims.x, (n / dims.x) % dims.y, n / (dims.x * dims.y));
    let k = low % 5u;
    let corner = (first.xyz + local) << vec3<u32>(RIDGE_SHIFTS[k]);
    lacking = false;
    corners[index] = corner_vector(k, corner, level);
    if (lacking) {
        atomicStore(&status[low / 5u], 1u);
    }
}

@compute @workgroup_size(64)
fn heights(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if (index >= batch.x * 4096u) {
        return;
    }
    let tile = index / 4096u;
    lacking = false;
    let p = point_of(index);
    let moved = warp_offset(p.at, p.level);
    let here = lookup(p.fine + moved);
    let s = shares(here.x, here.y);
    var ridged = 0;
    if (s.ridged > 0u) {
        ridged = ridge(p.at, p.level, tile);
    }
    let detail = detail_height(p.at, p.level);
    let height = here.x + scale_q16(detail, s.detail)
        + scale_q16(scale_q16(ridged, s.ridged), s.rough);
    let step = strata_step(p.fine, height, here.y, p.level, tile);
    var ice = ice_sample(place(p.fine + moved));
    if (ice != no_ice()) {
        ice = signed_mul(ice, select(params.stretch.x, params.stretch.y, ice < 0), 16u);
    }
    out[index * 2u] = height + step.shift;
    out[index * 2u + 1u] = ice;
    if (lacking) {
        atomicStore(&status[tile], 1u);
    }
}
