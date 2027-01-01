// The fill of plain ground bricks (#562): the twin of `planet_gen::fill`, which is the
// definition. Every number here is a whole number, so both make the same bytes.
//
// One workgroup a brick, one row of 8 Voxels an invocation. It reads the height pass's output
// (the ground word, never the ice) and writes the brick's class; a mixed brick also takes the
// next free place among the mixed ones, 512 Materials of 16 bits.

struct Params {
    bricks: u32,
    // Where the beds' words start in `tables`.
    beds_at: u32,
}

struct Brick {
    // The corner Voxels, `x` fastest: along the face's two axes from `origin`, the altitude, 0.
    corners: array<vec4<i32>, 8>,
    origin: vec2<i32>,
    face: u32,
    level: u32,
    // The least tile the brick reads, and the batch's places of the four tiles from it.
    tile0: vec2<i32>,
    pad: vec2<i32>,
    slots: vec4<u32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> bricks: array<Brick>;
// The height pass's output: (ground, ice) a point, 4096 points a tile.
@group(0) @binding(2) var<storage, read> heights: array<i32>;
// The height pass's status: not 0 where it could not make the tile.
@group(0) @binding(3) var<storage, read> lacking: array<u32>;
// 17 x 17 columns a tile: flags, turf_from, site, dip.
@group(0) @binding(4) var<storage, read> columns: array<vec4<i32>>;
// `fill::rows()`, then the beds' words.
@group(0) @binding(5) var<storage, read> tables: array<i32>;
// Word 0 counts the mixed bricks; a word a brick follows: its class.
@group(0) @binding(6) var<storage, read_write> classes: array<atomic<u32>>;
@group(0) @binding(7) var<storage, read_write> mixed: array<u32>;

const AIR: u32 = 0u;
const MIXED: u32 = 0x80000000u;
const NOT_MADE: u32 = 0x40000000u;

const CELL: i32 = 65536;
const STEP: i32 = 4;
const SIDE: u32 = 17u;
const ROW_WORDS: u32 = 32u;
const LAYERS_MOST: u32 = 6u;
const BED_WORDS: u32 = 14u;
const ROCKY: u32 = 1u;
const COLD: u32 = 2u;
const DEEP_ROCK: u32 = 13u;
const SNOW: u32 = 14u;
// `STRATA_DEPTH_Q`, `SNOW_DEPTH_Q`, `SNOWLINE_Q` (1/256 Voxel), `FRAYED_DEPTH`, `ICE_THICKNESS`
// (Voxels), the Materials `ICE`, `WATER` and `REEF`, and `PATCH_SHIFT` and `REEF_PATCHES` are put
// before this file from the CPU's constants.

// The constants of `strata::whole`.
const Q24: i32 = 16777216;
const JITTER_TWICE: i32 = 39322;
const SOFT_LEAST_Q24: u32 = 5033165u;
const SOFT_SPAN_Q16: u32 = 13107u;

// ---- 64-bit maths on pairs of words (low, high) -------------------------------------------------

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

fn mul64(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let low = mul_wide(a.x, b.x);
    return vec2<u32>(low.x, low.y + a.x * b.y + a.y * b.x);
}

fn add64(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let lo = a.x + b.x;
    return vec2<u32>(lo, a.y + b.y + select(0u, 1u, lo < a.x));
}

fn wide(p: i32) -> vec2<u32> {
    return vec2<u32>(bitcast<u32>(p), select(0u, 0xffffffffu, p < 0));
}

// `(a * b + 2^(s - 1)) >> s`, for 0 < s < 32.
fn mul_shift(a: u32, b: u32, s: u32) -> u32 {
    let r = add64(mul_wide(a, b), vec2<u32>(1u << (s - 1u), 0u));
    return (r.x >> s) | (r.y << (32u - s));
}

// ---- The place of a Voxel among the points ------------------------------------------------------

// `floor(x / 7)`.
fn floor7(x: i32) -> i32 {
    let q = x / 7;
    return q - select(0, 1, x - q * 7 < 0);
}

// `from` moved `t` sevenths of the way to `to`.
fn mix7(a: vec3<i32>, b: vec3<i32>, t: i32) -> vec3<i32> {
    let d = (b - a) * t;
    return a + vec3<i32>(floor7(d.x), floor7(d.y), floor7(d.z));
}

fn corner(brick: u32, i: u32) -> vec3<i32> {
    return bricks[brick].corners[i].xyz;
}

fn voxel_at(brick: u32, local: vec3<i32>) -> vec3<i32> {
    let x0 = mix7(corner(brick, 0u), corner(brick, 1u), local.x);
    let x1 = mix7(corner(brick, 2u), corner(brick, 3u), local.x);
    let x2 = mix7(corner(brick, 4u), corner(brick, 5u), local.x);
    let x3 = mix7(corner(brick, 6u), corner(brick, 7u), local.x);
    return mix7(mix7(x0, x1, local.y), mix7(x2, x3, local.y), local.z);
}

// The blend of four values at `(u, v)`, both in 1/65536.
fn blend4(a: vec4<i32>, u: u32, v: u32) -> i32 {
    let cu = vec2<u32>(65536u - u, 0u);
    let cv = vec2<u32>(65536u - v, 0u);
    let low = add64(mul64(wide(a.x), cu), mul64(wide(a.y), vec2<u32>(u, 0u)));
    let high = add64(mul64(wide(a.z), cu), mul64(wide(a.w), vec2<u32>(u, 0u)));
    let total = add64(mul64(low, cv), mul64(high, vec2<u32>(v, 0u)));
    return bitcast<i32>(total.y);
}

// The batch's place of the tile of point `g`.
fn slot_of(brick: u32, g: vec2<i32>) -> u32 {
    let t = (g >> vec2<u32>(6u)) - bricks[brick].tile0;
    return bricks[brick].slots[u32(t.x + 2 * t.y)];
}

fn height(brick: u32, g: vec2<i32>) -> i32 {
    let within = vec2<u32>(g & vec2<i32>(63));
    return heights[2u * (slot_of(brick, g) * 4096u + within.y * 64u + within.x)];
}

struct Column {
    flags: u32,
    turf_from: i32,
    site: i32,
    dip: i32,
}

fn column(slot: u32, i: u32, j: u32) -> Column {
    let c = columns[slot * SIDE * SIDE + j * SIDE + i];
    return Column(bitcast<u32>(c.x), c.y, c.z, c.w);
}

// ---- The beds' colour bands ---------------------------------------------------------------------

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

// `fixed::mix`.
fn mix_hash(value: vec2<u32>) -> vec2<u32> {
    var z = xor_shift(value, 30u);
    z = mul64(z, vec2<u32>(0x1ce4e5b9u, 0xbf58476du));
    z = xor_shift(z, 27u);
    z = mul64(z, vec2<u32>(0x133111ebu, 0x94d049bbu));
    return xor_shift(z, 31u);
}

fn mix_in(h: vec2<u32>, c: i32) -> vec2<u32> {
    return mix_hash(vec2<u32>(h.x ^ bitcast<u32>(c), h.y));
}

fn draw(key: vec2<u32>, index: i32, which: i32) -> u32 {
    return mix_hash(mix_in(mix_in(key, index), which)).y >> 8u;
}

fn jitter(key: vec2<u32>, index: i32) -> i32 {
    return signed_mul(i32(draw(key, index, 0)) - (Q24 >> 1u), JITTER_TWICE, 16u);
}

// The hard or soft Material of the beds' colour layers of bed `bed` at altitude `alt`, for the
// Biome row at `row`.
fn banded(bed: u32, row: u32, alt: i32) -> u32 {
    let at = params.beds_at + bed * BED_WORDS;
    let key = vec2<u32>(u32(tables[at + 6u]), u32(tables[at + 7u]));
    let t = tables[at + 4u];
    let w = alt << 4u;
    var index = w / t;
    var rest = w - index * t;
    if (rest < 0) {
        index = index - 1;
        rest = rest + t;
    }
    var f = i32(mul_shift(u32(rest), u32(tables[at + 5u]), 16u));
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
    let soft = SOFT_LEAST_Q24 + mul_shift(draw(key, index, 1), SOFT_SPAN_Q16, 16u);
    let u = ratio_q30(u32(f - from_at), u32(to_at - from_at)) >> 6u;
    let half = soft >> 1u;
    let hard = u >= half && u <= u32(Q24) - half;
    let bands = vec2<u32>(u32(tables[at + 11u]), u32(tables[at + 12u]));
    let hash = mix_hash(vec2<u32>(bands.x ^ bitcast<u32>(index), bands.y));
    let pick = mul_wide(mix_hash(hash).y, u32(tables[row + 1u])).y;
    let both = u32(tables[row + 8u + 2u * LAYERS_MOST + pick]);
    return select(both >> 16u, both, hard) & 0xffffu;
}

// ---- One Voxel ----------------------------------------------------------------------------------

// `fill::ice_depth`.
fn ice_depth(level: u32) -> i32 {
    return max(ICE_THICKNESS, 1 << level) * 256;
}

// The Material of the ground `depth` (above 0) under its top, at altitude `alt`.
fn material(col: Column, ground: i32, depth: i32, alt: i32, cut: i32) -> u32 {
    if (depth >= STRATA_DEPTH_Q) {
        return DEEP_ROCK;
    }
    let flags = col.flags >> 16u;
    let rocky = (flags & ROCKY) != 0u;
    var id = col.flags & 255u;
    if (!rocky && depth < cut) {
        id = (col.flags >> 8u) & 255u;
    }
    let row = id * ROW_WORDS;
    let has_bed = col.site >= 0 && tables[row + 1u] > 0;
    let band_alt = alt - col.dip;
    if (rocky && depth < tables[row + 2u]) {
        if (has_bed) {
            return banded(u32(col.site), row, band_alt);
        }
        return u32(tables[row + 3u]) & 0xffffu;
    }
    if ((flags & COLD) != 0u && depth < SNOW_DEPTH_Q && ground >= SNOWLINE_Q) {
        return SNOW;
    }
    // A reef in patches on the shallow floor of a warm sea, in its surface layer.
    if (depth < tables[row + 8u] && ground < 0 && ground > -tables[row + 7u] && (col.flags >> PATCH_SHIFT) < REEF_PATCHES) {
        return REEF;
    }
    if (depth < tables[row + 4u] && ground >= col.turf_from) {
        return u32(tables[row + 5u]) & 0xffffu;
    }
    if (depth >= tables[row + 2u] && has_bed) {
        return banded(u32(col.site), row, band_alt);
    }
    let layers = u32(tables[row]);
    for (var k = 0u; k < layers; k = k + 1u) {
        if (depth < tables[row + 8u + k]) {
            return u32(tables[row + 8u + LAYERS_MOST + k]) & 0xffffu;
        }
    }
    return DEEP_ROCK;
}

fn voxel(brick: u32, local: vec3<i32>) -> u32 {
    let at = voxel_at(brick, local);
    let cell = bricks[brick].origin + (at.xy >> vec2<u32>(16u));
    let u = u32(at.x) & 0xffffu;
    let v = u32(at.y) & 0xffffu;
    let ground = blend4(
        vec4<i32>(
            height(brick, cell),
            height(brick, cell + vec2<i32>(1, 0)),
            height(brick, cell + vec2<i32>(0, 1)),
            height(brick, cell + vec2<i32>(1, 1)),
        ),
        u,
        v,
    );
    let depth = ground - at.z;
    if (depth <= 0 && at.z >= 0) {
        return 0u;
    }
    let slot = slot_of(brick, cell);
    let within = vec2<u32>(cell & vec2<i32>(63));
    let ij = within / u32(STEP);
    let du = (((within.x % u32(STEP)) << 16u) + u) / u32(STEP);
    let dv = (((within.y % u32(STEP)) << 16u) + v) / u32(STEP);
    let c0 = column(slot, ij.x, ij.y);
    let c1 = column(slot, ij.x + 1u, ij.y);
    let c2 = column(slot, ij.x, ij.y + 1u);
    let c3 = column(slot, ij.x + 1u, ij.y + 1u);
    var near = c0;
    if (du >= 32768u) {
        near = c1;
        if (dv >= 32768u) {
            near = c3;
        }
    } else if (dv >= 32768u) {
        near = c2;
    }
    if (near.site >= 0 && c0.site == near.site && c1.site == near.site && c2.site == near.site && c3.site == near.site) {
        near.dip = blend4(vec4<i32>(c0.dip, c1.dip, c2.dip, c3.dip), du, dv);
    }
    let patches = vec4<u32>(c0.flags, c1.flags, c2.flags, c3.flags) >> vec4<u32>(PATCH_SHIFT);
    let patch_here = u32(blend4(vec4<i32>(patches), du, dv));
    near.flags = (near.flags & ((1u << PATCH_SHIFT) - 1u)) | (patch_here << PATCH_SHIFT);
    let level = bricks[brick].level;
    let size = 1 << level;
    // Over the ground and under the sea's level: water, or ice at the top of a sea that freezes.
    if (depth <= 0) {
        let row = (near.flags & 255u) * ROW_WORDS;
        if (tables[row + 6u] != 0 && at.z >= -ice_depth(level)) {
            return ICE;
        }
        return WATER;
    }
    let cut = max(FRAYED_DEPTH, size) * 256;
    // A coarse Voxel with air over it shows the top of the ground within it.
    var shown = depth;
    if (level > 0u && depth <= size * 256) {
        shown = 1;
    }
    return material(near, ground, shown, at.z, cut);
}

// ---- One brick ----------------------------------------------------------------------------------

var<workgroup> highest: atomic<i32>;
// 0: all air, 1: work out the Voxels, 2: a tile is lacking, 3: all water.
var<workgroup> todo: u32;
var<workgroup> words: array<u32, 256>;
// Each row's Material if all 8 are the same, else 0xffffffff.
var<workgroup> rows_of: array<u32, 64>;
// Where the brick's Materials go in `mixed`, or 0xffffffff.
var<workgroup> place: u32;

@compute @workgroup_size(64)
fn fill(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_index) i: u32,
) {
    let brick = group.x;
    // The points the brick's Voxels read: every Voxel is between its corners.
    var low = bricks[brick].corners[0].xyz;
    var high = low;
    for (var c = 1u; c < 8u; c = c + 1u) {
        low = min(low, corner(brick, c));
        high = max(high, corner(brick, c));
    }
    let first = bricks[brick].origin + (low.xy >> vec2<u32>(16u));
    let last = bricks[brick].origin + (high.xy >> vec2<u32>(16u)) + 1;
    let across = last.x - first.x + 1;
    let cells = across * (last.y - first.y + 1);
    var lacks = false;
    let slots = bricks[brick].slots;
    for (var s = 0u; s < 4u; s = s + 1u) {
        lacks = lacks || lacking[slots[s]] != 0u;
    }
    if (i == 0u) {
        atomicStore(&highest, -2147483648);
    }
    workgroupBarrier();
    var most = -2147483648;
    for (var k = i32(i); k < cells; k = k + 64) {
        most = max(most, height(brick, first + vec2<i32>(k % across, k / across)));
    }
    atomicMax(&highest, most);
    workgroupBarrier();
    if (i == 0u) {
        // Where the lowest Voxel is at or over the highest ground it can read: all air over the
        // sea's level, and all water under its ice.
        todo = 1u;
        if (low.z >= atomicLoad(&highest)) {
            if (low.z >= 0) {
                todo = 0u;
            } else if (high.z < -ice_depth(bricks[brick].level)) {
                todo = 3u;
            }
        }
        if (lacks) {
            todo = 2u;
        }
        // A brick of the shell's edges and corners, which nothing asks about (#562 trial).
        if (bricks[brick].pad.x == 2) {
            todo = 0u;
        }
    }
    let what = workgroupUniformLoad(&todo);

    if (what == 1u) {
        var pair = 0u;
        var same = 0u;
        var full = 1u;
        for (var x = 0u; x < 8u; x = x + 1u) {
            let m = voxel(brick, vec3<i32>(i32(x), i32(i & 7u), i32(i >> 3u)));
            if (x == 0u) {
                same = m;
            } else if (m != same) {
                same = 0xffffffffu;
            }
            if (m == 0u) {
                full = 0u;
            }
            if ((x & 1u) == 0u) {
                pair = m;
            } else {
                words[i * 4u + (x >> 1u)] = pair | (m << 16u);
            }
        }
        rows_of[i] = same;
        // Of a brick of the shell, only whether it is solid all through is asked (#562 trial).
        if (bricks[brick].pad.x == 1) {
            rows_of[i] = full;
        }
    }
    workgroupBarrier();
    if (i == 0u) {
        place = 0xffffffffu;
        var class_of = AIR;
        if (what == 2u) {
            class_of = NOT_MADE;
        } else if (what == 3u) {
            // Water is solid, so a brick of the shell is told the same way.
            class_of = select(WATER, 1u, bricks[brick].pad.x == 1);
        } else if (what == 1u && bricks[brick].pad.x == 1) {
            // 1 is solid, 0 is not: no place and no contents (#562 trial).
            class_of = 1u;
            for (var r = 0u; r < 64u; r = r + 1u) {
                class_of = min(class_of, rows_of[r]);
            }
        } else if (what == 1u) {
            class_of = rows_of[0];
            for (var r = 1u; r < 64u; r = r + 1u) {
                if (rows_of[r] != class_of) {
                    class_of = 0xffffffffu;
                }
            }
            if (class_of == 0xffffffffu) {
                // Which place a brick takes depends on the GPU's order; the CPU reads each by
                // its class word, so what comes out does not.
                place = atomicAdd(&classes[0], 1u);
                class_of = MIXED | place;
            }
        }
        atomicStore(&classes[1u + brick], class_of);
    }
    let at = workgroupUniformLoad(&place);
    if (at != 0xffffffffu) {
        for (var w = 0u; w < 4u; w = w + 1u) {
            mixed[at * 256u + i * 4u + w] = words[i * 4u + w];
        }
    }
}
