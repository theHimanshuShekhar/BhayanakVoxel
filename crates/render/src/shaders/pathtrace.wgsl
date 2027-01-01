// The Reference view's path tracer: the unbiased estimate of the light in the world that the
// Primary view is measured against (ADR 0005, whose rules this follows). Each dispatch adds a
// batch of samples per pixel (one, unless the still-frame policy asks for more) to a running
// mean in `accum`, and shows the mean.
//
// A sample follows a path from the camera. At every hit it:
//   - adds the light the Material itself gives off;
//   - adds the sun's light, by next-event estimation: a shadow ray to a random point on the sun's
//     disc, which counts if nothing is in the way;
//   - for a non-water Material with a glossy lobe (#404), weights the sun, the sky's and the
//     emitters' next-event samples against the combined diffuse/GGX BSDF (`specular.wgsl`), and
//     samples that BSDF (a lobe coin, a half-vector sample and the face fold), so its throughput
//     is the BSDF response over its density; a matte dielectric keeps the
//     cosine-weighted bounce and the throughput of its albedo, bit for bit.
// A path that escapes collects the sky (and the sun's disc, when the sample came from a glossy
// lobe and escapes into the disc, weighed against the sun's own next-event sample). The sun is
// not part of the sky table, so it is never counted twice. Every ray goes through trace(), the
// only thing that knows about the Planet's storage.
//
// The sky is the atmosphere's (#53, sky.wgsl): the camera sees it from where the camera is (the
// sky-view table), and a ray that has bounced and escapes reads the **sun-free** table (the sky as a
// surface sees it, which has no sun disc: the sun is counted by its next-event estimate only). That
// table is also sampled: at every surface a second next-event estimate chooses a direction of the
// sky with a probability proportional to its brightness (`sky_sample`) and counts it if nothing is
// in the way, and the bounce ray that escapes is weighed against it (multiple importance sampling,
// the balance heuristic: Veach and Guibas 1995). The two estimators do not both count a direction
// in full; the weights add up to 1. The weights use the true density of the bounce, `bounce_pdf`,
// including the mirroring below. With the atmosphere off the sky has no samples and every escaped
// ray counts in full, as it did before.
//
// The emissive Voxels (#54, emitters.wgsl) are lights that are sampled directly, as the sky is: at
// every surface a third next-event estimate chooses one emitter by importance-sampling the scene's
// light tree (#405), and a direction over the solid angle that the emitter's faces cover (so that a
// close emitter makes no speckle), and counts it if nothing is in the way. The bounce ray that
// finds an emitter is weighed against that sample by the balance heuristic, with the true density of
// the sampling (`emitter_hit_pdf`) and of the bounce, so the weights add up to 1. An emitter the tree
// leaves out (over the machine's budget) has no density there, so the bounce rays count it in full.
// A room that is lit by one emissive Voxel and nothing else converges for that reason.
//
// The first surface of a path (the one the camera sees) is shaded with the smooth computed normal
// of #202 where the Material has one (`shading_normal`, common.wgsl): the sun's cosine and the
// bounce's cosine-weighted direction use it, while the shadow ray, and a bounce that would go
// below the face, use the face's geometric normal, so no ray starts inside the surface. Later
// surfaces use face normals. The camera ray's first hit is seen through the haze, which fades
// its light, and only its light, to the horizon's colour.
//
// The sun and the sky alone (`frame.light`, #52): in the bench's sun-and-sky view the path stops at
// its first surface (it follows no bounce, so it has no GI) and adds no emitted light, which is
// what Primary draws in that view too (shade.wgsl: no ambient term, no emission). What is left is
// the sun's light with its shadows, and the sky, which both views draw from the same disc.
//
// There is no fixed number of bounces. From the third surface on, a path ends by chance with
// probability 1 - (the brightest channel of its throughput), and a path that goes on is scaled
// up by 1 / (1 - that probability), so the expected light is exactly what it would have been
// without the chance (Russian roulette, Arvo and Kirk 1990; PBRT 4, section 13.4). The brightest
// channel, not the luminance, so that no channel is scaled down. The one approximation is the
// depth cap, MAX_DEPTH: a path that is still going after that many surfaces stops. Among
// Materials with albedo 1 a path would never end otherwise. No colour is above 1 in any channel
// (`varied_albedo` clamps it), so the cap leaves out at most albedo^MAX_DEPTH of the light:
// 0.57 % in snow (albedo 0.98), nothing measurable for the darker Materials, and for albedo 1,
// whatever part of the light is still bouncing after 256 surfaces (ADR 0005's bias ledger, held
// by the closed-box test).
//
// NOTHING IS CLAMPED, FILTERED OR REJECTED. Not a bright sample, not a sample that is not a
// number, not a firefly: each one would remove light that the estimate has to add up, and no
// number of samples gives it back. A bright sample is noise, and noise is what samples are for.
// The only things that change a sample's weight are the roulette's rescale and the sun's
// divisor below, and both are exact. A speckle that appears is a bug to find, not to hide.
//
// The sample positions are an Owen-scrambled Sobol sequence (sampling.wgsl). The dimensions of a
// path are, by number:
//   0, 1             where in the pixel the camera ray goes        (group 0, slots 0 and 1)
//   4s + 2, 4s + 3   the sun's disc at surface s                   (group s, slots 2 and 3)
//   4s + 4, 4s + 5   the bounce direction at surface s             (group s + 1, slots 0 and 1)
//   64 + 2s, 65 + 2s the sky's direction at surface s, s < 4       (groups 16 and 17)
//   72 + 4s ... 75 + 4s the emitter at surface s: which box, which of its faces, and the two numbers
//                    that place the point in the face, s < 4        (groups 18 to 21)
// so each pair that is an integral of its own is a stratified pair, and the dimensions that
// matter most come first. The sun's and the bounce's run to dimension 63, which is surface 14's
// bounce and surface 15's sun; a deeper surface's are hashed random numbers. The roulette's coin at surface s is hashed
// too (its own stream: a single number that nothing is gained by stratifying), and so are the sky's
// and the emitters' from surface 4 on. A new term goes at the end of the list, not in the middle, or the
// pairs after it lose their stratification.

@group(1) @binding(3) var<storage, read_write> accum: array<vec4<f32>>;

// The test modes. They are pipeline constants, not inputs: the Reference view the player sees is
// compiled with the defaults below, and a test that wants another builds the pipeline with its
// own (Tracer::set_reference_options), so the player's shader has no branch for any of them.
//
// Flat colours: every Voxel of a Material has the Material's base colour, so that a scene has an
// answer that can be worked out from the Material table alone.
override FLAT_COLOURS = false;
// White noise: the sample positions are hashed random numbers in every dimension, not
// Owen-scrambled Sobol; the plain Monte Carlo baseline.
override WHITE_NOISE = false;
// The sun counts wherever it faces the surface, with no shadow ray: the same estimator without its
// visibility, so that the bench can tell which pixels of a view have a shadow's edge in them (an
// edge that the image with shadows has and this one does not is a shadow's).
override NO_SHADOW_RAYS = false;
// How the sky is estimated, when it is the atmosphere's. 0: both estimators, weighed against each
// other, which is the estimator. 1: bounce rays only (the sky is found only by the bounce that
// escapes). 2: the sky's samples only. The three have the same expected value where the bounce rays
// cannot leave below the horizon, which a test holds: it is how the weights are shown to add up.
override SKY_MODE = 0u;
// Haze on the bounce rays, which the estimator leaves off (ADR 0005's bias ledger): for the test that
// measures what leaving it off is worth. When set, the air along every segment between two surfaces
// is the air at the ground, whose extinction is the most any segment of a path has (it thins with
// height), and what it adds is the horizon's sky: an upper bound of the haze, not the air itself.
override BOUNCE_HAZE = false;
// How the emissive Voxels are estimated. 0: both estimators, weighed against each other, which is the
// estimator. 1: bounce rays only (an emitter is found only by the bounce that hits it). 2: the
// emitters' own samples only (an emitter the tree does not hold is still found by a bounce ray).
// The three have the same expected value wherever every emitter is in the tree, which a test holds:
// it is how the weights are shown to add up.
override EMITTER_MODE = 0u;
// A fault put into the estimator, to show that the tests that guard it can fail: a test that
// cannot fail is not a test. 0 is none.
override FAULT = 0u;
// The estimator this replaces: no roulette, and every path stops after its fifth surface.
const FAULT_FOUR_BOUNCE_CUT = 1u;
const FAULT_CUT_SURFACES = 5u;
// The roulette without its rescale of the paths that go on.
const FAULT_NO_RESCALE = 2u;
// A depth cap of 190 surfaces instead of 256, which leaves out 2 % of the light at albedo 0.98.
const FAULT_SHORT_CAP = 3u;
const FAULT_SHORT_CAP_SURFACES = 190u;
// The sky counted in full by both of its estimators.
const FAULT_SKY_DOUBLE_COUNT = 4u;
// The emitters counted in full by both of their estimators.
const FAULT_EMITTER_DOUBLE_COUNT = 5u;

// The most surfaces a path visits, the camera ray's first hit being the first.
const MAX_DEPTH = 256u;
// A path is not ended by chance before its third surface: the first ones carry most of the
// light, and ending them only adds noise.
const ROULETTE_FROM = 2u;
// The roulette's coins are hashed random numbers of their own, from here: no other dimension is.
const ROULETTE_COIN_DIM = 0x10000000u;
// The water's coin at the camera's first hit, whether the path mirrors or takes the body: a single
// number of its own stream, like the roulette's.
const WATER_COIN_DIM = 0x20000000u;
// The glossy lobe's coin at each surface: whether the BSDF sample chooses the specular lobe. A
// number of its own stream, and only read on a surface with a specular lobe, so the samples of a
// diffuse-only scene are unchanged (#404).
const SPECULAR_COIN_DIM = 0x30000000u;
// The sun's light on a surface facing it head on, as a multiple of albedo (its irradiance
// divided by pi), is `frame.sun_radiance` (look.rs): a Lambertian surface at angle theta to the
// sun reflects albedo * cos(theta) times it.
// How much of the sky `dir` that a bounce ray found counts, against the sky's own samples: its
// density over the two, the balance heuristic. 1 where the sky is not sampled.
fn escape_weight(bounce: f32, dir: vec3<f32>) -> f32 {
    if !atmosphere_on() || SKY_MODE == 1u || FAULT == FAULT_SKY_DOUBLE_COUNT {
        return 1.0;
    }
    if SKY_MODE == 2u {
        return 0.0;
    }
    let sky = sky_pdf(dir);
    if bounce + sky <= 0.0 {
        return 1.0;
    }
    return bounce / (bounce + sky);
}

// The four numbers that choose an emitter at surface `depth`: which box, which of its faces and the
// point in it. The first four surfaces' are a group each, 18 to 21; the rest's are hashed in groups of
// their own.
fn emitter_uniform(pixel_seed: u32, sample: u32, depth: u32) -> vec4<f32> {
    return sample_group(pixel_seed, sample, select(0x2000u + depth, 18u + depth, depth < 4u), WHITE_NOISE);
}

// The two numbers that choose the sky's direction at surface `depth`: the first four surfaces' are
// two slots each of the groups 16 and 17, the rest's are hashed, in groups of their own so that no
// other dimension's numbers are repeated.
fn sky_uniform(pixel_seed: u32, sample: u32, depth: u32) -> vec2<f32> {
    if depth < 4u {
        let group = sample_group(pixel_seed, sample, 16u + depth / 2u, WHITE_NOISE);
        return select(group.xy, group.zw, (depth & 1u) == 1u);
    }
    return sample_group(pixel_seed, sample, 0x1000u + depth, WHITE_NOISE).xy;
}

// The light arriving along one path from the camera: one sample of the pixel's value. `uv` is the
// pixel's place in the image (0 to 1), which the haze on the camera ray's first hit is looked up by.
fn radiance(
    first: Ray, pixel_seed: u32, sample: u32, first_group: vec4<f32>, uv: vec2<f32>,
) -> vec3<f32> {
    var ray = first;
    var throughput = vec3<f32>(1.0);
    var light = vec3<f32>(0.0);
    // The sun's samples of this surface are slots 2 and 3 of group `depth`; the bounce's of the
    // surface before are slots 0 and 1 of the same group, so one group serves both.
    var group = first_group;
    // The distance to the camera ray's first hit, for the haze; negative if it hit nothing.
    var first_t = -1.0;
    // The normals of the surface that the bounce ray left, for the weight of the sky it finds.
    var bounce_normal = vec3<f32>(0.0, 0.0, 1.0);
    var bounce_face = vec3<f32>(0.0, 0.0, 1.0);
    // The Voxel that the bounce ray left, whose emitter tree sample the ray is weighed against.
    var bounce_voxel = vec3<i32>(0);
    // The glossy surface the bounce ray left: its view direction, diffuse colour, F0, GGX alpha
    // and specular probability, for the PDFs of the sky, the sun and the emitters it finds.
    var bounce_v = vec3<f32>(0.0, 0.0, 1.0);
    var bounce_diffuse = vec3<f32>(0.0);
    var bounce_f0 = vec3<f32>(0.0);
    var bounce_alpha = 1.0;
    var bounce_p_spec = 0.0;
    var bounce_has_spec = false;
    // How much of the calmer sky light the last surface takes along the bounce ray (#651).
    var bounce_calm = vec3<f32>(0.0);
    // Whether the ray that is going now is a water mirror's: it found no sky sample to be weighed
    // against (the sun's and the sky's next-event samples of the water leave the mirror lobe out), so
    // what it finds counts in full, the sky with the sun's disc. The distance and the direction of the
    // mirror's first hit, for its haze: negative if it found none.
    var mirrored = false;
    var mirror_t = -1.0;
    var mirror_dir = vec3<f32>(0.0, 0.0, 1.0);
    // The glint scale of the water body whose mirror this ray may be (water.wgsl, #386).
    var mirror_glint = 1.0;
    // The plane's mirror of that water (`WaterSurface.plane`), for the Moon's path (#621).
    var mirror_plane = vec3<f32>(0.0);
    var mirror_glitter = vec4<f32>(0.0);
    // The water hit whose mirror this ray is and the distance already skipped past staircase steps
    // before this ray's origin, for comparing and hazing the mirror (#386).
    var mirror_origin = miss();
    var max_depth = MAX_DEPTH;
    if FAULT == FAULT_FOUR_BOUNCE_CUT {
        max_depth = FAULT_CUT_SURFACES;
    }
    if FAULT == FAULT_SHORT_CAP {
        max_depth = FAULT_SHORT_CAP_SURFACES;
    }
    // Without GI (`frame.light.y` is 0, in the bench's sun-and-sky-only view) the path ends at its
    // first surface, so that what is left is the sun's light there and the sky seen directly.
    if frame.light.y == 0u {
        max_depth = 1u;
    }
    for (var depth = 0u; depth < max_depth; depth++) {
        var hit: Hit;
        var trace_skipped = 0.0;
        if mirrored {
            // A water mirror that finds its own staircase step traces past it, so a cliff or a fall
            // behind the step still shows (#386).
            // lighting: Bounce light
            let traced = trace_past_stairs(ray, mirror_origin, 3.4e38);
            hit = traced.hit;
            ray = traced.ray;
            trace_skipped = traced.skipped;
        } else {
            // lighting: Bounce light
            hit = trace(ray);
        }
        if !hit.hit {
            if mirrored {
                // lighting: Water
                light += throughput * water_sky(ray.dir, mirror_plane, mirror_glitter, 1.0, mirror_glint);
            } else if depth == 0u {
                // lighting: Sky and atmosphere
                light += throughput * sky(ray.dir);
            } else {
                let bounce_density = surface_pdf(bounce_normal, bounce_face, bounce_v, bounce_alpha, bounce_p_spec, ray.dir);
                // lighting: Sky and atmosphere
                let raw = escaped_sky(ray.dir);
                let seen = mix(raw, vec3<f32>(dot(raw, vec3<f32>(0.2126, 0.7152, 0.0722))), bounce_calm);
                // lighting: Sky and atmosphere
                light += throughput * seen * escape_weight(bounce_density, ray.dir);
                if bounce_has_spec {
                    // A BSDF sample that reaches the sun's disc counts it, weighed against the
                    // sun's own next-event sample by the balance heuristic. The disc's radiance
                    // is the sun's light over its solid angle, `sun_radiance / sin^2(radius)`.
                    // lighting: Sun and shadows
                    let to_sun = normalize(frame.sun.xyz);
                    // lighting: Sun and shadows
                    if dot(ray.dir, to_sun) >= frame.sun.w {
                        // lighting: Sun and shadows
                        let p_light = 1.0 / (2.0 * PI * max(1.0 - frame.sun.w, 1e-6));
                        let mis = bounce_density / max(bounce_density + p_light, 1e-6);
                        // lighting: Sun and shadows
                        let disc = frame.sun_radiance.xyz / max(1.0 - frame.sun.w * frame.sun.w, 1e-6);
                        // lighting: Glossy reflections
                        light += throughput * disc * mis;
                    }
                }
            }
            break;
        }
        if depth == 0u {
            first_t = hit.t;
        } else if mirrored {
            mirror_t = trace_skipped + hit.t;
            mirror_dir = ray.dir;
        } else if BOUNCE_HAZE && atmosphere_on() {
            let across = ray.dir - atmo.up.xyz * dot(ray.dir, atmo.up.xyz);
            let along = select(across, vec3<f32>(1.0, 0.0, 0.0), dot(across, across) < 1e-10);
            let through = exp(-medium_at(0.0).extinction / AIR_VOXELS_PER_METRE * hit.t);
            // lighting: Sky and atmosphere
            let fades_to = escaped_sky(normalize(along));
            // lighting: Sky and atmosphere
            light += throughput * fades_to * (vec3<f32>(1.0) - through);
            throughput *= through;
        }
        // The normal the surface is shaded with: smooth for the camera's first hit, else the face's.
        var normal = hit.normal;
        if depth == 0u {
            // As Primary's `normals` pass: far ground takes the normal of the ground under its grass.
            if is_water(hit.material) {
                normal = water_lighting_normal(hit);
            } else {
                normal = far_normal(hit, far_sun_share(ray, hit));
            }
        }
        // lighting: Per-Voxel colour variation
        var colour = surface_albedo(hit, FLAT_COLOURS);
        // The first hit on water (the first-hit rule: a later one is an ordinary diffuse surface): with
        // the probability of the Fresnel term the path takes the mirror, off the animated normal, and
        // follows it with the weight 1; otherwise it takes the body (diffuse, the foam's white over
        // it) with the weight 1 too, so the estimate is F times the mirror's light plus (1 - F) times
        // the body's, which is Primary's model's with nothing left out. The sun's and the sky's
        // next-event samples below belong to the body alone, so the mirrored sun is counted once.
        if depth == 0u && is_water(hit.material) {
            let style = water_style(hit);
            // lighting: Water
            let water = water_surface(first, hit, style, pixel_angle(textureDimensions(output).y));
            // The body's albedo is what the straight-on ray sees through it (water.wgsl), as Primary's
            // `water_pass` has it.
            // lighting: Water
            colour = water_body(water_see_through(first, hit, colour, FLAT_COLOURS, style), water);
            mirror_glint = water.glint;
            mirror_plane = water.plane;
            mirror_glitter = water.glitter;
            if hashed_f32(pixel_seed, sample, WATER_COIN_DIM) < water.fresnel {
                mirrored = true;
                mirror_origin = hit;
                // A wall of water mirrors the sky alone, as Primary's does (water.wgsl).
                if water.riser {
                    // lighting: Water
                    light += throughput * water_sky(water.reflected, water.plane, water.glitter, 1.0, water.glint);
                    break;
                }
                // The mirror goes on past the sun-and-sky-only view's first surface too.
                max_depth = max(max_depth, 2u);
                group = sample_group(pixel_seed, sample, depth + 1u, WHITE_NOISE);
                // `water.reflected` is already on its face's side (a tread's), as a bounce is (water.wgsl).
                ray = water_leave(ray, hit, water);
                continue;
            }
        }
        // The surface's glossy lobe (#404): water keeps its own path (ADR 0014), and a later hit
        // on water is an ordinary diffuse surface (the first-hit rule), so only non-water surfaces
        // have the general GGX lobe. A Material at roughness 1.0 has none: `specular_fade` is 0.
        let on_water = is_water(hit.material);
        let metal = select(metalness(hit.material), 0.0, on_water);
        let rough = select(roughness(hit.material), 1.0, on_water);
        let fade = select(specular_fade(rough, metal), 0.0, on_water);
        let spec_f0 = specular_f0(colour, metal) * fade;
        let spec_alpha = specular_alpha(rough);
        let view_dir = -ray.dir;
        let diffuse_colour = colour * (1.0 - metal) * diffuse_kept(spec_f0, rough, max(dot(normal, view_dir), 0.0));
        // A smooth normal that faces away from the view has no lobe to sample: its pdf is 0 there.
        let p_spec = select(0.0, specular_probability(fade, metal), dot(normal, view_dir) > 0.0);
        let has_spec = fade > 0.0;
        let has_spec_mis = has_spec && frame.light.y != 0u;
        // lighting: Emissive Voxels
        let emitted = emission(hit.material) * f32(frame.light.z);
        // The light that a bounce ray finds on an emitter counts in full, unless the emitter's own
        // sample could have found it from the surface the ray left (the light tree has it): then
        // the two are weighed against each other. The camera's own ray (depth 0) sees it.
        var emitted_weight = 1.0;
        if depth > 0u && !mirrored && any(emitted > vec3<f32>(0.0)) && EMITTER_MODE != 1u && FAULT != FAULT_EMITTER_DOUBLE_COUNT {
            let listed = emitter_hit_pdf(ray, hit, bounce_voxel);
            if listed > 0.0 {
                let bounce = surface_pdf(bounce_normal, bounce_face, bounce_v, bounce_alpha, bounce_p_spec, ray.dir);
                emitted_weight = select(bounce / (bounce + listed), 0.0, EMITTER_MODE == 2u);
            }
        }
        // lighting: Emissive Voxels
        light += throughput * emitted * emitted_weight;

        // The mean of the cosine over the sun's cone is (1 + cos(radius)) / 2 of its value at the
        // cone's centre, so the sample's weight is divided by that: the estimate is then the
        // sun's light exactly, not 0.04 % short of it. Facing away it is zero, as it was, except
        // for a foliage Material's diffuse transmission lobe (#402), whose light passes through the
        // leaf Voxels the shadow ray crosses (`occluded`, the same walk as Primary's).
        // lighting: Sun and shadows
        let to_sun = sample_cone(frame.sun.xyz, frame.sun.w, group.zw);
        let facing = dot(normal, to_sun);
        // lighting: Leaf translucency
        let leaf = transmission(hit.material) > 0.0;
        // A water surface's body is lit as its still plane: a shadow ray that finds a step of its
        // own staircase continues past it, as a mirror does (water.wgsl, #386).
        let water_first = depth == 0u && is_water(hit.material);
        // lighting: Leaf translucency
        let lobe = select(
            leaf_lobe(normal, hit.normal, to_sun, leaf),
            select(0.0, facing, facing > 0.0),
            water_first,
        );
        // Far ground and grass take the smooth surface's sun (sun.wgsl, #806). Past the first hit
        // the surface is shaded with its face, so its smooth normal is found only for a face turned
        // from the sun and for grass.
        var sun_lobe = lobe;
        var smoothed = normal;
        let turned = dot(hit.normal, to_sun) <= 0.0;
        // lighting: Sun and shadows
        let part = far_sun_share(ray, hit);
        if part > 0.0 {
            if depth > 0u && (turned || is_ground_cover(hit.material)) {
                smoothed = far_normal(hit, part);
            }
            sun_lobe = mix(lobe, max(dot(smoothed, to_sun), 0.0), part);
        }
        let facing_ok = select(sun_lobe > 0.0, facing > 0.0, water_first);
        var vis = 0.0;
        if facing_ok {
            if NO_SHADOW_RAYS {
                // lighting: Leaf translucency
                vis = select(
                    1.0,
                    pow(transmission(hit.material), f32(1u << hit.level)),
                    leaf && dot(to_sun, hit.normal) < 0.0,
                );
            } else {
                if water_first {
                    // lighting: Sun and shadows
                    vis = occluded_past_stairs(water_sun_ray(ray, hit, to_sun), hit, 3.4e38, frame.gi.w);
                } else {
                    // lighting: Sun and shadows
                    vis = sun_seen(ray, hit, to_sun, smoothed, part, 3.4e38, frame.gi.w);
                }
            }
        }
        // lighting: Sun and shadows
        // lighting: Leaf translucency
        if facing_ok && vis > 0.0 {
            if has_spec {
                // The glossy lobe's sun: sampled against the BSDF's own lobe, by the balance
                // heuristic. `L_disc / p_light = 2 pi * sun_radiance / (1 + cos radius)`. In the
                // sun-and-sky-only view the path stops at this surface, so the BSDF lobe samples
                // nothing: the sun sample counts in full there. So does one that crossed foliage
                // (`vis` below 1): bounce rays stop at leaves, so no BSDF sample can find it. Nor can
                // one find the sun behind a face turned from it, where far ground takes the smooth
                // surface's lobes (`part`, sun.wgsl).
                var response = vec3<f32>(0.0);
                if lobe > 0.0 {
                    response = surface_response(normal, hit.normal, view_dir, diffuse_colour, spec_f0, spec_alpha, to_sun);
                }
                if part > 0.0 {
                    let far = surface_response(smoothed, smoothed, view_dir, diffuse_colour, spec_f0, spec_alpha, to_sun);
                    response = mix(response, far, part);
                }
                // lighting: Sun and shadows
                let p_light = 1.0 / (2.0 * PI * max(1.0 - frame.sun.w, 1e-6));
                let p_bsdf = surface_pdf(normal, hit.normal, view_dir, spec_alpha, p_spec, to_sun);
                let mis = select(1.0, p_light / max(p_light + p_bsdf, 1e-6), has_spec_mis && vis >= 1.0 && !(part > 0.0 && turned));
                // lighting: Sun and shadows
                // lighting: Leaf translucency
                light += throughput * response * frame.sun_radiance.xyz * (vis * mis * 2.0 * PI / (1.0 + frame.sun.w));
            } else {
                // lighting: Sun and shadows
                // lighting: Leaf translucency
                light += throughput * colour * frame.sun_radiance.xyz * (sun_lobe * vis / (0.5 * (1.0 + frame.sun.w)));
            }
        }

        // The sky's next-event estimate: a direction chosen in proportion to the sky's brightness,
        // which counts where nothing is in the way. The surface gives back the sky's light along it
        // times its colour and the bounce's density of it, over the density that chose it (with
        // the bounce's in the denominator too, unless it is the only estimator): the same colour and
        // density that the bounce ray that found it would have had, so the weights add up to 1.
        // Only where there is GI: the sun-and-sky-only view has no bounce light, and no sky light on
        // a surface.
        if atmosphere_on() && frame.light.y != 0u && SKY_MODE != 1u {
            let chosen = sky_sample(sky_uniform(pixel_seed, sample, depth));
            let toward = surface_pdf(normal, hit.normal, view_dir, spec_alpha, p_spec, chosen.dir);
            let response = surface_response(normal, hit.normal, view_dir, diffuse_colour, spec_f0, spec_alpha, chosen.dir);
            // lighting: Sky and atmosphere
            if chosen.pdf > 0.0 && toward > 0.0 && !trace(leave(ray, hit, chosen.dir)).hit {
                let over = select(toward + chosen.pdf, chosen.pdf, SKY_MODE == 2u || FAULT == FAULT_SKY_DOUBLE_COUNT);
                let calm = select(frame.night.w, 0.0, on_water);
                if has_spec {
                    // The diffuse part of the response takes the calmer light, and so does the gloss
                    // as far as the lobe is as wide as the bounce light (Primary's `rough_env`,
                    // `shade.wgsl`); a narrower gloss takes the sky as it is (#651).
                    // lighting: Sky and atmosphere
                    let raw = escaped_sky(chosen.dir);
                    let matte = diffuse_colour * bounce_pdf(normal, hit.normal, chosen.dir);
                    // lighting: Sky and atmosphere
                    light += throughput * (response * raw + mix(matte, response, smoothstep(0.5, 1.0, rough)) * (surface_sky(chosen.dir, calm) - raw)) * (1.0 / over);
                } else {
                    // lighting: Sky and atmosphere
                    light += throughput * colour * surface_sky(chosen.dir, calm) * (toward / over);
                }
            }
        }

        // The emitters' next-event estimate: one box chosen by importance-sampling the light tree,
        // and a direction over the solid angle it covers, which counts where the first thing the ray
        // finds is that box. The surface gives back its colour times the emitter's light times the
        // bounce's density of that direction, over the density that chose it (with the bounce's in
        // the denominator too, unless it is the only estimator): the colour and the density the
        // bounce ray that found the emitter would have had, so the weights add up to 1.
        if frame.light.z != 0u && frame.light.y != 0u && (EMITTER_MODE != 1u || transmission(hit.material) > 0.0) {
            let at = leave(ray, hit, hit.normal);
            let lamp = sample_emitter(at, hit.voxel, emitter_uniform(pixel_seed, sample, depth));
            // lighting: Leaf translucency
            let leaf = transmission(hit.material) > 0.0;
            let above = dot(lamp.dir, hit.normal) > 0.0;
            if lamp.pdf > 0.0 && ((above && EMITTER_MODE != 1u) || (!above && leaf)) {
                var toward = bounce_pdf(normal, hit.normal, lamp.dir);
                if has_spec {
                    // lighting: Glossy reflections
                    toward = surface_pdf(normal, hit.normal, view_dir, spec_alpha, p_spec, lamp.dir);
                }
                var transmitted = false;
                if !above {
                    // A foliage Material's diffuse transmission lobe from the far side (#402).
                    // lighting: Leaf translucency
                    toward = leaf_lobe(normal, hit.normal, lamp.dir, leaf) / PI;
                    transmitted = true;
                }
                if toward > 0.0 {
                    let shadow = leave(ray, hit, lamp.dir);
                    // lighting: Leaf translucency
                    let seen = trace_through(shadow, 3.4e38, frame.gi.w);
                    if seen.hit.hit && hit_in_box(shadow, seen.hit, emitter_box(lamp.box)) {
                        // A path that crossed foliage is found by this sample alone (bounce rays do
                        // not pass through foliage); otherwise balance against the bounce sampling.
                        let both = toward / (toward + lamp.pdf);
                        let samples_only = toward / lamp.pdf;
                        let weight = select(
                            select(both, samples_only, EMITTER_MODE == 2u || FAULT == FAULT_EMITTER_DOUBLE_COUNT),
                            samples_only,
                            transmitted || seen.crossed > 0u,
                        );
                        if has_spec {
                            // `response` carries its own cosine, so it goes over the density.
                            let response = surface_response(normal, hit.normal, view_dir, diffuse_colour, spec_f0, spec_alpha, lamp.dir);
                            // lighting: Emissive Voxels
                            light += throughput * response * emission(lamp.material) * (weight / toward) * seen.transmittance;
                        } else {
                            // lighting: Emissive Voxels
                            // lighting: Leaf translucency
                            light += throughput * colour * emission(lamp.material) * weight * seen.transmittance;
                        }
                    }
                }
            }
        }

        var next_bounce = vec3<f32>(0.0, 0.0, 1.0);
        var next_calm = vec3<f32>(select(frame.night.w, 0.0, on_water));
        if has_spec {
            // The mixture BSDF sample: the lobe coin, then the direction from that lobe. A path
            // whose GGX half-vector is behind the view takes no light from the sample and stops.
            group = sample_group(pixel_seed, sample, depth + 1u, WHITE_NOISE);
            let choose_spec = hashed_f32(pixel_seed, sample, SPECULAR_COIN_DIM + depth) < p_spec;
            let sampled = sample_surface(normal, hit.normal, view_dir, spec_alpha, choose_spec, group.xy);
            if !sampled.valid {
                break;
            }
            next_bounce = sampled.dir;
            let p_bsdf = surface_pdf(normal, hit.normal, view_dir, spec_alpha, p_spec, next_bounce);
            let response = surface_response(normal, hit.normal, view_dir, diffuse_colour, spec_f0, spec_alpha, next_bounce);
            if p_bsdf <= 0.0 {
                break;
            }
            throughput *= response / p_bsdf;
            let matte = diffuse_colour * bounce_pdf(normal, hit.normal, next_bounce);
            let taken = mix(matte, response, smoothstep(0.5, 1.0, rough));
            next_calm *= clamp(taken / max(response, vec3<f32>(1e-9)), vec3<f32>(0.0), vec3<f32>(1.0));
        } else {
            throughput *= colour;
        }
        if FAULT != FAULT_FOUR_BOUNCE_CUT && depth >= ROULETTE_FROM {
            let brightest = max(throughput.x, max(throughput.y, throughput.z));
            // The path goes on with probability `p`, and then counts for 1 / p. A glossy lobe's
            // sample can weigh more than 1 (the BSDF over the mixture's density), so `p` stops at
            // 1: dividing by more than 1 with no path lost to pay for it would darken the image.
            let p = min(brightest, 1.0);
            if hashed_f32(pixel_seed, sample, ROULETTE_COIN_DIM + depth) >= p {
                break;
            }
            if FAULT != FAULT_NO_RESCALE {
                throughput /= p;
            }
        }
        if depth + 1u == max_depth {
            break;
        }
        bounce_normal = normal;
        bounce_face = hit.normal;
        bounce_voxel = hit.voxel;
        bounce_v = view_dir;
        bounce_diffuse = diffuse_colour;
        bounce_f0 = spec_f0;
        bounce_alpha = spec_alpha;
        bounce_p_spec = p_spec;
        bounce_has_spec = has_spec;
        bounce_calm = next_calm;
        mirrored = false;
        if has_spec {
            ray = leave(ray, hit, next_bounce);
        } else {
            group = sample_group(pixel_seed, sample, depth + 1u, WHITE_NOISE);
            var bounce_dir = cosine_hemisphere(normal, group.xy);
            // A smooth normal tilts the hemisphere, so a direction can point below the face: mirror it
            // about the face, which keeps it cosine-weighted about the face's side.
            let below = dot(bounce_dir, hit.normal);
            if below < 0.0 {
                bounce_dir -= 2.0 * below * hit.normal;
            }
            ray = leave(ray, hit, bounce_dir);
        }
    }
    // The air along the mirror, which the light of the mirror's hit crossed, then the camera's.
    if mirror_t >= 0.0 {
        // lighting: Sky and atmosphere
        light = low_haze(hazed(light, mirror_t, uv, mirror_dir), mirror_t, mirror_dir);
    }
    if first_t >= 0.0 {
        // lighting: Sky and atmosphere
        light = low_haze(hazed(light, first_t, uv, first.dir), first_t, first.dir);
    }
    return light;
}

@compute @workgroup_size(8, 8)
fn reference(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let first_sample = frame.params.x;
    // A batch: this many samples of every pixel in one dispatch (the still-frame policy, ADR 0005
    // and #189). 0 is a batch of 1, so a caller that never heard of batches is unchanged.
    let batch = max(frame.params.w, 1u);
    let pixel_seed = pixel_hash(id.xy, frame.params.y);
    let at = id.y * size.x + id.x;
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);

    // The running mean: after n samples, mean + (new - mean) / (n + 1). The first replaces
    // whatever the buffer held. Unlike a sum, it keeps its precision however long it runs.
    //
    // The batch is a loop over the samples a frame would otherwise have taken one dispatch each:
    // the same operations on the same numbers in the same order, with the mean kept in a register
    // and written once at the end. An f32 stored and loaded again is the same f32, so a batch of k
    // gives the accumulation, bit for bit, that k single samples do (a test holds it). The sample
    // index is what seeds a sample, so how the samples are split into batches changes nothing.
    var mean = vec3<f32>(0.0);
    if first_sample > 0u {
        mean = accum[at].xyz;
    }
    for (var i = 0u; i < batch; i++) {
        let sample_index = first_sample + i;
        // A point in the pixel from the first group's first two dimensions, so edges anti-alias
        // as samples accumulate. Slots 2 and 3 of the same group are the first surface's sun
        // sample.
        let group0 = sample_group(pixel_seed, sample_index, 0u, WHITE_NOISE);
        let estimate =
            radiance(camera_ray(id.xy, size, group0.xy), pixel_seed, sample_index, group0, uv);
        if sample_index == 0u {
            mean = estimate;
        } else {
            mean = mean + (estimate - mean) / f32(sample_index + 1u);
        }
    }
    accum[at] = vec4<f32>(mean, 1.0);
    // The light of the mean, linear: post.wgsl exposes and tones it.
    var shown = to_stored(mean);
    // A debug view replaces what is shown, not what is accumulated, so switching back to the
    // lit image loses no samples. Its colours are encoded already, and post.wgsl copies them.
    if frame.params.z != 0u && frame.params.z != VIEW_CACHE_CELLS {
        let first = camera_ray(id.xy, size, vec2<f32>(0.5));
        // lighting: Geometry (LOD and what is loaded)
        shown = debug_colour(frame.params.z, trace(first), first_sample + batch - 1u);
    }
    // Alpha as shade.wgsl has it, by the ray through the pixel's middle; the light arriving there
    // is taken to be the mean over its albedo.
    // lighting: Geometry (LOD and what is loaded)
    let middle = trace(camera_ray(id.xy, size, vec2<f32>(0.5)));
    var tinted = 0.0;
    if middle.hit {
        // lighting: Per-voxel colour variation
        tinted = moon_tinted(mean / max(surface_albedo(middle, false), vec3<f32>(0.004)));
    }
    textureStore(output, id.xy, vec4<f32>(shown, tinted));
}
