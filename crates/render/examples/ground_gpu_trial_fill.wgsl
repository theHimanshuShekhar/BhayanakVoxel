// Trial #562, not for main: fill a level-0 ground brick from tile points, in whole numbers.
//
// This is the core of #561's `brick_from_tiles` for a brick of level 0: the Patch blend, water,
// sea ice, the per-Biome Material by depth and (part 7) the Province beds' colour bands. Caves,
// Formations, Glaciers, canopy tint and river crossings are outside this prototype and stay on the
// CPU in a real version.
//
// Four entry points. `main` and `main_beds` take the ground's height from the CPU's nodes;
// `tiles` and `tiles_beds` take it (and the beds' dip) from the height pass's output buffer.
// The CPU copy of the band rules is `planet_gen::trial::whole` and `part1::fill_voxel_cpu`.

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
    band_count: u32,
    layer_end: array<i32, 6>,
    layer_material: array<i32, 6>,
    // (hard, soft) Materials of each colour band.
    bands: array<vec2<i32>, 8>,
}

@group(0) @binding(0) var<storage, read> bricks: array<Brick>;
@group(0) @binding(1) var<storage, read> nodes: array<Node>;
@group(0) @binding(2) var<storage, read> biomes: array<BiomeRow>;
@group(0) @binding(3) var<storage, read_write> out: array<i32>;
// Per node: the Province site (-1: no bands) and the beds' dip there, 1/256 Voxel.
@group(0) @binding(4) var<storage, read> node_beds: array<vec2<i32>>;
// `whole::BED_WORDS` words a bed.
@group(0) @binding(5) var<storage, read> beds: array<i32>;
// The height pass's output: a height a point, then the ranges, then two bed words a point.
@group(0) @binding(6) var<storage, read> heights: array<i32>;
// Per brick: its patch's first node in Voxels from the tile block's first point (2), the block's
// first tile and its tiles across, packed `first | across << 24`, and where the bed words start.
@group(0) @binding(7) var<storage, read> spots: array<vec4<i32>>;

const CELL: i32 = 65536;
const PATCH_NODES: u32 = 400u;
const NO_WATER: i32 = -2147483648;
const DEEP_ROCK: i32 = 13;
const SNOW: i32 = 14;
const ICE: i32 = 15;
const WATER: i32 = 27;
const REEF: i32 = 66;
const LAYERS: i32 = -2;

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

// The row that gives the Material at `depth`.
fn material_row(node: Node, depth: i32) -> u32 {
    let rocky = ((node.info >> 16u) & FLAG_ROCKY) != 0u;
    if (!rocky && depth < FRAYED_DEPTH_Q) {
        return node.info & 255u;
    }
    return (node.info >> 8u) & 255u;
}

// LAYERS asks the caller for the beds' band, which only a column with `banded` can.
fn node_material(node: Node, depth: i32, banded: bool) -> i32 {
    if (depth >= STRATA_DEPTH_Q) {
        return DEEP_ROCK;
    }
    let flags = node.info >> 16u;
    let rocky = (flags & FLAG_ROCKY) != 0u;
    let row = biomes[material_row(node, depth)];
    let layered = banded && row.band_count > 0u;
    if (((flags & FLAG_BANK) != 0u) && depth < BANK_DEPTH_Q) {
        return row.bank;
    }
    if (rocky && depth < row.subsoil_end) {
        if (layered) {
            return LAYERS;
        }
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
    if (layered && depth >= row.subsoil_end) {
        return LAYERS;
    }
    for (var k = 0u; k < row.layer_count; k = k + 1u) {
        if (depth < row.layer_end[k]) {
            return row.layer_material[k];
        }
    }
    return DEEP_ROCK;
}

// ---- The beds' colour bands (whole numbers, as in the height pass's strata step) ----------------

fn mul_shift(a: u32, b: u32, s: u32) -> u32 {
    let p = mul_wide(a, b);
    let r = add64(p, vec2<u32>(1u << (s - 1u), 0u));
    return (r.x >> s) | (r.y << (32u - s));
}

fn signed_mul(a: i32, b: i32, s: u32) -> i32 {
    let size = i32(mul_shift(u32(abs(a)), u32(abs(b)), s));
    return select(size, -size, (a < 0) != (b < 0));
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

fn xor_shift(z: vec2<u32>, s: u32) -> vec2<u32> {
    return vec2<u32>(z.x ^ ((z.x >> s) | (z.y << (32u - s))), z.y ^ (z.y >> s));
}

// The splitmix64 finalizer of `planet_gen`'s `hash`, on two 32-bit words.
fn mix_hash(value: vec2<u32>) -> vec2<u32> {
    var z = xor_shift(value, 30u);
    z = mul64(z.x, z.y, 0x1ce4e5b9u, 0xbf58476du);
    z = xor_shift(z, 27u);
    z = mul64(z.x, z.y, 0x133111ebu, 0x94d049bbu);
    return xor_shift(z, 31u);
}

fn mix_in(h: vec2<u32>, c: i32) -> vec2<u32> {
    return mix_hash(vec2<u32>(h.x ^ bitcast<u32>(c), h.y));
}

const Q24: i32 = 16777216;

// The top 24 bits of the hash of [index, which, 0] under a mixed key.
fn draw(key: vec2<u32>, index: i32, which: i32) -> u32 {
    return mix_in(mix_in(mix_in(key, index), which), 0).y >> 8u;
}

fn jitter(key: vec2<u32>, index: i32) -> i32 {
    return signed_mul(i32(draw(key, index, 0)) - (Q24 >> 1u), 39322, 16u);
}

struct Layer {
    index: i32,
    hard: bool,
}

// `whole::pair` and `whole::layer`: the pair of layers about `w` (1/4096 Voxel) and whether `w`
// is in its hard layer.
fn layer_at(key: vec2<u32>, t: i32, inverse: u32, w: i32) -> Layer {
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
    let u = ratio_q30(u32(f - from_at), length) >> 6u;
    let half = soft >> 1u;
    return Layer(index, u >= half && u <= u32(Q24) - half);
}

// `hash % count` of the 64-bit hash, for a small count.
fn mod64(h: vec2<u32>, count: u32) -> u32 {
    let turn = (0xffffffffu % count + 1u) % count;
    return ((h.y % count) * turn + h.x % count) % count;
}

// The band of row `id` at height `z` (1/256 Voxel over the sea) in the column with `hit`.
fn band_material(id: u32, hit: vec2<i32>, z: i32) -> i32 {
    let bed = u32(hit.x) * 14u;
    let key = vec2<u32>(u32(beds[bed + 6u]), u32(beds[bed + 7u]));
    let at = layer_at(key, beds[bed + 4u], u32(beds[bed + 5u]), (z - hit.y) << 4u);
    let bands = vec2<u32>(u32(beds[bed + 11u]), u32(beds[bed + 12u]));
    let h = mix_in(mix_in(mix_in(bands, at.index), 0), 0);
    let pick = mod64(h, biomes[id].band_count);
    let pair = biomes[id].bands[pick];
    return select(pair.y, pair.x, at.hard);
}

// ---- One Voxel --------------------------------------------------------------------------------

fn voxel_material(sample: Sample, hit: vec2<i32>, z: i32) -> i32 {
    let depth = sample.height - z;
    if (depth <= 0) {
        if (z >= 0) {
            if (z <= sample.water) {
                return WATER;
            }
            return -1;
        }
        if (z >= -ICE_THICKNESS_Q && (((sample.node.info >> 16u) & FLAG_SEA_ICE) != 0u)) {
            return ICE;
        }
        return WATER;
    }
    return node_material(sample.node, depth, hit.x >= 0);
}

fn with_bands(sample: Sample, hit: vec2<i32>, z: i32) -> i32 {
    let mat = voxel_material(sample, hit, z);
    if (mat != LAYERS) {
        return mat;
    }
    return band_material(material_row(sample.node, sample.height - z), hit, z);
}

fn local_of(voxel: u32) -> vec3<i32> {
    return vec3<i32>(
        i32(voxel & 7u),
        i32((voxel >> 3u) & 7u),
        i32((voxel >> 6u) & 7u),
    );
}

// The index in the patch of the node nearest `at`, and of its three others: see `patch_node`.
fn node_index(base: u32, low: vec2<i32>, size: vec2<i32>, i: i32, j: i32) -> u32 {
    let ci = clamp(i - low.x, 0, size.x - 1);
    let cj = clamp(j - low.y, 0, size.y - 1);
    return base + u32(ci + cj * size.x);
}

// The bed words of the column at `at`: the nearest node's site, with the dip blended over the
// four nodes if they all have that site.
fn blend_hit(h0: vec2<i32>, h1: vec2<i32>, h2: vec2<i32>, h3: vec2<i32>, u: u32, v: u32) -> vec2<i32> {
    var near = h0;
    if (u >= 32768u) {
        near = h1;
        if (v >= 32768u) {
            near = h3;
        }
    } else if (v >= 32768u) {
        near = h2;
    }
    if (near.x >= 0 && h0.x == near.x && h1.x == near.x && h2.x == near.x && h3.x == near.x) {
        near.y = blend4(h0.y, h1.y, h2.y, h3.y, u, v);
    }
    return near;
}

fn node_hit(base: u32, b: Brick, at: vec3<i32>) -> vec2<i32> {
    let i = at.x >> 16;
    let j = at.y >> 16;
    return blend_hit(
        node_beds[node_index(base, b.low, b.size, i, j)],
        node_beds[node_index(base, b.low, b.size, i + 1, j)],
        node_beds[node_index(base, b.low, b.size, i, j + 1)],
        node_beds[node_index(base, b.low, b.size, i + 1, j + 1)],
        u32(at.x & 65535),
        u32(at.y & 65535),
    );
}

// Where the point of the height pass's output is for patch node (i, j) of a brick at `spot`: the
// block's tiles are square, and a node past its edge takes the edge's.
fn point_index(spot: vec4<i32>, b: Brick, i: i32, j: i32) -> u32 {
    let across = spot.z >> 24;
    let last = across * 64 - 1;
    let x = clamp(spot.x + clamp(i - b.low.x, 0, b.size.x - 1), 0, last);
    let y = clamp(spot.y + clamp(j - b.low.y, 0, b.size.y - 1), 0, last);
    let tile = (spot.z & 0xffffff) + (y >> 6) * across + (x >> 6);
    return u32(tile * 4096 + (y & 63) * 64 + (x & 63));
}

struct Corners4 {
    point: array<u32, 4>,
}

fn points_of(spot: vec4<i32>, b: Brick, at: vec3<i32>) -> Corners4 {
    let i = at.x >> 16;
    let j = at.y >> 16;
    return Corners4(array<u32, 4>(
        point_index(spot, b, i, j),
        point_index(spot, b, i + 1, j),
        point_index(spot, b, i, j + 1),
        point_index(spot, b, i + 1, j + 1),
    ));
}

// `patch_sample` with the four heights from the height pass.
fn tile_sample(base: u32, b: Brick, p: Corners4, at: vec3<i32>) -> Sample {
    var sample = patch_sample(base, b.low, b.size, at);
    sample.height = blend4(
        heights[p.point[0]],
        heights[p.point[1]],
        heights[p.point[2]],
        heights[p.point[3]],
        u32(at.x & 65535),
        u32(at.y & 65535),
    );
    return sample;
}

fn tile_hit(spot: vec4<i32>, p: Corners4, at: vec3<i32>) -> vec2<i32> {
    var hit: array<vec2<i32>, 4>;
    for (var k = 0u; k < 4u; k = k + 1u) {
        let word = u32(spot.w) + p.point[k] * 2u;
        hit[k] = vec2<i32>(heights[word], heights[word + 1u]);
    }
    return blend_hit(hit[0], hit[1], hit[2], hit[3], u32(at.x & 65535), u32(at.y & 65535));
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if (index >= arrayLength(&out)) {
        return;
    }
    let brick_index = index >> 9u;
    let b = bricks[brick_index];
    let at = voxel_at(b, local_of(index & 511u));
    let sample = patch_sample(brick_index * PATCH_NODES, b.low, b.size, at);
    out[index] = voxel_material(sample, vec2<i32>(-1, 0), at.z);
}

@compute @workgroup_size(64)
fn main_beds(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if (index >= arrayLength(&out)) {
        return;
    }
    let brick_index = index >> 9u;
    let b = bricks[brick_index];
    let base = brick_index * PATCH_NODES;
    let at = voxel_at(b, local_of(index & 511u));
    let sample = patch_sample(base, b.low, b.size, at);
    out[index] = with_bands(sample, node_hit(base, b, at), at.z);
}

@compute @workgroup_size(64)
fn tiles(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if (index >= arrayLength(&out)) {
        return;
    }
    let brick_index = index >> 9u;
    let b = bricks[brick_index];
    let at = voxel_at(b, local_of(index & 511u));
    let p = points_of(spots[brick_index], b, at);
    let sample = tile_sample(brick_index * PATCH_NODES, b, p, at);
    out[index] = voxel_material(sample, vec2<i32>(-1, 0), at.z);
}

@compute @workgroup_size(64)
fn tiles_beds(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if (index >= arrayLength(&out)) {
        return;
    }
    let brick_index = index >> 9u;
    let b = bricks[brick_index];
    let spot = spots[brick_index];
    let at = voxel_at(b, local_of(index & 511u));
    let p = points_of(spot, b, at);
    let sample = tile_sample(brick_index * PATCH_NODES, b, p, at);
    out[index] = with_bands(sample, tile_hit(spot, p, at), at.z);
}
