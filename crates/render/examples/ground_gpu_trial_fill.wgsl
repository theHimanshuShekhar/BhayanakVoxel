// Trial #562, not for main: fill a level-0 ground brick from tile points, in whole numbers.
//
// This is the core of #561's `brick_from_tiles` for a brick of level 0 with no Province beds'
// layers (site == NO_SITE): the Patch blend, water, sea ice, and the per-Biome Material by depth.
// Caves, Formations, Glaciers, canopy tint and river crossings are outside this prototype and stay
// on the CPU in a real version.

struct Node {
    height: i32,
    water: i32,
    info: u32,
}

struct Brick {
    corners: array<array<i32, 4>, 8>,
    low: vec2<i32>,
    size: vec2<i32>,
}

struct BiomeRow {
    surface_end: i32,
    subsoil_end: i32,
    bank: i32,
    bedrock: i32,
    turf_depth: i32,
    turf_material: i32,
    layer_count: u32,
    pad0: u32,
    layer_end: array<i32, 6>,
    layer_material: array<i32, 6>,
}

@group(0) @binding(0) var<storage, read> bricks: array<Brick>;
@group(0) @binding(1) var<storage, read> nodes: array<Node>;
@group(0) @binding(2) var<storage, read> biomes: array<BiomeRow>;
@group(0) @binding(3) var<storage, read_write> out: array<i32>;

const CELL: i32 = 65536;
const PATCH_NODES: u32 = 400u;
const NO_WATER: i32 = -2147483648;
const DEEP_ROCK: i32 = 13;
const SNOW: i32 = 14;
const ICE: i32 = 15;
const WATER: i32 = 27;
const REEF: i32 = 66;

const BANK_DEPTH_Q: i32 = 2560; // 0.5 m
const SNOW_DEPTH_Q: i32 = 3072; // 0.6 m
const ICE_THICKNESS_Q: i32 = 3072; // 0.6 m
const FRAYED_DEPTH_Q: i32 = 10240; // 2 m, level 0
const STRATA_DEPTH_Q: i32 = 245760; // 48 m

const FLAG_BANK: u32 = 1u;
const FLAG_ROCKY: u32 = 2u;
const FLAG_SNOWY: u32 = 4u;
const FLAG_REEF: u32 = 8u;
const FLAG_TURFED: u32 = 16u;
const FLAG_SEA_ICE: u32 = 32u;

// The same 64-bit helpers as the tile shader: 32-bit pairs, no SHADER_INT64.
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

fn add64(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let lo = a.x + b.x;
    let carry = select(0u, 1u, lo < a.x);
    return vec2<u32>(lo, a.y + b.y + carry);
}

fn sign_extend(p: i32) -> vec2<u32> {
    return vec2<u32>(bitcast<u32>(p), select(0u, 0xffffffffu, p < 0));
}

fn mul_i32_u32(a: i32, b: u32) -> vec2<u32> {
    let sa = sign_extend(a);
    return mul64(sa.x, sa.y, b, 0u);
}

fn mul_u64_u32(a: vec2<u32>, b: u32) -> vec2<u32> {
    return mul64(a.x, a.y, b, 0u);
}

// #561 Patch::sample blend: ((a0*(C-u) + a1*u)*(C-v) + (a2*(C-u) + a3*u)*v) >> 32, in i64.
fn blend4(a0: i32, a1: i32, a2: i32, a3: i32, u: u32, v: u32) -> i32 {
    let cu = 65536u - u;
    let cv = 65536u - v;
    let low = add64(mul_i32_u32(a0, cu), mul_i32_u32(a1, u));
    let high = add64(mul_i32_u32(a2, cu), mul_i32_u32(a3, u));
    let total = add64(mul_u64_u32(low, cv), mul_u64_u32(high, v));
    return bitcast<i32>(total.y);
}

fn div_euclid7(x: i32) -> i32 {
    let q = x / 7;
    let r = x - q * 7;
    if (r < 0) {
        return q - 1;
    }
    return q;
}

fn mix7(a: i32, b: i32, t: i32) -> i32 {
    return a + div_euclid7((b - a) * t);
}

fn interp_axis(b: Brick, axis: u32, local: vec3<i32>) -> i32 {
    let x0 = mix7(b.corners[0][axis], b.corners[1][axis], local.x);
    let x2 = mix7(b.corners[2][axis], b.corners[3][axis], local.x);
    let x4 = mix7(b.corners[4][axis], b.corners[5][axis], local.x);
    let x6 = mix7(b.corners[6][axis], b.corners[7][axis], local.x);
    let y0 = mix7(x0, x2, local.y);
    let y4 = mix7(x4, x6, local.y);
    return mix7(y0, y4, local.z);
}

fn voxel_at(b: Brick, local: vec3<i32>) -> vec3<i32> {
    return vec3<i32>(
        interp_axis(b, 0u, local),
        interp_axis(b, 1u, local),
        interp_axis(b, 2u, local),
    );
}

fn patch_node(base: u32, low: vec2<i32>, size: vec2<i32>, i: i32, j: i32) -> Node {
    let ci = clamp(i - low.x, 0, size.x - 1);
    let cj = clamp(j - low.y, 0, size.y - 1);
    return nodes[base + u32(ci + cj * size.x)];
}

struct Sample {
    height: i32,
    water: i32,
    node: Node,
}

fn patch_sample(base: u32, low: vec2<i32>, size: vec2<i32>, at: vec3<i32>) -> Sample {
    let i = at.x >> 16;
    let j = at.y >> 16;
    let u = u32(at.x & 65535);
    let v = u32(at.y & 65535);
    let n0 = patch_node(base, low, size, i, j);
    let n1 = patch_node(base, low, size, i + 1, j);
    let n2 = patch_node(base, low, size, i, j + 1);
    let n3 = patch_node(base, low, size, i + 1, j + 1);
    let height = blend4(n0.height, n1.height, n2.height, n3.height, u, v);
    var water: i32;
    if (n0.water != NO_WATER && n1.water != NO_WATER && n2.water != NO_WATER && n3.water != NO_WATER) {
        water = blend4(n0.water, n1.water, n2.water, n3.water, u, v);
    } else {
        let east = u >= 32768u;
        let north = v >= 32768u;
        if (east) {
            if (north) {
                water = n3.water;
            } else {
                water = n1.water;
            }
        } else if (north) {
            water = n2.water;
        } else {
            water = n0.water;
        }
    }
    var near = n0;
    let east = u >= 32768u;
    let north = v >= 32768u;
    if (east) {
        if (north) {
            near = n3;
        } else {
            near = n1;
        }
    } else if (north) {
        near = n2;
    }
    return Sample(height, water, near);
}

fn node_material(node: Node, depth: i32) -> i32 {
    if (depth >= STRATA_DEPTH_Q) {
        return DEEP_ROCK;
    }
    let flags = node.info >> 16u;
    let biome = node.info & 255u;
    let own = (node.info >> 8u) & 255u;
    let rocky = (flags & FLAG_ROCKY) != 0u;
    var id = own;
    if (!rocky && depth < FRAYED_DEPTH_Q) {
        id = biome;
    }
    let row = biomes[id];
    if (((flags & FLAG_BANK) != 0u) && depth < BANK_DEPTH_Q) {
        return row.bank;
    }
    if (rocky && depth < row.subsoil_end) {
        return row.bedrock;
    }
    if (((flags & FLAG_SNOWY) != 0u) && depth < SNOW_DEPTH_Q) {
        return SNOW;
    }
    if (((flags & FLAG_REEF) != 0u) && depth < row.surface_end) {
        return REEF;
    }
    if (((flags & FLAG_TURFED) != 0u) && depth < row.turf_depth) {
        return row.turf_material;
    }
    for (var k = 0u; k < row.layer_count; k = k + 1u) {
        if (depth < row.layer_end[k]) {
            return row.layer_material[k];
        }
    }
    return DEEP_ROCK;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if (index >= arrayLength(&out)) {
        return;
    }
    let brick_index = index >> 9u;
    let voxel = index & 511u;
    let local = vec3<i32>(
        i32(voxel & 7u),
        i32((voxel >> 3u) & 7u),
        i32((voxel >> 6u) & 7u),
    );
    let b = bricks[brick_index];
    let at = voxel_at(b, local);
    let sample = patch_sample(brick_index * PATCH_NODES, b.low, b.size, at);
    let depth = sample.height - at.z;
    var mat: i32;
    if (depth <= 0) {
        if (at.z >= 0) {
            if (at.z <= sample.water) {
                mat = WATER;
            } else {
                mat = -1;
            }
        } else if (at.z >= -ICE_THICKNESS_Q && (((sample.node.info >> 16u) & FLAG_SEA_ICE) != 0u)) {
            mat = ICE;
        } else {
            mat = WATER;
        }
    } else {
        mat = node_material(sample.node, depth);
    }
    out[index] = mat;
}
