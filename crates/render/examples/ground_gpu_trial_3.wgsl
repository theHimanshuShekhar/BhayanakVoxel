// Trial #562 part 3, not for main: Plant shapes into the 512 Voxels of a brick, in whole numbers.
// Positions, local coordinates and radii are Q3 (1/8 Voxel); tree frames are Q16.
// Every Voxel takes the first shape that holds it, in the order of the trees and their shapes.

struct Tree {
    // xyz: the anchor, Q3. w: how far from the anchor a Voxel can be, Q3.
    anchor: vec4<i32>,
    fx: vec4<i32>,
    fy: vec4<i32>,
    fz: vec4<i32>,
    range: vec4<u32>,
};

struct Prim {
    // x: kind (0 skip, 1 capsule, 2 blob, 3 cone), y: material + 1, z: min radius Q3,
    // w: unused.
    head: vec4<u32>,
    // Capsule: [a.x, a.y, a.z, ra]. Blob: [c.x, c.y, c.z, 0]. Cone: [base.x, base.y, base.z, 0].
    a: vec4<i32>,
    // Capsule: [ab.x, ab.y, ab.z, rb]. Blob: [rx, ry, rz, 0]. Cone: [height, radius, 0, 0].
    b: vec4<i32>,
};

struct Brick {
    // xyz: the point sampled for voxel (0, 0, 0), Q3. w: Voxel width, Q3.
    origin: vec4<i32>,
    // x: first tree index in `brick_trees`, y: tree count.
    range: vec4<u32>,
};

@group(0) @binding(0) var<uniform> counts: vec4<u32>;
@group(0) @binding(1) var<storage, read> trees: array<Tree>;
@group(0) @binding(2) var<storage, read> prims: array<Prim>;
@group(0) @binding(3) var<storage, read> bricks: array<Brick>;
@group(0) @binding(4) var<storage, read> brick_trees: array<u32>;
@group(0) @binding(5) var<storage, read_write> dest: array<u32>;

fn abs_u(x: i32) -> u32 {
    return select(u32(-x), u32(x), x >= 0);
}

fn sq(x: i32) -> u32 {
    let a = abs_u(x);
    return a * a;
}

// a * b as 64 bits: (low, high).
fn mul_wide(a: u32, b: u32) -> vec2<u32> {
    let a0 = a & 65535u;
    let a1 = a >> 16u;
    let b0 = b & 65535u;
    let b1 = b >> 16u;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = (p00 >> 16u) + (p01 & 65535u) + (p10 & 65535u);
    let lo = (p00 & 65535u) | (mid << 16u);
    let hi = p11 + (p01 >> 16u) + (p10 >> 16u) + (mid >> 16u);
    return vec2<u32>(lo, hi);
}

fn add64(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let lo = a.x + b.x;
    let carry = select(0u, 1u, lo < a.x);
    return vec2<u32>(lo, a.y + b.y + carry);
}

fn sub64(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let lo = a.x - b.x;
    let borrow = select(0u, 1u, a.x < b.x);
    return vec2<u32>(lo, a.y - b.y - borrow);
}

fn gt64(a: vec2<u32>, b: vec2<u32>) -> bool {
    return (a.y > b.y) || (a.y == b.y && a.x > b.x);
}

// A 64-bit number times a 32-bit one, low 64 bits.
fn mul64_32(a: vec2<u32>, b: u32) -> vec2<u32> {
    let p0 = mul_wide(a.x, b);
    let p1 = mul_wide(a.y, b);
    return vec2<u32>(p0.x, p0.y + p1.x);
}

fn add128(a: vec4<u32>, b: vec4<u32>) -> vec4<u32> {
    let s0 = a.x + b.x;
    let c0 = select(0u, 1u, s0 < a.x);
    let t1 = a.y + b.y;
    let c1 = select(0u, 1u, t1 < a.y);
    let s1 = t1 + c0;
    let c1b = select(0u, 1u, s1 < t1);
    let carry1 = c1 + c1b;
    let t2 = a.z + b.z;
    let c2 = select(0u, 1u, t2 < a.z);
    let s2 = t2 + carry1;
    let c2b = select(0u, 1u, s2 < t2);
    let carry2 = c2 + c2b;
    let t3 = a.w + b.w;
    let s3 = t3 + carry2;
    return vec4<u32>(s0, s1, s2, s3);
}

// A 64-bit number times a 64-bit one: 128 bits, four 32-bit limbs low first.
fn mul64(a: vec2<u32>, b: vec2<u32>) -> vec4<u32> {
    let p0 = mul_wide(a.x, b.x);
    let p1 = mul_wide(a.x, b.y);
    let p2 = mul_wide(a.y, b.x);
    let p3 = mul_wide(a.y, b.y);
    let low = vec4<u32>(p0.x, p0.y, 0u, 0u);
    let mid1 = vec4<u32>(0u, p1.x, p1.y, 0u);
    let mid2 = vec4<u32>(0u, p2.x, p2.y, 0u);
    let high = vec4<u32>(0u, 0u, p3.x, p3.y);
    return add128(add128(low, mid1), add128(mid2, high));
}

// A 64-bit number times a 32-bit one: 128 bits.
fn mul64_32_wide(a: vec2<u32>, b: u32) -> vec4<u32> {
    let p0 = mul_wide(a.x, b);
    let p1 = mul_wide(a.y, b);
    let l1 = p0.y + p1.x;
    let c1 = select(0u, 1u, l1 < p0.y);
    let l2 = p1.y + c1;
    let c2 = select(0u, 1u, l2 < p1.y);
    return vec4<u32>(p0.x, l1, l2, c2);
}

fn le128(a: vec4<u32>, b: vec4<u32>) -> bool {
    if (a.w != b.w) {
        return a.w < b.w;
    }
    if (a.z != b.z) {
        return a.z < b.z;
    }
    if (a.y != b.y) {
        return a.y < b.y;
    }
    return a.x <= b.x;
}

fn u64_of(v: u32) -> vec2<u32> {
    return vec2<u32>(v, 0u);
}

// One term of the frame change: d * f / 2^16, truncated toward zero in whole numbers.
fn frame_term(d: i32, f: i32) -> i32 {
    let p = abs_u(d) * abs_u(f);
    let mag = i32(p >> 16u);
    let negative = (d < 0) != (f < 0);
    return select(mag, -mag, negative);
}

// The point `d` (from the tree's anchor, Q3) in the tree's local frame (Q3).
fn local_of(d: vec3<i32>, tree: Tree) -> vec3<i32> {
    let lx = frame_term(d.x, tree.fx.x) + frame_term(d.y, tree.fx.y) + frame_term(d.z, tree.fx.z);
    let ly = frame_term(d.x, tree.fy.x) + frame_term(d.y, tree.fy.y) + frame_term(d.z, tree.fy.z);
    let lz = frame_term(d.x, tree.fz.x) + frame_term(d.y, tree.fz.y) + frame_term(d.z, tree.fz.z);
    return vec3<i32>(lx, ly, lz);
}

fn capsule_hit(p: vec3<i32>, prim: Prim) -> bool {
    let a = prim.a.xyz;
    let ab = prim.b.xyz;
    let ra = prim.a.w;
    let rb = prim.b.w;
    let min_r = i32(prim.head.z);
    let d = p - a;
    let dot = d.x * ab.x + d.y * ab.y + d.z * ab.z;
    let len2 = sq(ab.x) + sq(ab.y) + sq(ab.z);
    if (len2 == 0u || dot <= 0) {
        let r = max(ra, min_r);
        let dd = sq(d.x) + sq(d.y) + sq(d.z);
        return dd <= u32(r) * u32(r);
    }
    if (dot >= i32(len2)) {
        let e = d - ab;
        let r = max(rb, min_r);
        let dd = sq(e.x) + sq(e.y) + sq(e.z);
        return dd <= u32(r) * u32(r);
    }
    let len2_v = u64_of(len2);
    let dot_u = u32(dot);
    let ra_len = mul64_32(u64_of(u32(ra)), len2);
    var r_interp = ra_len;
    if (rb >= ra) {
        r_interp = add64(ra_len, mul64_32(u64_of(u32(rb - ra)), dot_u));
    } else {
        r_interp = sub64(ra_len, mul64_32(u64_of(u32(ra - rb)), dot_u));
    }
    let r_min = mul64_32(u64_of(u32(min_r)), len2);
    var r_v = r_interp;
    if (gt64(r_min, r_interp)) {
        r_v = r_min;
    }
    let d2 = sq(d.x) + sq(d.y) + sq(d.z);
    let d2_len = mul64_32(u64_of(d2), len2);
    let dot2 = mul64_32(u64_of(dot_u), dot_u);
    let off = sub64(d2_len, dot2);
    let lhs = mul64_32_wide(off, len2);
    let rhs = mul64(r_v, r_v);
    return le128(lhs, rhs);
}

fn blob_hit(p: vec3<i32>, prim: Prim) -> bool {
    let c = prim.a.xyz;
    let r = prim.b.xyz;
    let d = p - c;
    let dx = abs_u(d.x);
    let dy = abs_u(d.y);
    let dz = abs_u(d.z);
    let rx = u32(max(r.x, 1));
    let ry = u32(max(r.y, 1));
    let rz = u32(max(r.z, 1));
    let tx = mul64_32(u64_of(dx), ry * rz);
    let ty = mul64_32(u64_of(dy), rz * rx);
    let tz = mul64_32(u64_of(dz), rx * ry);
    let sx = mul64(tx, tx);
    let sy = mul64(ty, ty);
    let sz = mul64(tz, tz);
    let sum = add128(add128(sx, sy), sz);
    let rxyz = mul64_32(u64_of(rx * ry), rz);
    let rhs = mul64(rxyz, rxyz);
    return le128(sum, rhs);
}

fn cone_hit(p: vec3<i32>, prim: Prim) -> bool {
    let base = prim.a.xyz;
    let h = prim.b.x;
    let r = prim.b.y;
    let d = p - base;
    if (d.z < 0 || d.z > h) {
        return false;
    }
    let hz = h - d.z;
    let q2 = sq(d.x) + sq(d.y);
    let h2 = u32(h) * u32(h);
    let lhs = mul64_32(u64_of(q2), h2);
    let r2 = u32(r) * u32(r);
    let rhs = mul64_32(u64_of(r2), u32(hz) * u32(hz));
    return !gt64(lhs, rhs);
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let idx = id.x;
    if (idx >= counts.x) {
        return;
    }
    let brick_index = idx / 512u;
    let voxel = idx % 512u;
    let brick = bricks[brick_index];
    let x = i32(voxel & 7u);
    let y = i32((voxel >> 3u) & 7u);
    let z = i32(voxel >> 6u);
    let size = brick.origin.w;
    let p = vec3<i32>(
        brick.origin.x + x * size,
        brick.origin.y + y * size,
        brick.origin.z + z * size,
    );
    var result = 0u;
    let tstart = brick.range.x;
    let tcount = brick.range.y;
    for (var ti = 0u; ti < tcount; ti = ti + 1u) {
        let tree = trees[brick_trees[tstart + ti]];
        let d = p - tree.anchor.xyz;
        let reach = tree.anchor.w;
        let dx = abs_u(d.x);
        let dy = abs_u(d.y);
        let dz = abs_u(d.z);
        if (dx > u32(reach) || dy > u32(reach) || dz > u32(reach)) {
            continue;
        }
        let local = local_of(d, tree);
        let pstart = tree.range.x;
        let pcount = tree.range.y;
        var hit = 0u;
        for (var pi = 0u; pi < pcount; pi = pi + 1u) {
            let prim = prims[pstart + pi];
            let kind = prim.head.x;
            if (kind == 1u) {
                if (capsule_hit(local, prim)) {
                    hit = prim.head.y;
                    break;
                }
            } else if (kind == 2u) {
                if (blob_hit(local, prim)) {
                    hit = prim.head.y;
                    break;
                }
            } else if (kind == 3u) {
                if (cone_hit(local, prim)) {
                    hit = prim.head.y;
                    break;
                }
            }
        }
        if (hit != 0u) {
            result = hit;
            break;
        }
    }
    dest[idx] = result;
}
