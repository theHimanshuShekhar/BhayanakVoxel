// Primary's global illumination (#54, ADR 0005, "Bounce light" and "Emissive Voxels"): the light
// that reaches each pixel's surface from everything but the sun's own shadow ray (`shadows`' job):
// one bounce found by a ray through `trace()`, the emissive Voxels' own light, and from the bounce's
// landing on, the radiance cache (cache.wgsl) in place of every bounce after it. `gi_trace` writes
// it as the incident light on the pixel's surface, a multiple of the surface's colour, which
// `shade_pass` multiplies by the colour as it does the sun's; cache.wgsl's `gi_resolve` runs after
// it in the same pass.
//
// For each pixel with a surface:
//   * one emitter sample (the Reference's `sample_emitter`, from the scene's light tree of
//     emitters), which counts where the first thing along it is that emitter;
//   * one bounce ray, cosine-weighted about the shading normal as the Reference's first bounce is.
//     Where it lands: on nothing, the sky as a surface sees it (`escaped_sky`); on an emitter,
//     its light, shared with the emitter sample by the balance heuristic if the light tree holds
//     that emitter, as the Reference shares it, so that no sample's value passes the lamp's own
//     light (the sample alone counts where no bounce ray reaches: behind foliage, on a leaf's far
//     side, past the reach of these rays); on a surface, the light the cache has
//     there times its colour. Where the cache has nothing there yet, or has a cell that no one has
//     fed for a while, the pixel works out the landing's light itself (`gi_fill`: the sun, an
//     emitter sample and one more bounce, read from the cache, or walked on from where the cache
//     has nothing: `gi_walk`) and adds it to the cache. The
//     sample that the pixel took of its own surface is added to the cache too, for one pixel in
//     sixteen (the cell's light is then the mean of a surface's pixels), so that the cache is
//     fed from what the camera sees, and the contention of the adds stays bounded.
// Nothing is kept from a frame but the cache; the noise of a pixel's sample is the upscaler's to
// average, as it is with the sun's two rays.
//
// **The bounce stays diffuse (#404).** The one bounce ray here is cosine-weighted about the shading
// normal for every surface, glossy ones included; a glossy Material's specular reflection is not
// followed by this bounce: `shade.wgsl`'s `glossy_sun` and `glossy_indirect` add the highlight and
// the environment (the `specular` pass's mirror ray for polished surfaces on a tier that traces one,
// else the sky along the mirror, as far as the cell sees it, and the incident light), and `shade` weights the diffuse part by
// `1 - metalness`. That is a stated bias: the Reference follows the combined diffuse/GI-specular
// lobe exactly (ADR 0005, "Glossy reflections"), while Primary's diffuse GI ignores that a glossy
// dielectric's diffuse lobe is partly shadowed by its specular one and its glossy bounce replaces
// the diffuse bounce's geometry; the convergence phase's `glossy` view measures the gap.
//
// **One pixel in four.** `gi_trace` runs for one pixel of every 2 x 2 block, a different one of the
// four each frame (`gi_lattice_offset`), as a dispatch of a quarter of the size, so that the warps
// are full of pixels that trace: the rays of a bounce are the incoherent ones, and a pixel's
// sample costs what a primary ray does and more. `shade_pass` fills in the other three from the
// lattice's samples round them (`gi_reconstruct`: a bilinear weight of the four nearest, kept to
// those on the pixel's surface: the same face, and within a few voxels of its plane), so that the
// frame's light is as smooth as a sample a pixel is a blur of four. The four frames cover every
// pixel, and the upscaler averages them in time as it does the noise.

@group(1) @binding(20) var gi_out: texture_storage_2d<rgba16float, write>;
@group(1) @binding(21) var gi_light: texture_2d<f32>;
// The frame's samples of the two noisy signals at every pixel, written by `gi_samples` for the
// denoiser (denoise.wgsl): the incident light of `gi_reconstruct` in xyz, the sun's weight in w.
@group(1) @binding(22) var samples_out: texture_storage_2d<rgba32float, write>;

// The scramble of Primary's GI samples: a number of its own, so that they do not follow the sun's
// or the Reference's.
const GI_SEED = 0x61490054u;
// The groups of the Owen-scrambled Sobol sequence (sampling.wgsl) the samples are taken from, a
// group for each: the pixel's bounce, the pixel's emitter, the landing's bounce and sun, the
// landing's emitter. The sample index is the frame's number, so the frames stratify one another.
const GI_GROUP_BOUNCE = 2u;
const GI_GROUP_EMITTER = 3u;
const GI_GROUP_FILL = 4u;
const GI_GROUP_FILL_EMITTER = 5u;
// One pixel in this many adds its own sample to the cache, and one reader in this many of a cell
// that has not been fed for REFRESH_AGE frames adds a fresh sample of it (more of them for the
// cells round an Edit, in the frames after it: `cache_boosted`).
// (Of the pixels that trace, a quarter of all: the steady counts of a frame are the half of what they
// were when every pixel traced, and the counts round an Edit the same as they were.)
const GI_FEED_ONE_IN = 8u;
const GI_REFRESH_ONE_IN = 16u;
const GI_REFRESH_ONE_IN_AFTER_EDIT = 2u;
// How far a bounce ray looks is `frame.gi_reach.x`, in voxels (the machine's reach, #406: 820 m on
// the low end's compute tracer, 1.6 km on a mid machine and 3.3 km at the ceiling; what is further
// is not found, and the bounce goes to the sky). The bounces are the long incoherent rays of the
// frame, and on the full-size Planet a ray that finds nothing would otherwise walk every one of its
// levels to the horizon. Keep in step with the ledger in ADR 0005 ("Bounce light").
// How far the sun's ray at a landing looks (`gi_sun`), along the ray, in voxels (3.3 km): as far as
// the bounce's ceiling and not moved by the machine, because a sun ray that stops early is open and
// lights the whole sun, not a thousandth of it (a ridge 150 m high at 10 degrees of sun casts 850 m
// of shadow). It is not further because each doubling of the reach costs the `gi` pass about 0.1 ms
// of its mean and 0.5 ms of its p99 on the 4090 (13 km measured +0.4 to +0.5 ms and +1.8 to
// +2.1 ms, over the gates of 1.5 and 3.0): the owner's decision of 2026-11-21. What a blocker
// further than this shades is lit as if open **in the cache's cells only** (the bounce light in the
// shadow of a range more than 3.3 km off comes out a few percent too bright); the `shadows` pass
// casts its rays with no reach, so the direct sun there is right. Keep in step with ADR 0005
// ("Bounce light").
const GI_SUN_REACH = 65536.0;

// The ray that a bounce from `hit` leaves along: cosine-weighted about `normal`, and mirrored about
// the geometric face when the smooth normal tilts it below, as the Reference's is.
fn gi_bounce(ray: Ray, hit: Hit, normal: vec3<f32>, u: vec2<f32>) -> Ray {
    var dir = cosine_hemisphere(normal, u);
    let below = dot(dir, hit.normal);
    if below < 0.0 {
        dir -= 2.0 * below * hit.normal;
    }
    return leave(ray, hit, dir);
}

// The light of the emitter that one sample of the light tree found from `hit`, as incident light:
// its emission times the bounce's density of the direction over that density and the one it was
// chosen with (the balance heuristic), if the first opaque thing the ray finds is that emitter
// through any foliage on the way (#402). Where no bounce ray can find the emitter the sample counts
// it alone.
fn gi_emitters(ray: Ray, hit: Hit, normal: vec3<f32>, u: vec4<f32>) -> vec3<f32> {
    if frame.light.z == 0u {
        return vec3<f32>(0.0);
    }
    let lamp = sample_emitter(leave(ray, hit, hit.normal), hit.voxel, u);
    // lighting: Leaf translucency
    let leaf = transmission(hit.material) > 0.0;
    var toward = 0.0;
    if dot(lamp.dir, hit.normal) > 0.0 {
        toward = bounce_pdf(normal, hit.normal, lamp.dir);
    } else if leaf {
        // The diffuse transmission lobe: the far side's cosine over pi, as the Reference's sample.
        // lighting: Leaf translucency
        toward = leaf_lobe(normal, hit.normal, lamp.dir, leaf) / PI;
    }
    if lamp.pdf <= 0.0 || toward <= 0.0 {
        return vec3<f32>(0.0);
    }
    let shadow = leave(ray, hit, lamp.dir);
    // lighting: Leaf translucency
    let seen = trace_through(shadow, 3.4e38, frame.gi.w);
    if seen.hit.hit && hit_in_box(shadow, seen.hit, emitter_box(lamp.box)) {
        // A bounce ray goes above the face only, stops at foliage and reaches no further than
        // Primary's rays do.
        // lighting: Leaf translucency
        let alone = dot(lamp.dir, hit.normal) <= 0.0 || seen.crossed > 0u
            || seen.hit.t > frame.gi_reach.x;
        let weight = select(toward / (toward + lamp.pdf), toward / lamp.pdf, alone);
        // lighting: Emissive Voxels
        return emission(lamp.material) * weight * seen.transmittance;
    }
    return vec3<f32>(0.0);
}

// The sun's light at `hit` as one shadow ray towards a point of its disc: as `shadows` weighs it,
// with a foliage Material's diffuse transmission lobe and foliage pass-through (#402). The leaf's
// side is chosen for the sampled sun direction, as `shadows` and the Reference do.
fn gi_sun(ray: Ray, hit: Hit, u: vec2<f32>) -> vec3<f32> {
    // lighting: Sun and shadows
    let sun_dir = normalize(frame.sun.xyz);
    // lighting: Leaf translucency
    let leaf = transmission(hit.material) > 0.0;
    // lighting: Sun and shadows
    let to_sun = sample_cone(frame.sun.xyz, frame.sun.w, u);
    // The opaque path keeps its centre cosine (what the GI goldens and FLIP were measured with);
    // a leaf uses the diffuse transmission lobe's side for this sampled direction.
    // lighting: Leaf translucency
    // lighting: Sun and shadows
    let lobe = select(
        max(dot(hit.normal, sun_dir), 0.0),
        leaf_lobe(hit.normal, hit.normal, to_sun, true),
        leaf,
    );
    // The opaque path also requires the sampled direction to be in front of the face, as before.
    if lobe <= 0.0 || (!leaf && dot(hit.normal, to_sun) <= 0.0) {
        return vec3<f32>(0.0);
    }
    // lighting: Leaf translucency
    let vis = occluded(leave(ray, hit, to_sun), GI_SUN_REACH, frame.gi.w);
    if vis > 0.0 {
        // The clouds over the landing take their share of the sun, as they do at the pixels.
        // lighting: Clouds
        let through = cloud_shadow_at(cloud_shadow_landing(ray, hit)).x;
        // lighting: Sun and shadows
        return frame.sun_radiance.xyz * lobe * through * vis;
    }
    return vec3<f32>(0.0);
}

// The emitted light of `landed`, which a bounce ray (`ray`) found from the surface of `voxel` with
// shading normal `normal` and face `face`: all of it, unless the emitter is one that the light
// tree's sample could choose, and then the bounce's share of the two by the balance heuristic.
fn gi_emitted(ray: Ray, landed: Hit, voxel: vec3<i32>, normal: vec3<f32>, face: vec3<f32>) -> vec3<f32> {
    // lighting: Emissive Voxels
    let light = emission(landed.material) * f32(frame.light.z);
    if any(light > vec3<f32>(0.0)) {
        let listed = emitter_hit_pdf(ray, landed, voxel);
        if listed > 0.0 {
            let bounce = bounce_pdf(normal, face, ray.dir);
            return light * (bounce / (bounce + listed));
        }
    }
    return light;
}

// How far `landed`, the hit of `ray`, is from the camera, in voxels: what its cell's size is
// chosen by.
fn gi_distance(ray: Ray, landed: Hit) -> f32 {
    return length(vec3<f32>(ray.cell - camera.cell.xyz) + landed.position - camera.origin.xyz);
}

// The most surfaces past the first landing that `gi_walk` goes over, and the number of them it
// takes before the roulette may end it.
const GI_WALK_MAX = 8u;
const GI_WALK_SURE = 2u;
const GI_WALK_SEED = 0x9e3779b9u;

// The light incident on `start`, a surface the ray `came` landed on that the cache has no cell for: a
// path of its own, which takes the sun, an emitter and the sky at each surface it goes over, until
// it lands on one the cache knows. Only visible surfaces and the landings of their bounces get
// cells, so to count an unknown one as dark loses every light that arrives by more bounces than
// those (most of a cave's daylight, #489). No cell is added for a surface of the path: nothing
// would feed it.
fn gi_walk(came: Ray, start: Hit, pixel_seed: u32) -> vec3<f32> {
    let n = frame.gi.x;
    var ray = came;
    var hit = start;
    var total = vec3<f32>(0.0);
    var through = vec3<f32>(1.0);
    for (var k = 0u; k < GI_WALK_MAX; k++) {
        let seed = pixel_seed ^ (GI_WALK_SEED * (k + 1u));
        let g = sample_group(seed, n, GI_GROUP_FILL, false);
        let lamps = sample_group(seed, n, GI_GROUP_FILL_EMITTER, false);
        total += through * (gi_sun(ray, hit, g.zw) + gi_emitters(ray, hit, hit.normal, lamps));
        let next = gi_bounce(ray, hit, hit.normal, g.xy);
        // lighting: Bounce light
        let landed = trace_within(next, frame.gi_reach.x);
        if !landed.hit {
            // lighting: Clouds
            let dim = cloud_sky_dim(cloud_shadow_at(cloud_shadow_landing(ray, hit)).y);
            // lighting: Sky and atmosphere
            total += through * escaped_sky(next.dir) * dim;
            break;
        }
        total += through * gi_emitted(next, landed, hit.voxel, hit.normal, hit.normal);
        // lighting: Per-Voxel colour variation
        let albedo = surface_albedo(landed, false);
        through *= albedo;
        // lighting: Bounce light
        let cell = cache_incident(landed.voxel, landed.normal, gi_distance(next, landed));
        if cell.known {
            total += through * cell.light;
            break;
        }
        // Russian roulette by the last surface's brightest channel: a path of dark rock ends soon,
        // one over snow goes on.
        if k >= GI_WALK_SURE {
            let keep = min(max(albedo.r, max(albedo.g, albedo.b)), 1.0);
            if unit_f32(pixel_hash(vec2<u32>(seed, n), GI_SEED)) >= keep {
                break;
            }
            through /= keep;
        }
        ray = next;
        hit = landed;
    }
    return total;
}

// One sample of the light incident on the surface `hit` that a bounce ray landed on: the sun, an
// emitter, and one more bounce that reads the cache where it lands, or walks on from there
// (`gi_walk`) if the cache has nothing yet. This is what the cache's cells are made of.
fn gi_fill(ray: Ray, hit: Hit, pixel_seed: u32) -> CacheSample {
    let n = frame.gi.x;
    let g = sample_group(pixel_seed, n, GI_GROUP_FILL, false);
    let sun = gi_sun(ray, hit, g.zw);
    var light = gi_emitters(ray, hit, hit.normal, sample_group(pixel_seed, n, GI_GROUP_FILL_EMITTER, false));
    let next = gi_bounce(ray, hit, hit.normal, g.xy);
    // lighting: Bounce light
    let landed = trace_within(next, frame.gi_reach.x);
    if !landed.hit {
        // The sky's light at the landing, less what the clouds over it take (once: the cell holds
        // it dimmed, and nothing dims it again).
        // lighting: Clouds
        let dim = cloud_sky_dim(cloud_shadow_at(cloud_shadow_landing(ray, hit)).y);
        // lighting: Sky and atmosphere
        return CacheSample(sun + light + escaped_sky(next.dir) * dim, light, true);
    }
    light += gi_emitted(next, landed, hit.voxel, hit.normal, hit.normal);
    // lighting: Bounce light
    let cell = cache_incident(landed.voxel, landed.normal, gi_distance(next, landed));
    var beyond = cell.light;
    if !cell.known {
        beyond = gi_walk(next, landed, pixel_seed);
    }
    // lighting: Per-Voxel colour variation
    light += surface_albedo(landed, false) * beyond;
    return CacheSample(sun + light, light, false);
}

// The light incident on the pixel's surface from the emitters, one bounce and the cache: one sample.
// The bounce's direction is one sequence for every pixel, turned by the blue noise of `texel`
// (`gi_noise_texel`); the rest of the sample's numbers are the pixel's own.
fn gi_gather(ray: Ray, hit: Hit, normal: vec3<f32>, pixel_seed: u32, texel: vec2<u32>) -> CacheSample {
    let n = frame.gi.x;
    var light = gi_emitters(ray, hit, normal, sample_group(pixel_seed, n, GI_GROUP_EMITTER, false));
    let turned = sample_group(pcg(GI_SEED), n, GI_GROUP_BOUNCE, false).xy + blue_noise(texel);
    let next = gi_bounce(ray, hit, normal, fract(turned));
    // lighting: Bounce light
    let landed = trace_within(next, frame.gi_reach.x);
    if !landed.hit {
        // The sky's light at the pixel's surface, less what the clouds over it take: once, here,
        // and not on the emitters' light or the bounce's, which are not the sky's.
        // lighting: Clouds
        let dim = cloud_sky_dim(cloud_shadow_at(cloud_shadow_place(ray, hit)).y);
        // lighting: Sky and atmosphere
        return CacheSample(light + escaped_sky(next.dir) * dim, light, true);
    }
    light += gi_emitted(next, landed, hit.voxel, normal, hit.normal);
    // lighting: Bounce light
    let cell = cache_incident(landed.voxel, landed.normal, gi_distance(next, landed));
    var incident = cell.light;
    // A cell that is not there yet is worked out here and added; one that is there and has not been
    // fed for a while is added to now and then, by a reader in a few dozen, so that it follows the
    // scene even when nothing the camera sees feeds it.
    let every = select(GI_REFRESH_ONE_IN, GI_REFRESH_ONE_IN_AFTER_EDIT, cell.boosted);
    let chosen = pixel_hash(vec2<u32>(pixel_seed, n), GI_SEED) % every == 0u;
    if !cell.known || (cell.age > REFRESH_AGE && chosen) {
        let fresh = gi_fill(next, landed, pixel_seed);
        cache_add(cell, fresh);
        if !cell.known {
            incident = fresh.light;
        }
    }
    // lighting: Per-Voxel colour variation
    let gathered = light + surface_albedo(landed, false) * incident;
    return CacheSample(gathered, gathered, false);
}

// Which pixel of each 2 x 2 block traces in frame `n`: the four in turn, in an order that puts
// the diagonal one after the first (so that two frames in a row cover a checkerboard).
fn gi_lattice_offset(n: u32) -> vec2<u32> {
    let k = n & 3u;
    return vec2<u32>(select(0u, 1u, k == 1u || k == 2u), select(0u, 1u, k == 1u || k == 3u));
}

// More rays where the camera is near (#489): beyond its lattice pixel, a 2 x 2 block traces up to
// `frame.gi_reach.z` of its pixels a frame, where a Voxel is two pixels or more (`footprint`, Voxels
// a pixel, at most this). Far surfaces keep the one.
const GI_NEAR_FOOTPRINT = 0.5;

fn gi_footprint(hit: Hit, size: vec2<u32>) -> f32 {
    return hit.t * 2.0 * camera.params.x / f32(size.y);
}

// Which frame of the four of `gi_lattice_offset` pixel `id` is the lattice's in.
fn gi_lattice_index(id: vec2<u32>) -> u32 {
    let o = id & vec2<u32>(1u);
    return select(select(0u, 3u, o.y == 1u), select(2u, 1u, o.y == 1u), o.x == 1u);
}

// Whether `gi_trace` traces pixel `id` (of `hit`) this frame: the block's lattice pixel always, and
// the next `rays - 1` of the lattice's order where the surface is near. `dispatch_gi` runs a layer
// of blocks for each.
fn gi_traced(id: vec2<u32>, hit: Hit, size: vec2<u32>) -> bool {
    let layer = (gi_lattice_index(id) - frame.gi.x) & 3u;
    return layer == 0u
        || (layer < u32(frame.gi_reach.z) && hit.hit && gi_footprint(hit, size) <= GI_NEAR_FOOTPRINT);
}

// Where in the blue-noise tile `pixel` reads. Where its block traces every pixel, its own place;
// elsewhere each of the four lattices reads a quarter of the tile of its own, so that the lattice
// a frame traces is blue by itself and not every other texel of a blue tile.
fn gi_noise_texel(pixel: vec2<u32>, hit: Hit, size: vec2<u32>) -> vec2<u32> {
    if frame.gi_reach.z >= 4.0 && gi_footprint(hit, size) <= GI_NEAR_FOOTPRINT {
        return pixel;
    }
    return pixel / 2u + (pixel & vec2<u32>(1u)) * 32u;
}

// The normal that a pixel's light is gathered about: the smooth one where the normals pass made one,
// else the face's.
fn gi_normal(pixel: vec2<u32>, hit: Hit) -> vec3<f32> {
    let smoothed = textureLoad(shading_normals, pixel, 0);
    if frame.flags.x != 0u && smoothed.w > 0.5 {
        return smoothed.xyz;
    }
    return hit.normal;
}

// The bounce light at `at` as `gi_gather` left it, which may be some frames old: the scale it was
// stored with is in its w, so that a change of the pre-exposure since (#488) does not touch it.
fn gi_light_at(at: vec2<u32>) -> vec3<f32> {
    // lighting: bounce light
    let stored = textureLoad(gi_light, at, 0);
    return stored.xyz / max(stored.w, 1.0);
}

// The light of the pixel `id` of `hit`, from the samples that `gi_trace` wrote this frame: its own
// where it was traced (`gi_traced`), else the
// bilinear mean of the lattice's four points round it, of those on its surface (the point's normal
// is the pixel's, the smooth one, so that the faces of a rough ground are one surface, and it is
// within a few voxels of the pixel's plane: a sample from across an edge is not its light). If none
// is, the nearest in plane distance of the ones that hit anything.
fn gi_reconstruct(id: vec2<u32>, hit: Hit, size: vec2<u32>) -> vec3<f32> {
    if gi_traced(id, hit, size) {
        // lighting: Bounce light
        return gi_light_at(id);
    }
    let normal = gi_normal(id, hit);
    let offset = vec2<i32>(gi_lattice_offset(frame.gi.x));
    let rel = vec2<i32>(id) - offset;
    let base = rel >> vec2<u32>(1u);
    let frac = vec2<f32>(rel - (base << vec2<u32>(1u))) * 0.5;
    // Within a few voxels of the plane, and a little more the farther the pixel is (its footprint
    // grows with the distance): the voxel's own quantisation and a rough ground, not a second
    // surface behind an edge.
    let footprint = gi_footprint(hit, size);
    let tolerance = 2.0 + 2.0 * footprint;
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    var nearest = vec3<f32>(0.0);
    var nearest_plane = 1.0e30;
    for (var k = 0u; k < 4u; k++) {
        let dx = k & 1u;
        let dy = k >> 1u;
        let weight = select(1.0 - frac.x, frac.x, dx == 1u) * select(1.0 - frac.y, frac.y, dy == 1u);
        if weight <= 0.0 {
            continue;
        }
        let at = (base + vec2<i32>(i32(dx), i32(dy))) * 2 + offset;
        if any(at < vec2<i32>(0)) || any(at >= vec2<i32>(size)) {
            continue;
        }
        let other = load_hit(vec2<u32>(at));
        if !other.hit {
            continue;
        }
        // lighting: Bounce light
        let light = gi_light_at(vec2<u32>(at));
        let plane = abs(dot(normal, vec3<f32>(other.voxel - hit.voxel)));
        if plane < nearest_plane {
            nearest_plane = plane;
            nearest = light;
        }
        if dot(gi_normal(vec2<u32>(at), other), normal) > 0.85 && plane <= tolerance {
            sum += weight * light;
            total += weight;
        }
    }
    if total > 0.0 {
        return sum / total;
    }
    // None of the four is on the pixel's surface. The nearest that hit anything, if any did; and
    // if there was none (a pixel of a thin feature against the sky: the four are sky), the pixel's
    // own light of the last frame it was traced in, which is at most three frames old.
    if nearest_plane < 1.0e30 {
        return nearest;
    }
    // Just after a jump of the light that is the old light's (#509): none, as on a first frame.
    if frame.gi_reach.y > 0.0 {
        return vec3<f32>(0.0);
    }
    // lighting: Bounce light
    return gi_light_at(id);
}

// The frame's samples at every pixel, for the denoiser: the incident light the lattice's samples give
// the pixel (`gi_reconstruct`) and the sun's weight there (`shadows`), both before the surface's colour
// multiplies them. (A pixel with no surface has none of either.)
@compute @workgroup_size(8, 8)
fn gi_samples(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(gbuffer);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let hit = load_hit(id.xy);
    var light = vec4<f32>(0.0);
    if hit.hit {
        // lighting: Bounce light
        let gi = gi_reconstruct(id.xy, hit, size);
        // lighting: Sun and shadows
        let sun = textureLoad(sun_weights, id.xy, 0).x;
        // Finite and in what a half float holds (the filter's textures are halves): a sample that is
        // not is dropped, not carried on in the history for as long as it lasts.
        light = vec4<f32>(select(vec3<f32>(0.0), min(gi, vec3<f32>(60000.0)), gi == gi), sun);
    }
    textureStore(samples_out, id.xy, light);
}

@compute @workgroup_size(8, 8)
fn gi_trace(@builtin(global_invocation_id) block: vec3<u32>) {
    let size = textureDimensions(gbuffer);
    // Layer 0 is the block's lattice pixel; each layer after it is the next pixel of the lattice's
    // order, traced only where the camera is near (`gi_traced`).
    let id = vec3<u32>(block.xy * 2u + gi_lattice_offset(frame.gi.x + block.z), 0u);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    var gi = vec3<f32>(0.0);
    var hit = load_hit(id.xy);
    if !gi_traced(id.xy, hit, size) {
        return;
    }
    // Only with the cache's GI: the sun-and-sky-only view has none, and the bench's flat-ambient
    // baseline has its constant in `shade` instead.
    if hit.hit && frame.light.y == 1u {
        let ray = camera_ray(id.xy, size, frame.jitter.xy);
        hit.position = ray.origin + ray.dir * hit.t;
        var normal = hit.normal;
        let smoothed = textureLoad(shading_normals, id.xy, 0);
        if frame.flags.x != 0u && smoothed.w > 0.5 {
            normal = smoothed.xyz;
        }
        let pixel_seed = pixel_hash(id.xy, GI_SEED);
        let gathered = gi_gather(ray, hit, normal, pixel_seed, gi_noise_texel(id.xy, hit, size));
        gi = gathered.light;
        // The cache is fed by the lattice pixels alone: how much of its light comes from what is
        // on screen does not depend on the ray count.
        if block.z == 0u && pixel_hash(id.xy, GI_SEED ^ frame.gi.x) % GI_FEED_ONE_IN == 0u {
            // The surface's own sample, with the sun's light there as `shadows` found it, is what
            // the cell holds.
            // The clouds over the surface take their share of the key light; `gi` has the sky's
            // share taken already, where its rays escaped.
            // lighting: Clouds
            let through = cloud_shadow_at(cloud_shadow_place(ray, hit)).x;
            // lighting: Sun and shadows
            // lighting: Clouds
            let incident = gi + frame.sun_radiance.xyz * textureLoad(sun_weights, id.xy, 0).x * through;
            // lighting: Bounce light
            let own = cache_incident(hit.voxel, hit.normal, hit.t);
            cache_add(own, CacheSample(incident, gathered.surfaces, gathered.escaped));
        }
    }
    textureStore(gi_out, id.xy, vec4<f32>(to_stored(gi), frame.pre_exposure.x));
}
