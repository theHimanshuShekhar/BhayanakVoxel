// Trial #562 part 2b, not for main: the World map lookup in whole numbers.
//
// The same whole-number formulas run on the CPU in `ground_gpu_trial_2b.rs`. No floats.
// The Rust side pastes part 1's detail functions in at the marker below.

struct Salts {
    rows: array<vec4<u32>, 7>,
}

struct Params {
    // x: log2 of the World map size, y: unused.
    head: vec4<u32>,
}

@group(0) @binding(0) var<uniform> salts: Salts;
@group(0) @binding(1) var<uniform> params: Params;
// Each point: lattice point (2 Voxels), then 9 bits each of x, y, z offset in 1/256 point
// (plus 256), then the tile level in 4 bits.
@group(0) @binding(2) var<storage, read> points: array<vec4<i32>>;
// 6 faces of (size + 2)^2 texels: elevation in 1/16 Voxel (high 24 bits), roughness (low 8).
@group(0) @binding(3) var<storage, read> map: array<i32>;
@group(0) @binding(4) var<storage, read_write> out: array<i32>;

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

// sqrt(1 + 3q) - 1 with q and the result in Q30: an integer square root of (2^30 + 3q) * 2^30.
fn unwarp_q30(q: u32) -> u32 {
    let three = mul_wide(q, 3u);
    let n = add64(1u << 30u, 0u, three.x, three.y);
    let want_hi = (n.y << 30u) | (n.x >> 2u);
    let want_lo = n.x << 30u;
    var root = 0u;
    for (var bit = 0u; bit < 32u; bit = bit + 1u) {
        let candidate = root | (0x80000000u >> bit);
        let square = mul_wide(candidate, candidate);
        if (square.y < want_hi || (square.y == want_hi && square.x <= want_lo)) {
            root = candidate;
        }
    }
    return root - (1u << 30u);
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

// (elevation in 1/256 Voxel, roughness in 1/(255 * 256)) at the direction `w`, any length
// below 2^31.
fn lookup(w: vec3<i32>) -> vec2<i32> {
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
    let x = along(w.x * u.x + w.y * u.y + w.z * u.z, depth) - 0x8000;
    let y = along(w.x * v.x + w.y * v.y + w.z * v.z, depth) - 0x8000;
    let tx = u32(x & 0xffff);
    let ty = u32(y & 0xffff);
    let side = (1u << params.head.x) + 2u;
    let index = face * side * side + u32((y >> 16u) + 1) * side + u32((x >> 16u) + 1);
    let w00 = map[index];
    let w10 = map[index + 1u];
    let w01 = map[index + side];
    let w11 = map[index + side + 1u];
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

// STAGES

const WORDS: u32 = 12u;

fn point_of(index: u32) -> array<vec3<i32>, 2> {
    let p = points[index];
    let at = p.xyz;
    let packed = bitcast<u32>(p.w);
    let off = vec3<i32>(
        i32(packed & 511u) - 256,
        i32((packed >> 9u) & 511u) - 256,
        i32((packed >> 18u) & 511u) - 256,
    );
    return array<vec3<i32>, 2>(at, (at << vec3<u32>(8u)) + off);
}

// Every stage's words, for the difference counts.
@compute @workgroup_size(64)
fn stages(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if (index >= arrayLength(&points)) {
        return;
    }
    let p = point_of(index);
    let plain = lookup(p[1]);
    out[index * WORDS] = plain.x;
    out[index * WORDS + 1u] = plain.y;
}
