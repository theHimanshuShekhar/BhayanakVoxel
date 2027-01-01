// The sun's rules that the direct light, the bounce light and the Reference share (ADR 0005).
//
// ---- Ground turned from a low sun (#806).
//
// A cube face turned away from the sun casts no shadow ray, though the ground it is a step of may
// face the sun. On a far hillside the Voxels are about a pixel or smaller, and the picture is the
// slope's, not the cubes': it is shaded with the smooth normal. So where the **smooth** normal faces
// the sun and the face does not, the sun is still given, from a ray that first rises along that
// normal over the ground's own steps. It comes in as the Voxels get small on screen, so a near cube
// keeps its shaded side.

// How many output pixels a Voxel of the hit's level covers: none of this at `SLOPE_SUN_NEAR` or
// more, all of it at `SLOPE_SUN_FAR` or fewer.
const SLOPE_SUN_NEAR = 6.0;
const SLOPE_SUN_FAR = 2.0;
// How high over the centre of the hit's Voxel the ray rises along the smooth normal before it turns
// to the sun, in Voxels of the hit's level.
const SLOPE_SUN_LIFT = 2.0;

// How far `landed`, the hit of `ray`, is from the camera, in level 0 Voxels.
fn camera_distance(ray: Ray, landed: Hit) -> f32 {
    return length(vec3<f32>(ray.cell - camera.cell.xyz) + landed.position - camera.origin.xyz);
}

// The share of the sun's cosine on the smooth normal that `hit`, which `ray` found, gets though its
// face is turned from `to_sun`. It is 0 where the face faces the sun (the ordinary rule), for a
// material that is not smooth, for a leaf and for water (which have rules of their own), and where a
// Voxel is large on screen. `frame.jitter.z` is the height of the output image in pixels.
fn slope_sun_share(ray: Ray, hit: Hit, to_sun: vec3<f32>) -> f32 {
    let height = frame.jitter.z;
    if dot(hit.normal, to_sun) > 0.0 || height <= 0.0 || !is_smooth(hit.material)
        || transmission(hit.material) > 0.0 || is_water(hit.material) {
        return 0.0;
    }
    let far = max(camera_distance(ray, hit) * 2.0 * camera.params.x, 1e-6);
    let pixels = f32(1u << hit.level) * height / far;
    return 1.0 - smoothstep(SLOPE_SUN_FAR, SLOPE_SUN_NEAR, pixels);
}

// How far along the smooth normal `normal` the sun ray of such a hit rises before it turns to the
// sun: from the face, up to `SLOPE_SUN_LIFT` Voxels of the hit's level over the centre of its Voxel,
// so that it starts over the ground's own steps whatever point of the face it left.
fn slope_sun_rise(ray: Ray, hit: Hit, normal: vec3<f32>) -> f32 {
    let size = f32(1u << hit.level);
    let corner = (hit.voxel >> vec3<u32>(hit.level)) << vec3<u32>(hit.level);
    let over = dot(hit.position - vec3<f32>(corner - ray.cell) - vec3<f32>(0.5 * size), normal);
    return max(SLOPE_SUN_LIFT * size - over, 0.0);
}

// The share of the light from `to_sun` that reaches the face of `hit`, as `occluded` has it. With
// `rise` 0 the ray leaves the face toward the sun. Else it first goes `rise` along `lift` and turns
// to the sun there. The rise is traced too, so a thin roof or an overhang over the ground is not
// passed through.
fn sun_seen(ray: Ray, hit: Hit, to_sun: vec3<f32>, lift: vec3<f32>, rise: f32, reach_t: f32, max_depth: u32) -> f32 {
    var leg = leave(ray, hit, to_sun);
    var seen = 1.0;
    let legs = select(1u, 2u, rise > 0.0);
    for (var k = 0u; k < legs && seen > 0.0; k++) {
        let rising = k + 1u < legs;
        if rising {
            leg.dir = lift;
        }
        // lighting: Sun and shadows
        seen *= occluded(leg, select(reach_t, rise, rising), max_depth);
        if rising {
            leg = advance_ray(leg, rise);
            leg.dir = to_sun;
        }
    }
    return seen;
}
