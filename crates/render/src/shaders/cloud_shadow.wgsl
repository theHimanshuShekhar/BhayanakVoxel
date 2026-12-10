// The cloud shadows as the lit image's kernels read them (#336, slice 1b of docs/clouds.md; ADR
// 0013): the Beer shadow map that the clouds' pass fills (clouds.wgsl, `shadow_fill`; the geometry is
// cloud_shadow.rs's `Geometry`) and the two things a place takes from it: how much of the key light
// the clouds over it let through, and how much of the sky's light they take. Joined after the cache
// and before `shade_pass` and `gi_trace`, which apply them (the sun's weight after the denoiser, so
// that the denoiser never sees a cloud's shadow, and the light that feeds the radiance cache).
//
// With no map (the clouds are off, or the first generation is not filled yet) the uniform's flag is 0
// and a place is lit: (1, 0), bit for bit what the lit image was before there were clouds.

struct CloudShadowU {
    // The camera in the Planet's frame, in metres (the lit image's kernels find a hit's place from
    // it), and 1 in w where there is a map to read.
    cam: vec4<f32>,
    // The unit vector towards the key light and the map's size in texels.
    light: vec4<f32>,
    // The plane's right and up, and the cascades.
    right: vec4<f32>,
    // And the share of the sky's light that a place under a cloud thick enough loses in w.
    up: vec4<f32>,
    // Each cascade's centre in the plane's coordinates and its half side in metres.
    casc: array<vec4<f32>, 4>,
    // The Planet's radius in metres in x: a place whose line to the key light crosses the Planet
    // has no cloud over it to count.
    planet: vec4<f32>,
}

@group(1) @binding(28) var<uniform> cloud_shadow_u: CloudShadowU;
@group(1) @binding(29) var cloud_shadow_map: texture_2d_array<f32>;

// The optical depth over a place at `depth` (its `dot(p, light)`) from a texel: the clouds between it
// and the light (cloud_shadow.rs, `beer_od`).
fn cloud_shadow_texel_od(c: u32, x: i32, y: i32, size: i32, depth: f32) -> f32 {
    let s = textureLoad(cloud_shadow_map, vec2<i32>(clamp(x, 0, size - 1), clamp(y, 0, size - 1)), i32(c), 0);
    return min(s.z, s.y * max(s.x - depth, 0.0));
}

// The key light a place gets through one cascade, and the optical depth over it, each blended over
// the four texels round it (the light that gets through, not the depth, so that an edge between a
// cloud and a gap is a soft one and not a stair).
fn cloud_shadow_cascade(c: u32, a: f32, b: f32, depth: f32) -> vec2<f32> {
    let cs = cloud_shadow_u.casc[c];
    let size = i32(cloud_shadow_u.light.w);
    let f = (vec2<f32>(a - cs.x, b - cs.y) / cs.z * 0.5 + 0.5) * f32(size) - 0.5;
    let i0 = vec2<i32>(floor(f));
    let fr = f - floor(f);
    var through = 0.0;
    var od = 0.0;
    for (var k = 0u; k < 4u; k++) {
        let o = vec2<i32>(i32(k & 1u), i32(k >> 1u));
        let w = select(1.0 - fr.x, fr.x, o.x == 1) * select(1.0 - fr.y, fr.y, o.y == 1);
        let e = cloud_shadow_texel_od(c, i0.x + o.x, i0.y + o.y, size, depth);
        through += w * exp(-e);
        od += w * e;
    }
    return vec2<f32>(through, od);
}

// Whether the Planet is between `p` and the key light: the place is on the night side of the
// plane through the Planet's centre, and the line to the light passes inside the Planet's radius.
// The map's fill stores only the clouds on the light's side of the plane (`t_in > 0`), so what it
// holds for such a place is the far hemisphere's clouds, which are nothing to it. (On a moonless
// night the key light falls back to the sun, below the horizon: the sun's weight there is 0 and the
// sky's light is not dimmed by clouds a Planet away.)
fn cloud_light_is_behind_planet(p: vec3<f32>) -> bool {
    let depth = dot(p, cloud_shadow_u.light.xyz);
    let r = cloud_shadow_u.planet.x;
    return depth < 0.0 && dot(p, p) - depth * depth < r * r;
}

// The cloud shadow over `p` (in the Planet's frame, metres): how much of the key light gets through
// (x, 1 where nothing is in the way) and the optical depth over it (y). The finest cascade that has
// the place is read, and near a cascade's edge it is blended into the next, the outermost into
// nothing, so that no cascade has an edge you can see. A place with the Planet between it and the
// light has (1, 0).
fn cloud_shadow_at(p: vec3<f32>) -> vec2<f32> {
    if cloud_shadow_u.cam.w < 0.5 || cloud_light_is_behind_planet(p) {
        return vec2<f32>(1.0, 0.0);
    }
    let a = dot(p, cloud_shadow_u.right.xyz);
    let b = dot(p, cloud_shadow_u.up.xyz);
    let depth = dot(p, cloud_shadow_u.light.xyz);
    let count = u32(cloud_shadow_u.right.w);
    var out = vec2<f32>(1.0, 0.0);
    // From the coarsest in: each finer cascade is blended over what the coarser gave.
    for (var j = 0u; j < count; j++) {
        let c = count - 1u - j;
        let cs = cloud_shadow_u.casc[c];
        let edge = max(abs(a - cs.x), abs(b - cs.y)) / cs.z;
        if edge >= 1.0 {
            continue;
        }
        out = mix(out, cloud_shadow_cascade(c, a, b, depth), 1.0 - smoothstep(0.85, 1.0, edge));
    }
    return out;
}

// What share of the sky's light a place keeps under `od` of cloud over it (the key light's way
// through): all of it in a gap, and the sky's strength less at most (`up.w`) under thick cloud.
// It is for the sky's light only: where a bounce ray escapes to the sky table. Emitters and the
// sun's bounce are not the sky's, and the cache holds light that was dimmed once, at its source.
fn cloud_sky_dim(od: f32) -> f32 {
    return 1.0 - cloud_shadow_u.up.w * (1.0 - exp(-0.35 * od));
}

// A hit's place in the Planet's frame, in metres: the camera's, and the hit's distance along its ray.
fn cloud_shadow_place(ray: Ray, hit: Hit) -> vec3<f32> {
    return cloud_shadow_u.cam.xyz + ray.dir * (hit.t / AIR_VOXELS_PER_METRE);
}

// A hit that a bounce ray landed on: the camera's place and the hit's offset from it (in Voxels, as
// `gi_distance` has it) in metres.
fn cloud_shadow_landing(ray: Ray, hit: Hit) -> vec3<f32> {
    let offset = vec3<f32>(ray.cell - camera.cell.xyz) + hit.position - camera.origin.xyz;
    return cloud_shadow_u.cam.xyz + offset / AIR_VOXELS_PER_METRE;
}
