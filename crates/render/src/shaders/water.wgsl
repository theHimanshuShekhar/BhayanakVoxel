// The water's look at a hit, which both views take from here (#368, docs/water.md, ADR 0014, ADR 0005's
// "Water" row): the animated normal (water_waves.wgsl: the waves, the river's flow, the Fresnel
// term), the shore foam, and the light of a mirror that escapes to the sky. Primary's `shade_pass` and
// the Reference's `radiance` call `water_surface` for the first hit of a camera path and nothing else:
// a later hit on water is an ordinary diffuse surface in both (the first-hit rule, ADR 0005's ledger).
//
// What it does not do is ticket 3b's: the straight-on ray, the depth tint and the traced mirror ray.
// The body is the Material's deep teal; the mirror reads the sky.
//
// Every read of a source of light needs a whole-line `// lighting:` comment (shaders.rs): the sun
// (`frame.sun`) is "Sun and shadows", the sky "Sky and atmosphere", the rest here "Water".

// The id of the water Material (materials.toml, scene.rs's tests): a hit on it is a water surface.
const WATER_MATERIAL = 27u;
// How far from a Voxel of water the foam's test looks for a solid one that is not water, in Voxels
// along the four directions of the surface's plane, and the reach of the foam from a shore in Voxels
// (about 20 cm).
const FOAM_REACH = 4;
// Foam is drawn out to FOAM_END_M metres from the camera, and fades out over the last FOAM_FADE_M of
// it (the smooth normal's 24 to 30 m).
const FOAM_END_M = 30.0;
const FOAM_FADE_M = 6.0;
// A crisp white that sits with the hazy pastel sky.
const FOAM_WHITE = vec3<f32>(0.95, 0.97, 0.98);

// What the first hit on water is shaded with.
struct WaterSurface {
    // The animated normal (the face's where the surface is not an up face).
    normal: vec3<f32>,
    // The mirrored direction of the view about it, kept above the surface and on the face's side, so
    // that it is the direction a ray can leave the face along (`leave`) in either view.
    reflected: vec3<f32>,
    // The share of the light that the surface mirrors, less the foam's (the foam is a diffuse white).
    fresnel: f32,
    // How much of the surface is foam, 0 to 1.
    foam: f32,
}

fn is_water(material: u32) -> bool {
    return material == WATER_MATERIAL;
}

// The Planet's up at the hit's Voxel: away from the centre, which is the origin. Where there is no
// Planet (a flat test scene: no sea radius) it is the face's normal.
fn water_surface_up(hit: Hit) -> vec3<f32> {
    if frame.water_wind.w <= 0.0 {
        return hit.normal;
    }
    let from_centre = vec3<f32>(hit.voxel) + vec3<f32>(0.5);
    return from_centre / max(length(from_centre), 1.0);
}

// How many metres the Voxel is above the sea, for the entry of a water face that has none (`water_read`).
fn water_metres_over_sea(hit: Hit) -> f32 {
    if frame.water_wind.w <= 0.0 {
        return 1.0e6;
    }
    let from_centre = vec3<f32>(hit.voxel) + vec3<f32>(0.5);
    return (length(from_centre) - frame.water_wind.w) / WATER_VOXELS_PER_M;
}

// The shore foam at the water Voxel of `hit`, 0 to 1: how near a solid Voxel that is not water is, in
// the four directions of the surface's plane, at the surface's own level or just under it. The nearest
// one counts, by `FOAM_REACH`, and the foam's edge is broken by the noise, which drifts with the water
// time. Nothing beyond FOAM_END_M, and a fade over the last FOAM_FADE_M. `offset` is the hit's place
// inside its Voxel and `size` the waves' (0 to 1: they widen the foam and swing its swash).
fn water_foam(hit: Hit, up: vec3<f32>, offset: vec3<f32>, size: f32, time: f32) -> f32 {
    let dist_m = hit.t / WATER_VOXELS_PER_M;
    if dist_m >= FOAM_END_M {
        return 0.0;
    }
    let a = water_axis(up);
    let b = (a + 1u) % 3u;
    let c = (a + 2u) % 3u;
    // The Voxel under the surface one: along the axis of the up, the side up points away from.
    var down = vec3<i32>(0);
    down[a] = select(1, -1, up[a] > 0.0);
    // The edge's distance in Voxels (FOAM_REACH + 1: none found).
    var nearest = FOAM_REACH + 1;
    var cache = new_brick_cache();
    for (var k = 1; k <= FOAM_REACH && nearest > FOAM_REACH; k++) {
        for (var side = 0u; side < 4u; side++) {
            var step = vec3<i32>(0);
            step[select(c, b, side < 2u)] = select(k, -k, (side & 1u) == 0u);
            let beside = hit.voxel + step;
            var found = material_at(beside, &cache);
            if found == NO_MATERIAL || found == WATER_MATERIAL {
                found = material_at(beside + down, &cache);
            }
            if found != NO_MATERIAL && found != WATER_MATERIAL {
                nearest = k;
                break;
            }
        }
    }
    if nearest > FOAM_REACH {
        return 0.0;
    }
    // 1 at the edge, down to 0 at the reach, broken up by the noise, which drifts, and widened and
    // narrowed by the swash, which swings with the waves' `size`. Across a switch of the frame's axis the
    // pattern is the mix of the two frames'.
    let edge = 1.0 - f32(nearest - 1) / f32(FOAM_REACH);
    let frames = water_frames(up);
    let p = water_tile_point(hit.voxel, offset, frames.a);
    var noise = water_foam_noise(p, time);
    var scale = water_foam_scale(size, p, time);
    if frames.weight < 1.0 {
        let q = water_tile_point(hit.voxel, offset, frames.a2);
        noise = mix(water_foam_noise(q, time), noise, frames.weight);
        scale = mix(water_foam_scale(size, q, time), scale, frames.weight);
    }
    let line = smoothstep(0.25, 0.6, edge * scale * (0.55 + 0.9 * noise));
    return line * (1.0 - smoothstep(FOAM_END_M - FOAM_FADE_M, FOAM_END_M, dist_m));
}

// The first hit on water, the one function both views take it from: the animated normal (the waves and
// the river's flow at the water time, the wind and the tier's layers), the Fresnel term with the Material's
// index of refraction, the mirrored direction and the foam. `ray` is the ray that found `hit`, whose
// `position` is set. A face that looks down keeps its normal and gets no foam.
fn water_surface(ray: Ray, hit: Hit) -> WaterSurface {
    var surface: WaterSurface;
    surface.normal = hit.normal;
    surface.foam = 0.0;
    let up = water_surface_up(hit);
    // The surface is the Planet's, not the Voxels': a sea on a sphere is a staircase whose risers are
    // side faces, and a riser that kept its face's normal would be a band of another colour. Only a
    // face that looks down (the water seen from under it) keeps the face's.
    let tilt_ok = dot(hit.normal, up) > -0.2;
    let time = frame.water.x;
    if tilt_ok {
        let word = water_read(hit.water, water_metres_over_sea(hit));
        let offset = clamp(hit.position - vec3<f32>(hit.voxel - ray.cell), vec3<f32>(0.0), vec3<f32>(1.0));
        let wind = frame.water_wind.xyz;
        surface.normal = water_normal_at(
            hit.voxel, offset, up, word, time, wind, frame.water_tier.x, hit.t / WATER_VOXELS_PER_M,
        );
        // The wave size is that of the wind on the surface's plane, so it is the same on every arc.
        let size = water_wave_size(length(wind - up * dot(wind, up)), water_calm(word));
        surface.foam = water_foam(hit, up, offset, size, time);
    }
    let ior = materials[hit.material * RECORD_VEC4S + 3u].y;
    var reflected = reflect(ray.dir, surface.normal);
    // The tilted normal can send the mirror below the surface: keep it to the surface's side (the
    // Planet's up, not the face's: a riser of the sea's staircase is a side face), and then to the
    // face's side too, which a ray that leaves the face must be on (`leave`): the one fold both views take.
    let below = dot(reflected, up);
    if below < 0.0 {
        reflected -= 2.0 * below * up;
    }
    let into = dot(reflected, hit.normal);
    if into < 0.0 {
        reflected -= 2.0 * into * hit.normal;
    }
    surface.reflected = reflected;
    surface.fresnel = water_fresnel(ray.dir, surface.normal, ior) * (1.0 - surface.foam);
    return surface;
}

// The body of the water's colour at the surface, with the foam over it: the Material's colour at the
// Voxel, and the foam's white where there is foam.
fn water_body(colour: vec3<f32>, surface: WaterSurface) -> vec3<f32> {
    return mix(colour, FOAM_WHITE, surface.foam);
}

// The sun's disc as a mirror shows it, for the direction `dir`: its radiance where `dir` is inside
// the sun's cone, and zero outside. The disc's own radiance is the sun's light on a surface facing it
// (`sun_radiance`, albedo times it by the cosine) over the solid angle of the disc's cosine mean, so
// that a mirror of the sun and the sun's next-event sample for a diffuse surface add up to the same light.
fn water_sun_disc(dir: vec3<f32>) -> vec3<f32> {
    // lighting: Sun and shadows
    let inside = dot(dir, normalize(frame.sun.xyz)) >= frame.sun.w;
    // lighting: Sun and shadows
    let radiance = frame.sun_radiance.xyz / (2.0 * max(1.0 - frame.sun.w, 1e-6));
    return select(vec3<f32>(0.0), radiance, inside);
}

// What a mirror that finds no surface sees along `dir`: the sky as the water's own surface sees it
// (the table that a bounce ray escaping from the ground reads, `escaped_sky`: the camera's `sky` is the
// sky from the camera's height and up, which are not the mirror's), the stars, and the sun's disc,
// which next-event estimation cannot sample in a mirror's lobe, so the mirror carries it. The key
// light's disc is the sun's by day and the moon's by night, so the moon's own disc is not added: it
// would be counted twice. `sun_seen` is how much of the disc shows (0 to 1: Primary, which casts no
// ray along the mirror, takes the sun's visibility at the surface for it; the Reference, which
// traced the ray, passes 1).
fn water_sky(dir: vec3<f32>, sun_seen: f32) -> vec3<f32> {
    // lighting: Sky and atmosphere
    let sky_light = escaped_sky(dir);
    // lighting: Moon and stars
    let stars = water_night_stars(dir, sky_light);
    return sky_light + stars + water_sun_disc(dir) * sun_seen;
}
