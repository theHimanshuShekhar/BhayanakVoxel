// Trial #562, not for main: whole-number detail height of tile points.
//
// The CPU makes the tile point directions and lattice points in f64 (the same f64 tile
// definition as #561), and uploads `at` and `level` for each point. This shader runs the
// fixed-point detail octaves, identical to `fixed_height` in `ground_gpu_trial.rs`.

struct Salts {
    rows: array<vec4<u32>, 7>,
}

// `array<i32, 3>` rather than `vec3<i32>`: vec3 has 16-byte alignment, which would pad this to
// 32 bytes, while the CPU uploads 16 bytes per point.
struct PointIn {
    at: array<i32, 3>,
    level: u32,
}

@group(0) @binding(0) var<uniform> salts: Salts;
@group(0) @binding(1) var<storage, read> points: array<PointIn>;
@group(0) @binding(2) var<storage, read_write> out: array<i32>;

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

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if (index >= arrayLength(&points)) {
        return;
    }
    let p = points[index];
    let at = vec3<i32>(p.at[0], p.at[1], p.at[2]);
    let min_cell = 2i << (p.level & 31u);
    var sum: i32 = 0;
    for (var k = 0u; k < 7u; k = k + 1u) {
        let cell = CELLS[k];
        if (cell < min_cell) {
            continue;
        }
        let seed = salts.rows[k];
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
    // Round from 1/2560 Voxel to the tile point's 1/256 Voxel, ties away from zero.
    if (sum >= 0) {
        out[index] = (sum + 5) / 10;
    } else {
        out[index] = (sum - 5) / 10;
    }
}
