// The sun's rules that the direct light, the bounce light and the Reference share (ADR 0005).
//
// ---- Far ground and the grass on it (#806).
//
// Where Voxels are about a pixel or smaller, the picture is the smooth surface's, not the cubes'.
// Two things go wrong there if the light asks the cubes:
//   - A cube face turned from a low sun casts no shadow ray, though the ground it is a step of may
//     face the sun. On a curved Planet that can be every face the camera sees.
//   - Grass is Voxel shapes at levels 0 and 1, and paint from level 2 (planet-gen's blades). The
//     shapes shade each other and the ground, and tilt its normal, so ground that has shapes is
//     far darker than the painted ground past them, with a hard edge between.
// So there, ground and grass are lit as the ground under them: by the cosine on its smooth normal,
// with a ray that first rises over the ground's own steps, then turns to the sun, and passes
// through the blades near its start. It comes in with distance, as level-0 Voxels get small on
// screen, so near cubes and grass keep their shading. The level that happens to be drawn does not
// change the share: else a block drawn too coarse while the world loads would keep dark faces beside
// finer blocks that are lit, with an edge that follows the blocks.

// How many output pixels a level-0 Voxel covers at the hit's distance: none of this at
// `FAR_SUN_NONE` or more, all of it at `FAR_SUN_FULL` or fewer.
const FAR_SUN_NONE = 6.0;
const FAR_SUN_FULL = 2.0;
// How high over the centre of the hit's Voxel the ray rises before it turns to the sun, in Voxels
// of the hit's level.
const FAR_SUN_LIFT = 2.0;
// How far over the ground the sun ray passes through blades, in level-0 Voxels: over the tallest
// grass (planet-gen's `BLADE_REACH`, 8) and one.
const FAR_SUN_OVER_GRASS = 9.0;
// The least cosine of the sun to the ground that the length of that stretch is worked out with, so
// that it has an end.
const FAR_SUN_GRAZING = 0.1;
// The most blade Voxels that a ray passes through in it.
const FAR_SUN_GRASS_STEPS = 32u;
// The most Voxels under a blade Voxel at which its ground is looked for.
const FAR_SUN_BLADE_DEPTH = 8;

// How far `landed`, the hit of `ray`, is from the camera, in level 0 Voxels.
fn camera_distance(ray: Ray, landed: Hit) -> f32 {
    return length(vec3<f32>(ray.cell - camera.cell.xyz) + landed.position - camera.origin.xyz);
}

// How much of the smooth ground's light `hit`, `distance` level-0 Voxels from the camera, takes in
// place of its own Voxels': 0 where a level-0 Voxel is large on screen, 1 where it is small, at
// any level of the hit. It is also 0 for a material that is not smooth, for water and for tree
// leaves (which have rules of their own). `frame.jitter.z` is the height of the presented picture,
// as `noise_fade` reads it.
fn far_share_at(hit: Hit, distance: f32) -> f32 {
    // How many output pixels something one level-0 Voxel large covers one Voxel away.
    let scale = 1.0 / pixel_angle(u32(frame.jitter.z));
    if !is_smooth(hit.material) || is_water(hit.material)
        || (transmission(hit.material) > 0.0 && !is_ground_cover(hit.material)) {
        return 0.0;
    }
    let pixels = scale / max(distance, 1e-6);
    return 1.0 - smoothstep(FAR_SUN_FULL, FAR_SUN_NONE, pixels);
}

// `far_share_at` for the hit of `ray`.
fn far_sun_share(ray: Ray, hit: Hit) -> f32 {
    return far_share_at(hit, camera_distance(ray, hit));
}

// The Voxel of the ground under the blade Voxel `voxel` of `level`, going down along the unit
// step `up`; `voxel` itself if none is near.
fn ground_under(voxel: vec3<i32>, level: u32, up: vec3<i32>) -> vec3<i32> {
    var cache = new_brick_cache();
    cache_at_level(&cache, level);
    for (var k = 1; k <= FAR_SUN_BLADE_DEPTH; k++) {
        let below = voxel - up * k;
        let material = material_at(below, &cache);
        if material != AIR_MATERIAL && !is_blade(material, level) {
            return below;
        }
    }
    return voxel;
}

// The normal of a hit that takes `part` of the smooth ground's light: `shading_normal`, and where
// grass is shapes, the ground's without the blades. The sun, the sky's light and ambient occlusion
// all take it. A blade has its ground's.
fn far_normal(hit: Hit, part: f32) -> vec3<f32> {
    if part <= 0.0 || hit.level >= BLADE_LEVELS || frame.flags.x == 0u {
        return shading_normal(hit);
    }
    let voxel = hit.voxel >> vec3<u32>(hit.level);
    if !is_blade(hit.material, hit.level) {
        return smooth_normal(voxel, hit.normal, hit.level, 1.0 - part);
    }
    // Blades grow away from the planet's centre, and are drawn only so near the camera that its up
    // is theirs. The ground's Voxels step along its longest axis.
    let toward = frame.look_up.xyz;
    let size = abs(toward);
    var axis = 2u;
    if size.x >= size.y && size.x >= size.z {
        axis = 0u;
    } else if size.y >= size.z {
        axis = 1u;
    }
    var up = vec3<i32>(0);
    up[axis] = select(-1, 1, toward[axis] > 0.0);
    let ground = smooth_normal(ground_under(voxel, hit.level, up), vec3<f32>(up), hit.level, 1.0 - part);
    if part >= 1.0 {
        return ground;
    }
    return normalize(mix(shading_normal(hit), ground, part));
}

// How far along the smooth normal `normal` the sun ray of such a hit rises before it turns to the
// sun: from the face to `FAR_SUN_LIFT` Voxels over the centre of the hit's Voxel, so that it starts
// over the ground's own steps whatever point of the face it left.
fn far_sun_rise(ray: Ray, hit: Hit, normal: vec3<f32>) -> f32 {
    let size = f32(1u << hit.level);
    let corner = (hit.voxel >> vec3<u32>(hit.level)) << vec3<u32>(hit.level);
    let over = dot(hit.position - vec3<f32>(corner - ray.cell) - vec3<f32>(0.5 * size), normal);
    return max(FAR_SUN_LIFT * size - over, 0.0);
}

// As `occluded`, but the blades in the first `grass` of the ray are not in its way: the ground that
// it stands for has none.
fn seen_past_grass(ray: Ray, reach_t: f32, grass: f32, max_depth: u32) -> f32 {
    var leg = ray;
    var used = 0.0;
    let near = min(grass, reach_t);
    for (var k = 0u; k < FAR_SUN_GRASS_STEPS && used < near; k++) {
        let found = trace_within(leg, near - used);
        if found.hit && !is_blade(found.material, found.level) {
            break;
        }
        var advance = near - used;
        if found.hit {
            advance = hit_exit_t(leg, found) + TRANSMISSION_NUDGE;
        }
        used += advance;
        leg = advance_ray(leg, advance);
    }
    // lighting: Sun and shadows
    return occluded(leg, max(reach_t - used, 0.0), max_depth);
}

// The share of the light from `to_sun` that reaches the face of `hit`, as `occluded` has it. With
// `part` 0 the ray leaves the face toward the sun. Else it first rises along the smooth normal
// `normal` and turns to the sun there, and passes through the blades near its start. The rise is
// traced too, so a thin roof or an overhang over the ground is not passed through.
fn sun_seen(ray: Ray, hit: Hit, to_sun: vec3<f32>, normal: vec3<f32>, part: f32, reach_t: f32, max_depth: u32) -> f32 {
    var leg = leave(ray, hit, to_sun);
    var seen = 1.0;
    var grass = 0.0;
    if part > 0.0 {
        let rise = part * far_sun_rise(ray, hit, normal);
        if rise > 0.0 {
            leg.dir = normal;
            // lighting: Sun and shadows
            seen = seen_past_grass(leg, rise, rise, max_depth);
            leg = advance_ray(leg, rise);
            leg.dir = to_sun;
        }
        grass = part * FAR_SUN_OVER_GRASS / max(dot(normal, to_sun), FAR_SUN_GRAZING);
    }
    if seen > 0.0 {
        // lighting: Sun and shadows
        seen *= seen_past_grass(leg, reach_t, grass, max_depth);
    }
    return seen;
}
