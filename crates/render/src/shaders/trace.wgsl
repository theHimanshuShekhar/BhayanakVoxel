// trace(ray) -> Hit: the one place that knows how the Planet is stored and walked.
//
// The data layout is documented in scene.rs. reference.rs is a line-for-line CPU copy of this
// file, checked against it by tests: change them together.
//
// Voxel, brick and region coordinates are absolute i32 Planet-frame integers. Floats are only
// ever relative to the ray's `cell`, the integer Voxel the camera is in, so nothing loses
// precision far from the Planet's origin.
//
// The Planet is in levels, finest first: level n has Voxels 2^n times the size of level 0's, and
// lists only the bricks that the LOD bands select for it (see lod.rs), so that each part of space
// is seen at one level only, finer near the camera and coarser far from it. Voxel, brick and
// region coordinates are those of the level being walked; distances along the ray are in Voxels
// of level 0, at every level.

// Most levels there can be, as in scene.rs.
const MAX_LEVELS = 20;

struct Level {
    // The box of regions that the level lists, from the first up to, and not including, the end,
    // as in `Level` in scene.rs: nothing is walked outside it, and there is nothing to walk if
    // the end is not past the first. And the slot count of the level's part of `table` minus
    // one, and its first slot.
    occupied_first: vec3<i32>,
    table_mask: u32,
    occupied_end: vec3<i32>,
    table_base: u32,
    // The regions about the camera that no brick of this level is in: from the first up to, and
    // not including, the end. None if the end is not past the first.
    hole_first: vec3<i32>,
    pad0: u32,
    hole_end: vec3<i32>,
    pad1: u32,
}

struct SceneHeader {
    level_count: u32,
    // The ball that has the whole Planet in it, as `Bound` in scene.rs, with the radius that
    // `Scene::clip_radius` gives (which allows for coarse Voxels that stick out of it): nothing
    // is found outside it. A radius of 0 means there is no ball.
    bound_radius: f32,
    bound_centre: vec3<i32>,
    levels: array<Level, MAX_LEVELS>,
}

@group(0) @binding(0) var<uniform> scene: SceneHeader;
@group(0) @binding(1) var<storage, read> table: array<u32>;
@group(0) @binding(2) var<storage, read> regions: array<u32>;
@group(0) @binding(3) var<storage, read> brick_refs: array<u32>;
// BEGIN BRICK PAGES
// The default: four pages of 2^28 words (1 GiB in bytes), selected by the high bits of a brick's
// word offset (#438). `shaders::paged` replaces this block for the device's page count and page
// size; the text here is what the shader tests validate.
@group(0) @binding(4) var<storage, read> bricks_0: array<u32>;
@group(0) @binding(5) var<storage, read> bricks_1: array<u32>;
@group(0) @binding(6) var<storage, read> bricks_2: array<u32>;
@group(0) @binding(7) var<storage, read> bricks_3: array<u32>;

fn brick_word(at: u32) -> u32 {
    let page = at >> 28u;
    let index = at & 268435455u;
    if page == 0u {
        return bricks_0[index];
    }
    if page == 1u {
        return bricks_1[index];
    }
    if page == 2u {
        return bricks_2[index];
    }
    if page == 3u {
        return bricks_3[index];
    }
    return 0u;
}
// END BRICK PAGES

// The Material table (materials.toml), one record per id: four vec4s each. It lives here because
// the walk's shadow transmittance reads a Material's `transmission` from it (#402); the layout is
// documented in `common.wgsl` and `gpu_materials.rs`. Keep `RECORD_VEC4S` in step with both.
const RECORD_VEC4S = 4u;
@group(1) @binding(4) var<storage, read> materials: array<vec4<f32>>;

const REGION_WORDS = 17u;
const SOLID_FLAG = 0x80000000u;
// A ray crosses at most 3 * 8 - 2 = 22 cells of an 8 x 8 x 8 block.
const BLOCK_STEPS = 24;
const MAX_REGION_STEPS = 4096;
// Stands in for a zero direction component, so that 1 / d is finite.
const TINY = 1e-20;

struct Ray {
    // The Voxel the ray starts in.
    cell: vec3<i32>,
    // Start of the ray relative to the corner of `cell`, normally in 0..1.
    origin: vec3<f32>,
    // Unit length, so that distances are in Voxels.
    dir: vec3<f32>,
}

struct Hit {
    hit: bool,
    // Distance along the ray to the face it entered the Voxel through.
    t: f32,
    // Where that is, relative to the corner of `ray.cell`.
    position: vec3<f32>,
    // Unit normal of that face, pointing back towards the ray. For a ray that starts inside a
    // solid Voxel (t = 0) it faces against the ray's largest direction component.
    normal: vec3<f32>,
    // Absolute Planet-frame Voxel coordinate. For a Voxel of a coarser level, the Voxel of level 0
    // inside it that the hit is in: on the face the ray entered through.
    voxel: vec3<i32>,
    material: u32,
    // The LOD level of the Voxel that was hit (0 for level 0's Voxels, and for a miss): the smooth
    // normal reads the window of Voxels round the hit at this level (ADR 0005), and the shadow-ray
    // pass-through rebuilds the Voxel's box from it (`hit_exit_t`, #402).
    level: u32,
    // The water entry of the brick the hit is in (`water_entry`, #366): the four bytes that
    // `WaterEntry::pack` makes, or NO_WATER for a brick without one (or a hit in a region or a brick of
    // one Material). A look only: nothing in the walk reads it.
    water: u32,
}

// `Hit.water` of a hit in a brick that has no water entry. The top byte of a real entry has its
// three reserved bits clear, so no entry is this.
const NO_WATER = 0xffffffffu;
// What a water face with no entry reads as (`WaterEntry::read`, docs/water.md): the sea's within a
// metre of sea level, and still water elsewhere. The words are `WaterEntry::SEA` and `STILL` packed.
const SEA_BAND_M = 1.0;
const SEA_WATER = 0x00ff0000u;
const STILL_WATER = 0u;
// Bit 31 of a mixed brick's header: the last word of its record is a water entry (scene.rs).
const WATER_FLAG = 0x80000000u;

fn hash_region(key: vec3<i32>) -> u32 {
    let k = bitcast<vec3<u32>>(key);
    var h = (k.x * 0x8da6b343u) ^ (k.y * 0xd8163841u) ^ (k.z * 0xcb1ab31fu);
    h ^= h >> 15u;
    h *= 0x2c1b3c6du;
    return h ^ (h >> 12u);
}

// Index of the region at absolute region coordinate `key` of `level` in `regions`, or -1.
fn find_region(level: u32, key: vec3<i32>) -> i32 {
    let k = bitcast<vec3<u32>>(key);
    let mask = scene.levels[level].table_mask;
    let base = scene.levels[level].table_base;
    var slot = hash_region(key) & mask;
    for (var i = 0u; i <= mask; i++) {
        let at = (base + slot) * 4u;
        let index = table[at + 3u];
        if index == 0u {
            return -1;
        }
        if table[at] == k.x && table[at + 1u] == k.y && table[at + 2u] == k.z {
            return i32(index - 1u);
        }
        slot = (slot + 1u) & mask;
    }
    return -1;
}

// The axis a DDA steps along: the smallest of `t`, with ties going to x, then y, then z.
fn first_axis(t: vec3<f32>) -> vec3<bool> {
    let x = t.x <= t.y && t.x <= t.z;
    let y = !x && t.y <= t.z;
    return vec3<bool>(x, y, !x && !y);
}

// The axis of the largest component of `v`, ties as above.
fn largest_axis(v: vec3<f32>) -> vec3<bool> {
    let x = v.x >= v.y && v.x >= v.z;
    let y = !x && v.y >= v.z;
    return vec3<bool>(x, y, !x && !y);
}

fn min3(v: vec3<f32>) -> f32 {
    return min(v.x, min(v.y, v.z));
}

fn max3(v: vec3<f32>) -> f32 {
    return max(v.x, max(v.y, v.z));
}

// What a mixed brick's header word says (scene.rs, `pack_header`): the bits of a palette index, the
// palette's length, and the tight box: the lowest and highest Voxel its mask sets, as local
// coordinates 0 to 7.
fn header_bits(header: u32) -> u32 {
    return 1u << (header & 7u);
}

fn header_palette_len(header: u32) -> u32 {
    return (header >> 3u) & 0x3ffu;
}

fn header_box_low(header: u32) -> vec3<i32> {
    return vec3<i32>(vec3<u32>((header >> 13u) & 7u, (header >> 16u) & 7u, (header >> 19u) & 7u));
}

fn header_box_high(header: u32) -> vec3<i32> {
    return vec3<i32>(vec3<u32>((header >> 22u) & 7u, (header >> 25u) & 7u, (header >> 28u) & 7u));
}

// Material of Voxel `bit` in the mixed brick at `at` in `bricks`. The indices cover only the set
// Voxels (#380), so a Voxel's slot is its rank: the count of mask bits set before its bit. A brick
// of one palette entry has no indices at all.
fn mixed_material(at: u32, bit: u32) -> u32 {
    let header = brick_word(at + 16u);
    let palette_len = header_palette_len(header);
    let palette = at + 17u;
    if palette_len == 1u {
        return brick_word(palette) & 0xffffu;
    }
    let bits = header_bits(header);
    let word = bit >> 5u;
    let rem = bit & 31u;
    let lower = select(0u, (1u << rem) - 1u, rem > 0u);
    var rank = countOneBits(brick_word(at + word) & lower);
    for (var j = 0u; j < word; j++) {
        rank += countOneBits(brick_word(at + j));
    }
    let indices = palette + (palette_len + 1u) / 2u;
    let position = rank * bits;
    let index = (brick_word(indices + position / 32u) >> (position % 32u)) & ((1u << bits) - 1u);
    return (brick_word(palette + index / 2u) >> ((index % 2u) * 16u)) & 0xffffu;
}

// The entry a water face reads: `word` (a `Hit.water`) if it is one, else the sea's if the face is
// within SEA_BAND_M of sea level, else still water. Nothing calls it until ticket 2 of the water
// (#366), so it changes no pixel; the probe has it for the test that holds it to `WaterEntry::read`.
fn water_read(word: u32, metres_over_sea: f32) -> u32 {
    if word != NO_WATER {
        return word;
    }
    return select(STILL_WATER, SEA_WATER, abs(metres_over_sea) <= SEA_BAND_M);
}

// The water entry of the mixed brick at `at` in `bricks`, or NO_WATER: the word after the palette's
// indices, which cover only the set Voxels (none for a one-entry palette).
fn water_entry(at: u32) -> u32 {
    let header = brick_word(at + 16u);
    if (header & WATER_FLAG) == 0u {
        return NO_WATER;
    }
    let palette_len = header_palette_len(header);
    var index_words = 0u;
    if palette_len > 1u {
        var count = 0u;
        for (var j = 0u; j < 16u; j++) {
            count += countOneBits(brick_word(at + j));
        }
        index_words = (count * header_bits(header) + 31u) / 32u;
    }
    let indices = at + 17u + (palette_len + 1u) / 2u;
    return brick_word(indices + index_words);
}

fn miss() -> Hit {
    var h: Hit;
    h.hit = false;
    h.level = 0u;
    h.water = NO_WATER;
    return h;
}

fn hit_at(ray: Ray, t: f32, normal: vec3<f32>, voxel: vec3<i32>, material: u32, level: u32) -> Hit {
    var h: Hit;
    h.hit = true;
    h.t = t;
    h.position = ray.origin + ray.dir * t;
    h.normal = normal;
    h.voxel = voxel;
    h.material = material;
    h.level = level;
    h.water = NO_WATER;
    return h;
}

// The hit on the Voxel at `voxel` of `level`, entered at `t` through the face with `normal`: as
// hit_at, with the Voxel of level 0 that is inside it and on that face, where the ray is.
fn hit_level_voxel(ray: Ray, w: Walk, level: u32, t: f32, normal: vec3<f32>, voxel: vec3<i32>, material: u32) -> Hit {
    let low = voxel << vec3<u32>(level);
    let high = low + (1i << level) - 1;
    let at = clamp(voxel_at(ray, w, t), low, high);
    let inner = select(select(at, high, normal > vec3<f32>(0.0)), low, normal < vec3<f32>(0.0));
    return hit_at(ray, t, normal, inner, material, level);
}

// The ray with what every level of the walk needs. `d` is the direction with zeros nudged off
// zero, `inv` is 1 / d, `step` is the sign of d, and `upper` is 1 on axes that step upwards.
struct Walk {
    d: vec3<f32>,
    inv: vec3<f32>,
    step: vec3<i32>,
    upper: vec3<i32>,
}

// Distance along the ray to each of the planes at absolute Voxel coordinate `plane`.
fn reach(ray: Ray, w: Walk, plane: vec3<i32>) -> vec3<f32> {
    return (vec3<f32>(plane - ray.cell) - ray.origin) * w.inv;
}

// The Voxel the ray is in at distance `t`.
fn voxel_at(ray: Ray, w: Walk, t: f32) -> vec3<i32> {
    return ray.cell + vec3<i32>(floor(ray.origin + w.d * t));
}

// Where the ray is inside the box of Voxels of `level` from `low` up to, and not including, `high`
// (absolute coordinates of the level): the distances at which it enters and leaves, or an entry past
// the exit for a ray that misses. Both backends use this one, for the tight box of a brick.
fn box_span(ray: Ray, w: Walk, level: u32, low: vec3<i32>, high: vec3<i32>) -> vec2<f32> {
    let t_a = reach(ray, w, low << vec3<u32>(level));
    let t_b = reach(ray, w, high << vec3<u32>(level));
    return vec2<f32>(max3(min(t_a, t_b)), min3(max(t_a, t_b)));
}

// The normal of the face that the ray enters the same box through (`box_span`), from outside.
fn box_normal(ray: Ray, w: Walk, level: u32, low: vec3<i32>, high: vec3<i32>) -> vec3<f32> {
    let t_a = reach(ray, w, low << vec3<u32>(level));
    let t_b = reach(ray, w, high << vec3<u32>(level));
    return select(vec3<f32>(0.0), -vec3<f32>(w.step), largest_axis(min(t_a, t_b)));
}

// Walks the Voxels of the mixed brick at absolute brick coordinate `brick` of `level` (entry `entry`
// in `brick_refs`) that lie in its tight box, `first` to `last` (absolute Voxels of the level),
// entered at `t_in` through the face with normal `normal_in`.
fn walk_brick(ray: Ray, w: Walk, level: u32, entry: u32, brick: vec3<i32>, first: vec3<i32>, last: vec3<i32>, t_in: f32, normal_in: vec3<f32>) -> Hit {
    let origin = brick * 8;
    // The entry point is on the box's boundary, so rounding can put it a hair outside.
    var voxel = clamp(voxel_at(ray, w, t_in) >> vec3<u32>(level), first, last);
    let size = f32(1u << level);
    var next = reach(ray, w, (voxel + w.upper) << vec3<u32>(level));
    let delta = abs(w.inv * size);
    var t = t_in;
    var normal = normal_in;
    for (var i = 0; i < BLOCK_STEPS; i++) {
        let local = vec3<u32>(voxel - origin);
        let bit = local.x | (local.y << 3u) | (local.z << 6u);
        if ((brick_word(entry + (bit >> 5u)) >> (bit & 31u)) & 1u) != 0u {
            var h = hit_level_voxel(ray, w, level, t, normal, voxel, mixed_material(entry, bit));
            h.water = water_entry(entry);
            return h;
        }
        let axis = first_axis(next);
        t = min3(next);
        voxel += select(vec3<i32>(0), w.step, axis);
        next += select(vec3<f32>(0.0), delta, axis);
        normal = select(vec3<f32>(0.0), -vec3<f32>(w.step), axis);
        if any(voxel < first) || any(voxel > last) {
            break;
        }
    }
    return miss();
}

// The hit in the brick at absolute brick coordinate `brick` of `level` (entry `entry` in
// `brick_refs`), entered at `t_in` through the face with normal `normal_in`. A mixed brick is
// entered through its tight box: a ray that misses the box misses the brick, and the walk starts
// where the ray enters the box and ends where it leaves it (#50).
fn hit_brick(ray: Ray, w: Walk, level: u32, entry: u32, brick: vec3<i32>, t_in: f32, normal_in: vec3<f32>) -> Hit {
    let first = brick * 8;
    if (entry & SOLID_FLAG) != 0u {
        // The entry point is on the brick's boundary, so rounding can put it a hair outside.
        let voxel = clamp(voxel_at(ray, w, t_in) >> vec3<u32>(level), first, first + 7);
        return hit_level_voxel(ray, w, level, t_in, normal_in, voxel, entry & 0xffffu);
    }
    let header = brick_word(entry + 16u);
    let low = first + header_box_low(header);
    let high = first + header_box_high(header) + 1;
    let span = box_span(ray, w, level, low, high);
    if span.x > span.y || span.y < t_in {
        return miss();
    }
    // The box is inside the brick, so the ray reaches it no sooner than it reached the brick.
    var t = t_in;
    var normal = normal_in;
    if span.x > t_in {
        t = span.x;
        normal = box_normal(ray, w, level, low, high);
    }
    return walk_brick(ray, w, level, entry, brick, low, high - 1, t, normal);
}

// Walks the bricks of the region at absolute region coordinate `rc` of `level` (index `region`
// in `regions`), entered at `t_in` through the face with normal `normal_in`.
fn hit_region(ray: Ray, w: Walk, level: u32, region: u32, rc: vec3<i32>, t_in: f32, normal_in: vec3<f32>) -> Hit {
    let base = region * REGION_WORDS;
    let first = rc * 8;
    let first_ref = regions[base + 16u];
    if (first_ref & SOLID_FLAG) != 0u {
        // The whole region is one Material.
        let voxel = clamp(voxel_at(ray, w, t_in) >> vec3<u32>(level), first * 8, first * 8 + 63);
        return hit_level_voxel(ray, w, level, t_in, normal_in, voxel, first_ref & 0xffffu);
    }
    var brick = clamp(voxel_at(ray, w, t_in) >> vec3<u32>(level + 3u), first, first + 7);
    var next = reach(ray, w, ((brick + w.upper) * 8) << vec3<u32>(level));
    let size = f32(1u << level);
    let delta = abs(8.0 * size * w.inv);
    var t = t_in;
    var normal = normal_in;
    for (var i = 0; i < BLOCK_STEPS; i++) {
        let local = vec3<u32>(brick - first);
        let bit = local.x | (local.y << 3u) | (local.z << 6u);
        let word = regions[base + (bit >> 5u)];
        if ((word >> (bit & 31u)) & 1u) != 0u {
            // The entry follows one entry for each lower bit set in the mask.
            var rank = countOneBits(word & ((1u << (bit & 31u)) - 1u));
            for (var j = 0u; j < (bit >> 5u); j++) {
                rank += countOneBits(regions[base + j]);
            }
            let entry = brick_refs[first_ref + rank];
            let h = hit_brick(ray, w, level, entry, brick, t, normal);
            if h.hit {
                return h;
            }
        }
        let axis = first_axis(next);
        t = min3(next);
        brick += select(vec3<i32>(0), w.step, axis);
        next += select(vec3<f32>(0.0), delta, axis);
        normal = select(vec3<f32>(0.0), -vec3<f32>(w.step), axis);
        if any(brick < first) || any(brick > first + 7) {
            break;
        }
    }
    return miss();
}

// The first solid Voxel of `level` along the ray, in its box and outside its hole, if it is
// between `t_from` and `limit`, or a miss.
fn hit_level(ray: Ray, w: Walk, level: u32, t_from: f32, limit: f32) -> Hit {
    let lv = scene.levels[level];
    if any(lv.occupied_end <= lv.occupied_first) {
        return miss();
    }
    let shift = 6u + level;
    // Clip the ray to the regions that the level lists.
    let t_a = reach(ray, w, lv.occupied_first << vec3<u32>(shift));
    let t_b = reach(ray, w, lv.occupied_end << vec3<u32>(shift));
    let t_near = min(t_a, t_b);
    let t_enter = max(max3(t_near), t_from);
    let t_exit = min3(max(t_a, t_b));
    if t_enter > t_exit || t_enter >= limit {
        return miss();
    }
    // The ray enters through the face it crosses last. If it starts inside the box, the normal
    // only matters for a start inside a solid Voxel: face against the largest component.
    var normal = select(vec3<f32>(0.0), -vec3<f32>(w.step), largest_axis(abs(w.d)));
    if max3(t_near) > 0.0 {
        normal = select(vec3<f32>(0.0), -vec3<f32>(w.step), largest_axis(t_near));
    }

    let lowest = lv.occupied_first;
    let highest = lv.occupied_end - 1;
    let hole_last = lv.hole_end - 1;

    // A ray that starts in the hole has nothing to find in it: walk from where it leaves.
    let h_a = reach(ray, w, lv.hole_first << vec3<u32>(shift));
    let h_b = reach(ray, w, lv.hole_end << vec3<u32>(shift));
    let h_near = min(h_a, h_b);
    let h_far = max(h_a, h_b);
    var t_start = t_enter;
    if max3(h_near) <= t_start && t_start < min3(h_far) {
        t_start = min3(h_far);
        normal = select(vec3<f32>(0.0), -vec3<f32>(w.step), first_axis(h_far));
        if t_start >= limit {
            return miss();
        }
        // The ray may have left the regions that the level lists while it was in the hole.
        if t_start > t_exit {
            return miss();
        }
    }
    var t = t_start;
    var rc = clamp(voxel_at(ray, w, t) >> vec3<u32>(shift), lowest, highest);
    var next = reach(ray, w, (rc + w.upper) << vec3<u32>(shift));
    let delta = abs(f32(64u << level) * w.inv);
    for (var i = 0; i < MAX_REGION_STEPS; i++) {
        // Nothing from here on is nearer than the hit we have.
        if t >= limit {
            break;
        }
        // The regions of the hole have no brick of this level.
        if any(rc < lv.hole_first) || any(rc > hole_last) {
            let region = find_region(level, rc);
            if region >= 0 {
                let h = hit_region(ray, w, level, u32(region), rc, t, normal);
                if h.hit {
                    return h;
                }
            }
        }
        let axis = first_axis(next);
        t = min3(next);
        rc += select(vec3<i32>(0), w.step, axis);
        next += select(vec3<f32>(0.0), delta, axis);
        normal = select(vec3<f32>(0.0), -vec3<f32>(w.step), axis);
        if any(rc < lowest) || any(rc > highest) {
            break;
        }
    }
    return miss();
}

// The first solid Voxel along the ray, or a miss.
fn trace(ray: Ray) -> Hit {
    return trace_within(ray, 3.4e38);
}

// Whether a Material stands in water (#531, `waterlogged` in materials.toml): a sea Plant.
fn is_waterlogged(material: u32) -> bool {
    let at = material * RECORD_VEC4S;
    return at + 3u < arrayLength(&materials) && materials[at + 3u].z == 2.0;
}

// The transmission of a Material (#402): the share of direct light that passes through one Voxel
// of it, 0 if the table does not define it or it is opaque.
fn transmission(material: u32) -> f32 {
    let at = material * RECORD_VEC4S;
    if at + 3u >= arrayLength(&materials) || materials[at + 3u].z == 0.0 {
        return 0.0;
    }
    return clamp(materials[at + 2u].w, 0.0, 1.0);
}

// Whether `material` is of the ground cover: grass, flowers and the like (`gpu_materials.rs`).
fn is_ground_cover(material: u32) -> bool {
    let at = material * RECORD_VEC4S;
    return at + 3u < arrayLength(&materials) && materials[at + 3u].z == 3.0;
}

// planet-gen's grass blades and the like are Voxel shapes below this level. From it on they are
// paint on the ground's own Voxels (`COVER_MAX_LEVEL`), and solid ground like any other.
const BLADE_LEVELS = 2u;

// Whether a Voxel of `material` at `level` is of such a shape.
fn is_blade(material: u32, level: u32) -> bool {
    return level < BLADE_LEVELS && is_ground_cover(material);
}

// The most blade Voxels that a shadow ray passes as if they were not there (`grass`,
// [`trace_through`]).
const PASSED_BLADES_MOST = 32u;

// How far a shadow ray that passes through a foliage Voxel steps past its exit face, in Voxels.
const TRANSMISSION_NUDGE = 1e-3;

// The distance along `ray` at which it leaves the Voxel it hit at `hit`, for the pass-through of a
// foliage Voxel (#402). The coarse Voxel's box is rebuilt from the level-0 Voxel on the entry face
// and the level's size, so it works at every level.
fn hit_exit_t(ray: Ray, hit: Hit) -> f32 {
    let size_i = 1i << hit.level;
    let mask = size_i - 1i;
    let op = hit.voxel - vec3<i32>(mask);
    let aligned = hit.voxel & vec3<i32>(~mask);
    let low = select(
        select(aligned, hit.voxel, hit.normal < vec3<f32>(0.0)),
        op,
        hit.normal > vec3<f32>(0.0),
    );
    let high = low + vec3<i32>(size_i);
    let inv = 1.0 / select(ray.dir, vec3<f32>(TINY), abs(ray.dir) < vec3<f32>(TINY));
    let moving = abs(ray.dir) >= vec3<f32>(TINY);
    let plane = select(low, high, ray.dir > vec3<f32>(0.0));
    let tc = (vec3<f32>(plane - ray.cell) - ray.origin) * inv;
    var t_exit = 1.0e30;
    for (var a = 0u; a < 3u; a++) {
        if moving[a] {
            t_exit = min(t_exit, max(tc[a], hit.t));
        }
    }
    return t_exit;
}

// `ray` moved `distance` Voxels forward along its direction, with its cell and origin kept small
// (origin in 0..1) so the next walk stays exact far from the origin.
fn advance_ray(ray: Ray, distance: f32) -> Ray {
    var next: Ray;
    next.dir = ray.dir;
    let p = ray.origin + ray.dir * distance;
    let whole = vec3<i32>(floor(p));
    next.cell = ray.cell + whole;
    next.origin = p - vec3<f32>(whole);
    return next;
}

// What a shadow ray found along its way: the first opaque hit (if any), and the share of the light
// that got through the foliage Voxels before it. `crossed` counts those foliage Voxels: the
// emitter estimators use it to tell a path that the bounce sampling could not have found from one
// it could.
struct Through {
    hit: Hit,
    transmittance: f32,
    crossed: u32,
}

// A shadow ray's walk through foliage (#402): a Voxel whose Material transmits goes on through it,
// losing its `transmission` share per level-0 Voxel crossed (a level-L Voxel is 2^L of them, so
// share^(2^L)), up to `max_depth` level-0 Voxels; an opaque Voxel, or foliage that would pass the
// bound, stops it. Both backends use this walk (`trace_within` is the hardware one on ray-query
// adapters), so both views agree exactly.
//
// The blades that the ray meets before it has gone `grass` Voxels are not in its way at all, until
// it meets something else: the smooth ground that far ground's sun ray stands for has none
// (sun.wgsl, #806). It is 0 for every other ray.
fn trace_through(ray: Ray, reach_t: f32, grass: f32, max_depth: u32) -> Through {
    var r = ray;
    var remaining = reach_t;
    var trans = 1.0;
    var passed = 0u;
    var moved = 0.0;
    var blades = 0u;
    // Whether only blades have been in the way so far.
    var skipping = true;
    loop {
        let found = trace_within(r, remaining);
        if !found.hit {
            var out: Through;
            out.hit = found;
            out.transmittance = trans;
            out.crossed = passed;
            return out;
        }
        if skipping {
            skipping = blades < PASSED_BLADES_MOST && moved + found.t < grass
                && is_blade(found.material, found.level);
        }
        // A blade that is skipped takes no light, and does not count toward the depth.
        var share = 1.0;
        var voxels = 0u;
        if skipping {
            blades++;
        } else {
            share = transmission(found.material);
            // A level-L Voxel is 2^L level-0 Voxels across: it loses the share of each, and the
            // depth cap counts level-0 Voxels, so far foliage does not get lighter at the coarse
            // levels.
            voxels = 1u << found.level;
        }
        if share <= 0.0 || passed + voxels > max_depth {
            // The first opaque hit: the transmittance is what got through the foliage before it
            // (for an emitter that the hit is), while `occluded` treats any hit as blocked. Return
            // it relative to the original ray's cell and start, so `hit_in_box` reads its place
            // correctly after the ray has been moved past foliage.
            var h = found;
            h.t += moved;
            h.position += vec3<f32>(r.cell - ray.cell);
            var blocked: Through;
            blocked.hit = h;
            blocked.transmittance = trans;
            blocked.crossed = passed;
            return blocked;
        }
        trans *= pow(share, f32(voxels));
        passed += voxels;
        let advance = hit_exit_t(r, found) + TRANSMISSION_NUDGE;
        if advance >= remaining {
            var ended: Through;
            ended.hit = miss();
            ended.transmittance = trans;
            ended.crossed = passed;
            return ended;
        }
        moved += advance;
        remaining -= advance;
        r = advance_ray(r, advance);
    }
    var none: Through;
    none.hit = miss();
    none.transmittance = 0.0;
    none.crossed = passed;
    return none;
}

// Whether anything solid is in the ray's way within `reach_t`, and the share of the light that gets
// through foliage on the way (#402): 1 clear, 0 blocked, a foliage Material's share per Voxel
// crossed up to `max_depth`. The hardware backend answers the same question with ray queries
// (`occluded_any_hit` in trace_hw.wgsl). `grass` is [`trace_through`]'s.
fn occluded(ray: Ray, reach_t: f32, grass: f32, max_depth: u32) -> f32 {
    let through = trace_through(ray, reach_t, grass, max_depth);
    return select(through.transmittance, 0.0, through.hit.hit);
}

// `trace`, looking no further than `reach` along the ray: what is past it is not found (a miss), and
// the levels that only have such space to look in are skipped at once. For the rays of Primary's GI,
// which are the long incoherent ones (gi.wgsl, `frame.gi_reach.x`).
fn trace_within(ray: Ray, reach_t: f32) -> Hit {
    var w: Walk;
    w.d = select(ray.dir, vec3<f32>(TINY), abs(ray.dir) < vec3<f32>(TINY));
    w.inv = 1.0 / w.d;
    w.step = select(vec3<i32>(-1), vec3<i32>(1), w.d > vec3<f32>(0.0));
    w.upper = max(w.step, vec3<i32>(0));

    // Clip the ray to the ball that has the whole Planet in it: nothing is found outside it.
    var t_from = 0.0;
    var limit = reach_t;
    if scene.bound_radius > 0.0 {
        let oc = vec3<f32>(scene.bound_centre - ray.cell) - ray.origin;
        // Summed in the order that reference.rs does; whether the driver fuses them is its own.
        let along = oc.x * ray.dir.x + oc.y * ray.dir.y + oc.z * ray.dir.z;
        let off = oc - ray.dir * along;
        let h2 = scene.bound_radius * scene.bound_radius - (off.x * off.x + off.y * off.y + off.z * off.z);
        if h2 < 0.0 {
            return miss();
        }
        let h = sqrt(h2);
        if along + h < 0.0 {
            return miss();
        }
        t_from = max(along - h, 0.0);
        limit = min(along + h, reach_t);
    }

    // Every level is a part of space of its own, so the nearest hit of all is the one that is
    // nearest: a ray that does not start at the camera meets the levels in any order. Once there
    // is a hit, the levels after it only need looking at up to it.
    var nearest = miss();
    for (var level = 0u; level < scene.level_count; level++) {
        let h = hit_level(ray, w, level, t_from, limit);
        if h.hit && h.t < limit {
            limit = h.t;
            nearest = h;
        }
    }
    return nearest;
}

// Whether the Voxel of level 0 at the absolute coordinate `voxel` is solid, as the scene holds it:
// a Voxel in a brick that is not listed is air. A brick of the Planet that is not listed is air or
// buried (solid, with solid bricks round it); a buried brick shares a face with no air brick, but
// it may touch one along an edge or at a corner, and can hold air there, so a Voxel counted as air
// in an unlisted brick may be solid. Next to a surface that is off by a few Voxels of the window
// at a concave notch, which tilts the normal there by up to about 7 degrees (ADR 0005's ledger).
// The smooth normal asks about a window at the hit's own level instead ([`solid_at_drawn`]); the
// level is 0 unless `cache_at_level` sets another (the water's bed). The last brick looked up is
// kept in `cache`, because the Voxels asked about one after another are mostly in the same brick.
struct BrickCache {
    brick: vec3<i32>,
    // The brick's entry in `brick_refs`: SOLID_FLAG and its Material if it is one, else the word of
    // `bricks` that its occupancy bits start at.
    entry: u32,
    held: bool,
    // The level whose bricks the cache looks up (0, the Voxels; `cache_at_level` sets another, for a
    // walk of the water's bed at a coarse hit's own level).
    level: u32,
}

fn new_brick_cache() -> BrickCache {
    var cache: BrickCache;
    cache.brick = vec3<i32>(0x7fffffff);
    cache.held = false;
    cache.level = 0u;
    return cache;
}

// Looks up the bricks of `level` from now on: the coordinates asked about are the level's own (a Voxel
// of level L is 2^L Voxels of level 0 wide).
fn cache_at_level(cache: ptr<function, BrickCache>, level: u32) {
    (*cache).level = level;
    (*cache).brick = vec3<i32>(0x7fffffff);
    (*cache).held = false;
}

fn look_up_brick(cache: ptr<function, BrickCache>, brick: vec3<i32>) {
    (*cache).brick = brick;
    (*cache).held = false;
    // Regions are 8 x 8 x 8 bricks.
    let rc = brick >> vec3<u32>(3u);
    let region = find_region((*cache).level, rc);
    if region < 0 {
        return;
    }
    let base = u32(region) * REGION_WORDS;
    let first_ref = regions[base + 16u];
    if (first_ref & SOLID_FLAG) != 0u {
        (*cache).entry = first_ref;
        (*cache).held = true;
        return;
    }
    let local = vec3<u32>(brick - rc * 8);
    let bit = local.x | (local.y << 3u) | (local.z << 6u);
    let word = regions[base + (bit >> 5u)];
    if ((word >> (bit & 31u)) & 1u) == 0u {
        return;
    }
    var rank = countOneBits(word & ((1u << (bit & 31u)) - 1u));
    for (var j = 0u; j < (bit >> 5u); j++) {
        rank += countOneBits(regions[base + j]);
    }
    (*cache).entry = brick_refs[first_ref + rank];
    (*cache).held = true;
}

fn solid_at(voxel: vec3<i32>, cache: ptr<function, BrickCache>) -> bool {
    let brick = voxel >> vec3<u32>(3u);
    if any(brick != (*cache).brick) {
        look_up_brick(cache, brick);
    }
    if !(*cache).held {
        return false;
    }
    let entry = (*cache).entry;
    if (entry & SOLID_FLAG) != 0u {
        return true;
    }
    let local = vec3<u32>(voxel - brick * 8);
    let bit = local.x | (local.y << 3u) | (local.z << 6u);
    return ((brick_word(entry + (bit >> 5u)) >> (bit & 31u)) & 1u) != 0u;
}

// What `solid_at_drawn` remembers for the brick of the hit's level that the 5 x 5 x 5 window is
// currently in. The window touches at most eight of its bricks, so a brick's coarse lookup and
// whether any finer level can reach it are worked out once, not once per sample.
struct SampleBrick {
    brick: vec3<i32>,
    // The coarser level that lists a brick covering this whole brick, or 0 if none does.
    coarse: u32,
    // Whether a finer level's occupied box overlaps this brick's box (false: nothing finer can be
    // there, so the brick is air or buried and every sample is air).
    finer: bool,
    valid: bool,
}

// Whether a level-`level` brick (in its own coordinates) can overlap a listed brick of `l`: its
// box in level-0 Voxels against that level's occupied box, less the part wholly in its hole.
fn level_box_overlaps(l: u32, low: vec3<i32>, high: vec3<i32>) -> bool {
    let lv = scene.levels[l];
    let shift = 6u + l;
    if any(lv.occupied_end << vec3<u32>(shift) <= low) || any(lv.occupied_first << vec3<u32>(shift) >= high) {
        return false;
    }
    if all(lv.hole_end > lv.hole_first)
        && all(low >= lv.hole_first << vec3<u32>(shift))
        && all(high <= lv.hole_end << vec3<u32>(shift)) {
        return false;
    }
    return true;
}

// Whether a point `at` (level-0 Voxels) can be inside a listed brick of level `l`: in its occupied
// box and not in its hole, the box where no brick of the level is.
fn level_can_hold(l: u32, at: vec3<i32>) -> bool {
    let lv = scene.levels[l];
    let shift = 6u + l;
    if any(at < lv.occupied_first << vec3<u32>(shift)) || any(at >= lv.occupied_end << vec3<u32>(shift)) {
        return false;
    }
    if all(lv.hole_end > lv.hole_first)
        && all(at >= lv.hole_first << vec3<u32>(shift))
        && all(at < lv.hole_end << vec3<u32>(shift)) {
        return false;
    }
    return true;
}

// Whether the Voxel at `voxel` of `level` (in the level's own coordinates) is solid as the drawn
// level at that place has it. When the LOD cut from the hit's level to a neighbour's falls across
// a 5 x 5 x 5 window of the hit's level, reading only the hit's level would count the other
// level's bricks as air and tilt the normal. The selector is a cut through the pyramid, so
// exactly one level lists a brick at a place (or none does, for air): the hit's own level answers
// where it has a listed brick, and `solid_at_drawn` reads the neighbour at the level it is
// actually drawn at. `own` caches the hit's level's last brick; `fine` and `coarse` cache the
// finer and coarser neighbour levels, so moving between a finer and a coarser candidate does not
// reset either. A neighbour can be any coarser level: a brick stays whole until the bricks under
// it are resident, and the horizon cap leaves bricks whole too, so a hit at level L can border a
// brick at L + 2 or coarser (a soft miss, in the fill). Finer neighbours are any level below L;
// the adjacent finer level (L - 1) is read by the coarse half-solid rule, and a deeper finer
// neighbour at its child at the sample's centre.
fn solid_at_drawn(
    voxel: vec3<i32>,
    level: u32,
    own: ptr<function, BrickCache>,
    fine: ptr<function, BrickCache>,
    coarse: ptr<function, BrickCache>,
    sample: ptr<function, SampleBrick>,
) -> bool {
    let brick = voxel >> vec3<u32>(3u);
    if any(brick != (*own).brick) {
        look_up_brick(own, brick);
    }
    if (*own).held {
        return solid_at(voxel, own);
    }
    if !(*sample).valid || any((*sample).brick != brick) {
        (*sample).brick = brick;
        (*sample).valid = true;
        (*sample).coarse = 0u;
        (*sample).finer = false;
        let low = brick << vec3<u32>(level + 3u);
        let high = low + (vec3<i32>(1) << vec3<u32>(level + 3u));
        let mid = low + (vec3<i32>(1) << vec3<u32>(level + 2u));
        let top = scene.level_count - 1u;
        for (var l = level + 1u; l <= top; l++) {
            if !level_can_hold(l, mid) {
                continue;
            }
            if (*coarse).level != l {
                cache_at_level(coarse, l);
            }
            let at = mid >> vec3<u32>(l);
            let at_brick = at >> vec3<u32>(3u);
            if any(at_brick != (*coarse).brick) {
                look_up_brick(coarse, at_brick);
            }
            if (*coarse).held {
                (*sample).coarse = l;
                break;
            }
        }
        if (*sample).coarse == 0u {
            for (var l = 0u; l < level; l++) {
                if level_box_overlaps(l, low, high) {
                    (*sample).finer = true;
                    break;
                }
            }
        }
    }
    // The centre of this level's Voxel, in level 0's coordinates.
    var centre = voxel << vec3<u32>(level);
    if level > 0u {
        centre += vec3<i32>(1) << vec3<u32>(level - 1u);
    }
    if (*sample).coarse > 0u {
        let l = (*sample).coarse;
        if (*coarse).level != l {
            cache_at_level(coarse, l);
        }
        return solid_at(centre >> vec3<u32>(l), coarse);
    }
    if !(*sample).finer {
        return false;
    }
    for (var l = 0u; l < level; l++) {
        if !level_can_hold(l, centre) {
            continue;
        }
        if (*fine).level != l {
            cache_at_level(fine, l);
        }
        let at = centre >> vec3<u32>(l);
        let at_brick = at >> vec3<u32>(3u);
        if any(at_brick != (*fine).brick) {
            look_up_brick(fine, at_brick);
        }
        if (*fine).held {
            if l + 1u == level {
                // The adjacent finer level: the coarse rule of ADR 0002, solid when at least half
                // of the 8 children are (not the single (+, +, +) child at the centre).
                var count = 0u;
                let base = voxel << vec3<u32>(1u);
                for (var dz = 0; dz < 2; dz++) {
                    for (var dy = 0; dy < 2; dy++) {
                        for (var dx = 0; dx < 2; dx++) {
                            if solid_at(base + vec3<i32>(dx, dy, dz), fine) {
                                count += 1u;
                            }
                        }
                    }
                }
                return count >= 4u;
            }
            return solid_at(at, fine);
        }
    }
    return false;
}

// What `material_at` returns for a brick that the scene does not list (all water under the surface,
// or rock buried, or nothing there), and for air inside a brick that it does list.
const NO_MATERIAL = 0xffffffffu;
const AIR_MATERIAL = 0xfffffffeu;

// The Material of the Voxel at `voxel` (of the level the cache looks at, 0 unless `cache_at_level`), NO_MATERIAL
// if it is in a brick that is not listed, AIR_MATERIAL if it is air in one that is (see `solid_at`, whose
// lookup it shares). One palette read more than `solid_at`: the shore
// foam's neighbour test (water.wgsl) needs to tell water from rock.
fn material_at(voxel: vec3<i32>, cache: ptr<function, BrickCache>) -> u32 {
    let brick = voxel >> vec3<u32>(3u);
    if any(brick != (*cache).brick) {
        look_up_brick(cache, brick);
    }
    if !(*cache).held {
        return NO_MATERIAL;
    }
    let entry = (*cache).entry;
    if (entry & SOLID_FLAG) != 0u {
        return entry & 0xffffu;
    }
    let local = vec3<u32>(voxel - brick * 8);
    let bit = local.x | (local.y << 3u) | (local.z << 6u);
    if ((brick_word(entry + (bit >> 5u)) >> (bit & 31u)) & 1u) == 0u {
        return AIR_MATERIAL;
    }
    return mixed_material(entry, bit);
}
