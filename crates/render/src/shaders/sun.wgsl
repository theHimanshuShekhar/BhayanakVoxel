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
// So there, ground and grass are lit as the ground under them: by the cosine on its normal over a
// wide area, with a ray that first rises over the ground's own steps, then turns to the sun, and
// passes through the blades near its start. It comes in with distance, once level-0 Voxels are
// small on screen, so near cubes and grass keep their shading. The level that happens to be drawn
// does not change the share: else a block drawn too coarse while the world loads would keep dark
// faces beside finer blocks that are lit, with an edge that follows the blocks.
//
// The normal is not `smooth_normal`'s. Its window of 5 Voxels is flat between two steps of a
// gentle slope and tilted at each step, and at a low sun the cosine on it swings by half and more:
// wavy dark and light lines along the slope. A plane fitted to the ground's height in columns some
// Voxels apart has no such lines, and reads less. Only loose ground and grass take the plane
// (`lies_as_ground`): rock and wood also make boulders and trunks, which it would turn from the
// sun, so they keep `smooth_normal`'s.

// How many output pixels a level-0 Voxel covers at the hit's distance: none of this at
// `FAR_SUN_NONE` or more, all of it at `FAR_SUN_FULL` or fewer.
const FAR_SUN_NONE = 2.0;
const FAR_SUN_FULL = 1.0;
// How high over the centre of the hit's Voxel the ray rises before it turns to the sun, in Voxels
// of the hit's level.
const FAR_SUN_LIFT = 2.0;
// How far over the ground the sun ray passes through blades, in level-0 Voxels: over the tallest
// grass (planet-gen's `BLADE_REACH`, 8) and one.
const FAR_SUN_OVER_GRASS = 9.0;
// The least cosine of the sun to the ground that the length of that stretch is worked out with, so
// that it has an end.
const FAR_SUN_GRAZING = 0.1;
// The most Voxels under a blade Voxel at which its ground is looked for.
const FAR_SUN_BLADE_DEPTH = 8;
// The most Voxels of ground over a hit for it still to be the ground's own: more, and it is the
// side of a wall, a rock or a trunk, which keeps `smooth_normal`'s.
const FAR_SUN_SIDE = 2;
// The columns that the ground's plane is fitted to: one each side of the hit at each of these
// offsets across the planet's up, in Voxels of the hit's level. The first three run mostly one way,
// the others the other way. Off the axes, so that a staircase does not meet them all in one phase.
const GROUND_COLUMNS = array<vec2<i32>, 6>(
    vec2<i32>(3, 1), vec2<i32>(7, -2), vec2<i32>(12, 1),
    vec2<i32>(-1, 3), vec2<i32>(2, 7), vec2<i32>(-1, 12),
);
// The least spread of the columns each way (the sum of their squared distances from their middle,
// in Voxels) that a plane is fitted to.
const GROUND_SPREAD = 8.0;
// What `column_top` returns where it finds no top.
const NO_TOP = 0x7fffffff;

// How far `landed`, the hit of `ray`, is from the camera, in level 0 Voxels.
fn camera_distance(ray: Ray, landed: Hit) -> f32 {
    return length(vec3<f32>(ray.cell - camera.cell.xyz) + landed.position - camera.origin.xyz);
}

// How much of the smooth ground's light `hit`, `distance` level-0 Voxels from the camera, takes in
// place of its own Voxels': 0 where a level-0 Voxel is large on screen, 1 where it is small, at
// any level of the hit. It is also 0 for a material that is not smooth, for water and for tree
// leaves (which have rules of their own). `frame.jitter.w` is how many pixels of the presented
// picture something one level-0 Voxel large covers one Voxel away: from the uniform, not from the
// camera, which the `normals` pass does not bind.
fn far_share_at(hit: Hit, distance: f32) -> f32 {
    if !is_smooth(hit.material) || is_water(hit.material)
        || (transmission(hit.material) > 0.0 && !is_ground_cover(hit.material)) {
        return 0.0;
    }
    let pixels = frame.jitter.w / max(distance, 1e-6);
    return 1.0 - smoothstep(FAR_SUN_FULL, FAR_SUN_NONE, pixels);
}

// `far_share_at` for the hit of `ray`.
fn far_sun_share(ray: Ray, hit: Hit) -> f32 {
    return far_share_at(hit, camera_distance(ray, hit));
}

// Whether a Voxel of `material` lies on the ground's own slope: loose ground, or the cover that
// grows or is painted on it (`gpu_materials.rs`).
fn lies_as_ground(material: u32) -> bool {
    let at = material * RECORD_VEC4S;
    return material < AIR_MATERIAL && at + 3u < arrayLength(&materials) && materials[at + 3u].z >= 3.0;
}

// Whether a hit of `material` takes the fitted plane's normal: ground that lies as ground, but
// not dune sand, whose ripples are real relief that the wide plane would iron flat.
fn takes_ground_plane(material: u32) -> bool {
    return lies_as_ground(material) && materials[material * RECORD_VEC4S + 3u].z < 5.0;
}

// Whether a Voxel of `material` at `level` is the ground's: it lies as ground and is no blade.
fn is_ground(material: u32, level: u32) -> bool {
    return lies_as_ground(material) && !is_blade(material, level);
}

// Whether the place of the Voxel `voxel` of `level`, in a brick that the level does not list, is
// solid as a level next to it draws it. By a level border the ground over a column of this level
// may be held only there, and what the column has under it is not its top.
fn solid_beside(voxel: vec3<i32>, level: u32) -> bool {
    var centre = voxel << vec3<u32>(level);
    if level > 0u {
        centre += vec3<i32>(1) << vec3<u32>(level - 1u);
    }
    var cache = new_brick_cache();
    for (var l = max(level, 1u) - 1u; l <= min(level + 1u, scene.level_count - 1u); l++) {
        if l != level && level_can_hold(l, centre) {
            cache_at_level(&cache, l);
            if material_at(centre >> vec3<u32>(l), &cache) < AIR_MATERIAL {
                return true;
            }
        }
    }
    return false;
}

// How many steps along the unit step `up` from `at` the top Voxel of the ground is (negative:
// below), looked for up to `reach` steps away; NO_TOP if it is further. Only bricks of the cache's
// level are read for the ground: past a level cut there is no top (`solid_beside`), and blades
// there are not taken for ground.
fn column_top(at: vec3<i32>, up: vec3<i32>, level: u32, reach: i32, cache: ptr<function, BrickCache>) -> i32 {
    var k = 0;
    var step = 0;
    var before = NO_MATERIAL;
    for (var i = 0; i <= reach; i++) {
        let material = material_at(at + up * k, cache);
        let ground = is_ground(material, level);
        if i == 0 {
            step = select(-1, 1, ground);
        } else if ground != (step > 0) {
            let top = k - max(step, 0);
            // The Voxel over the top is this one going up, the one before going down.
            if select(before, material, step > 0) == NO_MATERIAL
                && solid_beside(at + up * (top + 1), level) {
                return NO_TOP;
            }
            return top;
        }
        before = material;
        k += step;
    }
    return NO_TOP;
}

struct Ground {
    // The normal of the plane fitted to the ground about the hit; `fitted` false where it has none.
    normal: vec3<f32>,
    fitted: bool,
    // The ground's Voxel at or under the hit (the hit's own where none is near), and the unit step
    // away from the planet's centre along the Voxels' axis nearest to it.
    under: vec3<i32>,
    up: vec3<i32>,
}

// The ground about the Voxel `voxel` of `level`: a plane fitted by least squares to the height of
// the ground in columns round it (`GROUND_COLUMNS`).
fn ground_about(voxel: vec3<i32>, level: u32) -> Ground {
    // The Planet's ground is drawn as columns along the axis nearest its up. The blades and the
    // far ground are seen only so near the camera that its up is theirs.
    let toward = frame.look_up.xyz;
    let size = abs(toward);
    var axis = 2u;
    if size.x >= size.y && size.x >= size.z {
        axis = 0u;
    } else if size.y >= size.z {
        axis = 1u;
    }
    let u = (axis + 1u) % 3u;
    let v = (axis + 2u) % 3u;
    var ground: Ground;
    ground.normal = vec3<f32>(0.0);
    ground.fitted = false;
    ground.under = voxel;
    ground.up = vec3<i32>(0);
    ground.up[axis] = select(-1, 1, toward[axis] > 0.0);
    var cache = new_brick_cache();
    cache_at_level(&cache, level);
    // The sums of the fit of `height = c + ha a + hb b` over the columns that have a top: their
    // count, their places and heights (a, b, height), and the products. The hit's own column is
    // the first, at 0.
    var count = 1.0;
    var sum = vec3<f32>(0.0);
    var aa = 0.0;
    var ab = 0.0;
    var bb = 0.0;
    var ah = 0.0;
    var bh = 0.0;
    // Turn 0 is the hit's own column; then one each side of it for each offset.
    for (var n = 0u; n < 13u; n++) {
        var offset = vec2<i32>(0);
        if n > 0u {
            offset = GROUND_COLUMNS[(n - 1u) / 2u] * select(-1, 1, (n & 1u) == 1u);
        }
        // Where the column's top is if the ground lies level, which the search starts from.
        let level_rise = i32(round(-(toward[u] * f32(offset.x) + toward[v] * f32(offset.y))
            / max(size[axis], 0.5)));
        var at = ground.under + ground.up * level_rise;
        at[u] += offset.x;
        at[v] += offset.y;
        var reach = FAR_SUN_BLADE_DEPTH;
        if n > 0u {
            reach = max(abs(offset.x), abs(offset.y)) + 3;
        }
        let top = column_top(at, ground.up, level, reach, &cache);
        if n == 0u {
            if top == NO_TOP || top > FAR_SUN_SIDE {
                return ground;
            }
            ground.under = voxel + ground.up * top;
        } else if top != NO_TOP {
            let p = vec3<f32>(vec2<f32>(offset), f32(level_rise + top));
            count += 1.0;
            sum += p;
            aa += p.x * p.x;
            ab += p.x * p.y;
            bb += p.y * p.y;
            ah += p.x * p.z;
            bh += p.y * p.z;
        }
    }
    // About the columns' own middle, so that those on one side only do not lean the plane.
    let mean = sum / count;
    aa -= sum.x * mean.x;
    ab -= sum.x * mean.y;
    bb -= sum.y * mean.y;
    ah -= sum.x * mean.z;
    bh -= sum.y * mean.z;
    let det = aa * bb - ab * ab;
    // Columns too near each other, or all in a line, give no plane.
    if aa < GROUND_SPREAD || bb < GROUND_SPREAD || det < 0.1 * aa * bb {
        return ground;
    }
    var normal = vec3<f32>(ground.up);
    normal[u] = -(ah * bb - bh * ab) / det;
    normal[v] = -(bh * aa - ah * ab) / det;
    ground.normal = normalize(normal);
    ground.fitted = true;
    return ground;
}

// The normal of a hit that takes `part` of the smooth ground's light (`far_share_at`, which is 0
// for a material that is not smooth): `shading_normal`, turned with distance into the ground's
// normal over a wide area, without the blades. The sun, the sky's light and ambient occlusion all
// take it. Where no plane is fitted (dune sand, rock, wood, a step of several Voxels, a level cut) it is
// `smooth_normal`'s with the blades left out, on the ground under a blade.
//
// There is one `smooth_normal` call, with its arguments chosen first: each call is long to compile.
fn far_normal(hit: Hit, part: f32) -> vec3<f32> {
    if frame.flags.x == 0u || !is_smooth(hit.material) {
        return hit.normal;
    }
    var voxel = hit.voxel >> vec3<u32>(hit.level);
    var face = hit.normal;
    var weight = 1.0;
    var ground: Ground;
    ground.fitted = false;
    if part > 0.0 {
        if takes_ground_plane(hit.material) {
            ground = ground_about(voxel, hit.level);
        }
        if ground.fitted {
            if part >= 1.0 {
                return ground.normal;
            }
        } else if is_blade(hit.material, hit.level) {
            if part > 0.5 {
                voxel = ground.under;
                face = vec3<f32>(ground.up);
                weight = 0.0;
            }
        } else if hit.level < BLADE_LEVELS {
            weight = 1.0 - part;
        }
    }
    let own = smooth_normal(voxel, face, hit.level, weight);
    if ground.fitted {
        return normalize(mix(own, ground.normal, part));
    }
    return own;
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

// The share of the light from `to_sun` that reaches the face of `hit`, as `occluded` has it. With
// `part` 0 the ray leaves the face toward the sun. Else it first rises along the smooth normal
// `normal` and turns to the sun there, and passes through the blades near its start. The rise is
// traced too, so a thin roof or an overhang over the ground is not passed through.
//
// The rise and the way to the sun are two turns of one loop, so that the shader has one copy of the
// shadow walk: each copy is long to compile.
fn sun_seen(ray: Ray, hit: Hit, to_sun: vec3<f32>, normal: vec3<f32>, part: f32, reach_t: f32, max_depth: u32) -> f32 {
    var rise = 0.0;
    var grass = 0.0;
    if part > 0.0 {
        rise = part * far_sun_rise(ray, hit, normal);
        grass = part * FAR_SUN_OVER_GRASS / max(dot(normal, to_sun), FAR_SUN_GRAZING);
    }
    var leg = leave(ray, hit, to_sun);
    var rising = rise > 0.0;
    if rising {
        leg.dir = normal;
    }
    var seen = 1.0;
    loop {
        // The blades along the whole rise are passed.
        // lighting: Sun and shadows
        seen *= occluded(leg, select(reach_t, rise, rising), select(grass, rise, rising), max_depth);
        if !rising || seen <= 0.0 {
            break;
        }
        rising = false;
        leg = advance_ray(leg, rise);
        leg.dir = to_sun;
    }
    return seen;
}
