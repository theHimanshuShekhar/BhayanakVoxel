// Primary's light, drawn from what primary.wgsl wrote, in four kernels: `normals` (the smooth
// computed normal of each hit, #202: its own pass, so that its cost has a line of its own),
// `shadows` (the sun's light at each hit, #52: two shadow rays a pixel, its own pass for the same
// reason), `gi_trace` (gi.wgsl, #54: the bounce light and the emitters', which `gi_resolve` of
// cache.wgsl follows in the one pass) and `shade_pass`, which draws the lit image as linear light
// for post.wgsl to expose and tone.
//
// Every read of a source of light, every ray cast through the walk and every line of `shade` (the light), control
// flow aside, needs a whole-line `// lighting: <feature>` comment on one of the two lines directly
// above it, naming its row in ADR 0005's table of lighting features (a comment at the end of the
// line does not count). One comment covers the next two lines, so give each term its own. A test
// (`shaders.rs`) fails when a feature has no row, when a line is not marked, and when a binding
// or a shader file appears that it does not know. A PR that adds a lighting feature here adds it to
// the Reference view or marks it in that table (ADR 0005, "How a feature enters").
@group(1) @binding(5) var gbuffer: texture_2d<u32>;
@group(1) @binding(6) var surface: texture_2d<u32>;
// The smooth normal of each hit, written by `normals`: a unit vector, and 1 in w where there is one.
@group(1) @binding(7) var shading_normals_out: texture_storage_2d<rgba16float, write>;
@group(1) @binding(8) var shading_normals: texture_2d<f32>;
// The sun's light at each hit, written by `shadows`: the weight that multiplies the sun's radiance
// and the surface's colour (0 in shadow, or where the sun is behind the surface), and read by
// `shade_pass`.
@group(1) @binding(9) var sun_weights_out: texture_storage_2d<r32float, write>;
@group(1) @binding(10) var sun_weights: texture_2d<f32>;
// The two signals as `shade_pass` lights the image with them, denoised (denoise.wgsl, #55) or as they
// were drawn: the incident light of the bounces, the sky and the emitters in xyz, the sun's weight in
// w. They carry the light of the rows "Bounce light" and "Sun and shadows", as `gi_light` and
// `sun_weights` do, and are read through `denoised_gi` and `denoised_sun`.
@group(1) @binding(23) var denoised_light: texture_2d<f32>;
// The water's two images (`water_pass`, #369), at the pixels that are water: the albedo of the water
// seen straight on (the bed through it or the body's tint: rgb, no foam) and the light of the traced
// mirror's hit (rgb, hazed along the mirror's segment; w is 1 where the mirror ray found a surface,
// 0 where it found the sky or the tier traces none). `shade_pass` reads them; they carry the "Water"
// row's light.
@group(1) @binding(24) var water_albedo: texture_2d<f32>;
@group(1) @binding(25) var water_mirror: texture_2d<f32>;
@group(1) @binding(26) var water_albedo_out: texture_storage_2d<rgba16float, write>;
@group(1) @binding(27) var water_mirror_out: texture_storage_2d<rgba16float, write>;
// The traced glossy reflection (#404), written by `water_pass` for the smooth Materials on a tier
// that traces one and read by `shade_pass`; rgb is the reflected light, w is 1 when a ray was
// traced (else the pixel uses the rough sky/cache approximation).
@group(1) @binding(30) var glossy_out: texture_storage_2d<rgba16float, write>;
@group(1) @binding(31) var glossy: texture_2d<f32>;

// The incident light at `pixel`, from the denoiser's result.
fn denoised_gi(pixel: vec2<u32>) -> vec3<f32> {
    return textureLoad(denoised_light, pixel, 0).xyz;
}

// The sun's weight at `pixel`, from the denoiser's result.
fn denoised_sun(pixel: vec2<u32>) -> f32 {
    return textureLoad(denoised_light, pixel, 0).w;
}

// The face's normal, from the face code of primary.wgsl (the inverse of its `face_code`).
fn face_normal(code: u32) -> vec3<f32> {
    var n = vec3<f32>(0.0);
    if code != 0u {
        let axis = (code - 1u) / 2u;
        n[axis] = select(-1.0, 1.0, ((code - 1u) % 2u) == 1u);
    }
    return n;
}

// The hit that primary visibility found at `pixel`, as far as shading needs it (not its
// position: `shadows` finds that from the distance, as `trace()` does).
fn load_hit(pixel: vec2<u32>) -> Hit {
    let g = textureLoad(gbuffer, pixel, 0);
    let s = textureLoad(surface, pixel, 0);
    var hit: Hit;
    hit.t = bitcast<f32>(g.x);
    hit.hit = hit.t >= 0.0;
    hit.normal = face_normal(g.y >> 24u);
    hit.voxel = bitcast<vec3<i32>>(s.xyz);
    hit.material = s.w;
    hit.level = g.w;
    hit.water = select(NO_WATER, g.z, hit.hit);
    return hit;
}

// The hit with its position, which the G-buffer does not hold: from the distance, as `trace()` does.
fn with_position(ray: Ray, hit: Hit) -> Hit {
    var found = hit;
    found.position = ray.origin + ray.dir * hit.t;
    return found;
}

@compute @workgroup_size(8, 8)
fn normals(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(gbuffer);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let hit = load_hit(id.xy);
    var normal = vec4<f32>(0.0);
    if hit.hit {
        normal = vec4<f32>(water_lighting_normal(hit), 1.0);
    }
    textureStore(shading_normals_out, id.xy, normal);
}

// The scramble of Primary's sun samples: a number of its own, so that they do not follow the
// Reference's seed (`frame.params.y`).
const SUN_SEED = 0x5AD00052u;

// The two numbers in 0..1 that choose a point on the sun's disc: the Reference's own sequence
// (sampling.wgsl, Owen-scrambled Sobol, the dimensions 2 and 3 of its group), scrambled per pixel.
// Nothing is read from an earlier frame: the same sample number gives the same point.
fn sun_sample(pixel: vec2<u32>, sample: u32) -> vec2<f32> {
    return sample_group(pixel_hash(pixel, SUN_SEED), sample, 0u, false).zw;
}

// The sun's light at the hit of each pixel (ADR 0005, "Sun and shadows" and "Leaf translucency"):
// the share of the sun that can be seen from the hit, weighed by the surface's cosine to it on the
// face's side, or for a foliage Material by the diffuse transmission lobe's cosine on the far side
// (`leaf_lobe`, #402), with the shadow ray's transmittance through foliage (`occluded`). What can be seen is `frame.light.w`
// shadow rays (2 by default, `tracer::DEFAULT_SHADOW_RAYS`), from the **geometric face**, each towards
// its own point of the sun's disc, through trace(): the same disc as the Reference's. The points are
// consecutive samples of one Owen-scrambled Sobol sequence, frame * rays + ray, so that the rays of a
// pixel stratify the disc between them, and the frames after stratify it again. A smooth normal shades
// the hit but never moves a ray's origin. Nothing is carried over from another frame here, so a sun
// that has changed is right on the next one (the denoiser's history is the sun epoch's too).
//
// The weight (`frame.gi.z`, `tracer::ShadowWeight`, chosen by the bench's `--shadow-weight`):
//   0, centre-cosine (#52's, the default until #55): the surface's cosine to the sun's centre, times the share of
//      the rays that saw the sun, so that a lit surface, the whole picture but the penumbra, has no
//      noise from the wide disc. The Reference weighs each sample by its own cosine, so the two
//      differ by the change of the cosine over the disc where the sun is half hidden and where the
//      surface is nearly edge-on to it: a bias that no denoiser takes away;
//   1, per-sample (the default since #55): each ray that sees the sun counts by its own cosine over the disc's mean cosine
//      (`0.5 * (1 + cos_max)`), as the Reference's sample does: the same mean as the Reference's
//      and no bias, with the noise of the cosine over the disc where the surface is edge-on to the sun,
//      which the denoiser (#55) is there to take.
@compute @workgroup_size(8, 8)
fn shadows(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(gbuffer);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let ray = camera_ray(id.xy, size, frame.jitter.xy);
    var hit = load_hit(id.xy);
    var weight = 0.0;
    if hit.hit {
        hit.position = ray.origin + ray.dir * hit.t;
        var normal = hit.normal;
        let smoothed = textureLoad(shading_normals, id.xy, 0);
        if frame.flags.x != 0u && smoothed.w > 0.5 {
            normal = smoothed.xyz;
        }
        let per_sample = frame.gi.z == 1u;
        // lighting: Sun and shadows
        let sun_dir = normalize(frame.sun.xyz);
        // lighting: Sun and shadows
        let centre = dot(normal, sun_dir);
        // lighting: Leaf translucency
        let leaf = transmission(hit.material) > 0.0;
        // Rays that no point of the disc can have a cosine above 0 for are not cast: nothing would
        // be lit. (The centre-cosine weight is zero at the centre's own 0; the per-sample weight
        // reaches the cone's angular radius further.) A foliage Material also receives light from
        // the far side of its face, through the leaf (leaf_lobe, #402), so its rays are always cast.
        // lighting: Sun and shadows
        let reach = sqrt(max(1.0 - frame.sun.w * frame.sun.w, 0.0));
        let diffuse = max(centre, 0.0);
        let rays = max(frame.light.w, 1u);
        var through = 0.0;
        var lit = 0.0;
        for (var k = 0u; (leaf || select(diffuse > 0.0, centre > -reach, per_sample)) && k < rays; k++) {
            // lighting: Sun and shadows
            let to_sun = sample_cone(frame.sun.xyz, frame.sun.w, sun_sample(id.xy, frame.light.x * rays + k));
            let facing = dot(normal, to_sun);
            // The opaque path is unchanged from #52/#55 (the centre-cosine switch keeps its
            // original counting); a foliage Material's lobe is the diffuse back-side one too
            // (#402), and one transmittance check serves both.
            var shoot = false;
            var lobe = 0.0;
            var water_shadow = false;
            if leaf {
                // lighting: Leaf translucency
                lobe = leaf_lobe(normal, hit.normal, to_sun, true);
                shoot = lobe > 0.0;
            } else if is_water(hit.material) {
                // #409's water rule: the body is lit as its still plane, and a shadow ray skips a
                // step of its own staircase (water.wgsl, #386).
                shoot = facing > 0.0 || !per_sample;
                lobe = max(facing, 0.0);
                water_shadow = true;
            } else if dot(hit.normal, to_sun) > 0.0 && (facing > 0.0 || !per_sample) {
                shoot = true;
                lobe = max(facing, 0.0);
            }
            if shoot {
                // lighting: Sun and shadows
                // lighting: Leaf translucency
                var vis = 0.0;
                if water_shadow {
                    vis = occluded_past_stairs(leave(ray, hit, to_sun), hit, 3.4e38, frame.gi.w);
                } else {
                    vis = occluded(leave(ray, hit, to_sun), 3.4e38, frame.gi.w);
                }
                if vis > 0.0 {
                    lit += lobe * vis;
                    through += vis;
                }
            }
        }
        // lighting: Sun and shadows
        let own = lit / (0.5 * (1.0 + frame.sun.w) * f32(rays));
        // lighting: Sun and shadows
        // lighting: Leaf translucency
        let legacy = select(diffuse * through / f32(rays), own, leaf);
        // lighting: Sun and shadows
        weight = select(legacy, own, per_sample);
    }
    textureStore(sun_weights_out, id.xy, vec4<f32>(weight, 0.0, 0.0, 0.0));
}

// The light leaving the hit, towards the camera; `colour` is its surface_albedo, `sun` the weight of
// the sun's light there (`shadows`) and `gi` the incident light from everything else (`gi_trace`,
// gi.wgsl); `uv` is the pixel's place in the image, 0 to 1, which the air between it and the camera
// is looked up by (sky.wgsl). `water` is the water's surface (water.wgsl) where the hit is on water:
// the body, `colour` with its foam, takes (1 - fresnel) of the light, and what the mirror sees of the
// sky takes the rest (ADR 0005's "Water" row). `traced` is the mirror ray's hit, lit (`water_pass`), where
// the tier traces one and it found a surface: the mirror is that, and not the sky, and the sun's disc is
// not in it (a surface hides it). A hit that is not on water passes a mirror of nothing.
fn shade(ray: Ray, hit: Hit, colour: vec3<f32>, sun: f32, gi: vec3<f32>, uv: vec2<f32>, water: WaterSurface, traced: vec4<f32>, specular: vec3<f32>) -> vec3<f32> {
    if !hit.hit {
        // lighting: Sky and atmosphere
        return sky(ray.dir);
    }
    // The light of the bounces, the sky and the emitters on the surface is `gi`'s; the flat 0.25 that
    // stood in for it before #54 (`frame.light.y` 2) is the bench's "before" and nothing else's.
    // lighting: Bounce light
    // lighting: Ambient term
    let bounce = select(gi, vec3<f32>(0.25), frame.light.y == 2u);
    // The Lambertian part is the Material's colour less its metallic share; the glossy lobe's
    // diffuse and specular are both in `specular` (#404).
    // lighting: Glossy reflections
    let diffuse_colour = colour * (1.0 - metalness(hit.material));
    // lighting: Sun and shadows
    let lit = diffuse_colour * (bounce + frame.sun_radiance.xyz * sun);
    // lighting: Emissive Voxels
    var light = lit + emission(hit.material) * f32(frame.light.z);
    // lighting: Glossy reflections
    light += specular;
    if is_water(hit.material) {
        // The mirror's sky and sun disc: the disc shows where the sun reaches the surface, which is
        // `sun` less the still normal's cosine to it (that dims the body, not the disc: the Reference
        // traces the mirror and sees the whole disc wherever the sun is not hidden). The body keeps
        // the still normal's light.
        // lighting: Sun and shadows
        let facing = max(dot(water_lighting_normal(hit), normalize(frame.sun.xyz)), 0.02);
        // lighting: Water
        var mirror = traced.xyz;
        if traced.w < 0.5 {
            // lighting: Water
            mirror = water_sky(water.reflected, clamp(sun / facing, 0.0, 1.0), water.glint);
        }
        // lighting: Water
        light = mix(light, mirror, water.fresnel);
    }
    // lighting: Sky and atmosphere
    return hazed(light, hit.t, uv, ray.dir);
}

// The shading normal that the glossy lobe uses: the smooth normal where the normals pass made one,
// else the face's (water keeps its own path and never calls this).
fn glossy_normal(pixel: vec2<u32>, hit: Hit) -> vec3<f32> {
    let smoothed = textureLoad(shading_normals, pixel, 0);
    if frame.flags.x != 0u && smoothed.w > 0.5 {
        return smoothed.xyz;
    }
    return hit.normal;
}

// Primary's direct sun highlight (#404): the GGX lobe at the sun's centre, multiplied by the sun's
// weight from `shadows` (which already carries the visibility and the cosine of the sun's disc).
// That is the same sun visibility the diffuse term uses, so the highlight is right on the next
// frame and its noise is the denoiser's sun signal.
fn glossy_sun(colour: vec3<f32>, material: u32, normal: vec3<f32>, view_dir: vec3<f32>, sun: f32) -> vec3<f32> {
    let metal = metalness(material);
    let rough = roughness(material);
    let fade = specular_fade(rough, metal);
    if fade <= 0.0 || sun <= 0.0 {
        return vec3<f32>(0.0);
    }
    let f0 = specular_f0(colour, metal) * fade;
    let alpha = specular_alpha(rough);
    // lighting: Sun and shadows
    let to_sun = normalize(frame.sun.xyz);
    let brdf = specular_brdf(f0, alpha, normal, view_dir, to_sun);
    // lighting: Sun and shadows
    return PI * frame.sun_radiance.xyz * brdf * sun;
}

// The mirror direction of a glossy reflection, folded above the geometric face as a bounce is.
fn glossy_reflected(ray: Ray, hit: Hit, normal: vec3<f32>) -> vec3<f32> {
    var dir = reflect(ray.dir, normal);
    let side = dot(dir, hit.normal);
    if side < 0.0 {
        dir -= 2.0 * side * hit.normal;
    }
    return dir;
}

const GLOSSY_SEED = 0x676c6f73u;

// Primary's indirect glossy reflection (#404): the Fresnel-weighted environment, either the traced
// reflection ray's light (smooth Materials on a tier that traces) or the rough approximation from
// the sky table and the incident bounce light (`escaped_sky` along the mirror and `bounce_env`).
fn glossy_indirect(ray: Ray, hit: Hit, colour: vec3<f32>, normal: vec3<f32>, view_dir: vec3<f32>, bounce_env: vec3<f32>, traced: vec4<f32>) -> vec3<f32> {
    let material = hit.material;
    let metal = metalness(material);
    let rough = roughness(material);
    let fade = specular_fade(rough, metal);
    if fade <= 0.0 || is_water(material) || frame.light.y == 0u {
        return vec3<f32>(0.0);
    }
    let f0 = specular_f0(colour, metal) * fade;
    let ndotv = max(dot(normal, view_dir), 0.0);
    let f_env = fresnel_schlick_roughness(ndotv, f0, rough);
    var env = vec3<f32>(0.0);
    if traced.w > 0.5 {
        env = traced.xyz;
    } else {
        let dir = glossy_reflected(ray, hit, normal);
        // lighting: Sky and atmosphere
        let sky_env = escaped_sky(dir);
        // The rough lobe sees mostly the incident light the cache and the bounces already hold;
        // the sky along the mirror is mixed in for the smoother end (the floor of the tier).
        let rough_weight = smoothstep(0.35, 0.9, rough);
        env = mix(sky_env, bounce_env, rough_weight);
    }
    return f_env * env;
}

@compute @workgroup_size(8, 8)
fn shade_pass(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(output);
    // The primary kernel drew a debug view; the upscaler draws the history length one itself, over
    // the lit image. The cache's cells are drawn here, where the hit is known.
    if frame.params.z != 0u && frame.params.z != VIEW_HISTORY_LENGTH && frame.params.z != VIEW_CACHE_CELLS {
        return;
    }
    let in_bounds = id.x < size.x && id.y < size.y;
    if !in_bounds && frame.params.z != VIEW_CACHE_CELLS {
        return;
    }
    var ray: Ray;
    var hit: Hit = miss();
    if in_bounds {
        ray = camera_ray(id.xy, size, frame.jitter.xy);
        hit = load_hit(id.xy);
        if hit.hit {
            hit = with_position(ray, hit);
        }
    }
    if frame.params.z == VIEW_CACHE_CELLS {
        if in_bounds {
            var cells = vec3<f32>(0.0);
            if hit.hit {
                // lighting: Bounce light
                let cell = cache_incident(hit.voxel, hit.normal, hit.t);
                if cell.known {
                    cells = cache_cell_colour(hit.voxel, hit.normal, hit.t);
                }
            }
            textureStore(output, id.xy, vec4<f32>(cells, 1.0));
        }
        return;
    }
    var colour = vec3<f32>(0.0);
    var sun = 0.0;
    var gi = vec3<f32>(0.0);
    var water: WaterSurface;
    var traced = vec4<f32>(0.0);
    var specular = vec3<f32>(0.0);
    var normal = vec3<f32>(0.0, 1.0, 0.0);
    var view_dir = vec3<f32>(0.0, 1.0, 0.0);
    if hit.hit {
        if is_water(hit.material) {
            // The animated normal, the Fresnel term and the foam (water.wgsl), at the camera's first hit;
            // the body's own light is the still normal's, from the denoised signals below. Its albedo is
            // what `water_pass` saw through it, and the mirror's hit is its too.
            // lighting: Water
            water = water_surface(ray, hit, water_style(hit));
            // lighting: Water
            colour = water_body(textureLoad(water_albedo, id.xy, 0).xyz, water);
            // lighting: Water
            traced = textureLoad(water_mirror, id.xy, 0);
        } else {
            // lighting: Per-Voxel colour variation
            colour = surface_albedo(hit, false);
            normal = glossy_normal(id.xy, hit);
            view_dir = -ray.dir;
        }
        // lighting: Sun and shadows
        sun = denoised_sun(id.xy);
        // lighting: Bounce light
        gi = denoised_gi(id.xy);
        // The clouds over the place take their share of the key light, after the denoiser: a
        // cloud's shadow is no noise for it to filter, and it never smears one. (The sky's share is
        // taken once, where a bounce ray escapes to the sky: `gi_gather` and `gi_fill`.)
        // lighting: Clouds
        sun *= cloud_shadow_at(cloud_shadow_place(ray, hit)).x;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
    if in_bounds && hit.hit && !is_water(hit.material) {
        let bounce_env = select(gi, vec3<f32>(0.25), frame.light.y == 2u);
        specular = glossy_sun(colour, hit.material, normal, view_dir, sun)
            + glossy_indirect(ray, hit, colour, normal, view_dir, bounce_env, textureLoad(glossy, id.xy, 0));
    }
    if in_bounds {
        textureStore(output, id.xy, vec4<f32>(shade(ray, hit, colour, sun, gi, uv, water, traced, specular), 1.0));
    }
}

// How the water's pixels are seen (#369, ADR 0005's "Water" row), in a pass of its own, `water`, so
// that its cost has a line: for every pixel whose first hit is water, the albedo of the water seen
// straight on (water.wgsl: the bed within D through it, or the deep colour) and, on a tier that traces
// the reflection, the light of the one mirror ray's hit. Since #404 the same pass also traces the
// reflection of smooth non-water Materials on the machine's specular tier (a block's anchors shared
// in the workgroup, the rest of the block reading the anchor's result). A pixel of anything else
// does no water work.
//
// The mirror's hit is lit as the bounce's landings are: its emitted light, and its colour times the
// radiance cache's incident light there (`cache_incident`: the sun's and the bounces', counted once, in
// the cell), worked out for the pixel (`gi_fill`) and added to the cache where the cell has none, or
// has not been fed for a while; then the air along the mirror's segment (`hazed`), as the Reference
// hazes the mirror's first hit with its `mirror_t`. A mirror that finds no surface (the sky) is
// `shade_pass`'s: it knows the sun's weight at the pixel, which weighs the disc.
const WATER_SEED = 0x7761746du;

// The pixels of a workgroup share the traced glossy reflection of the top-left pixel of each
// `frame.specular.y` block, so a mid machine traces one ray in four and the game at the ceiling one
// ray a pixel (see `specular.rs`). The shared array is indexed by the local 8 x 8 lane.
var<workgroup> glossy_shared: array<vec4<f32>, 64>;

@compute @workgroup_size(8, 8)
fn water_pass(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(gbuffer);
    // The debug views that primary visibility drew are not lit (`shade_pass` returns for them too).
    if frame.params.z != 0u && frame.params.z != VIEW_HISTORY_LENGTH && frame.params.z != VIEW_CACHE_CELLS {
        return;
    }
    let in_bounds = id.x < size.x && id.y < size.y;
    var ray: Ray;
    var hit: Hit = miss();
    if in_bounds {
        ray = camera_ray(id.xy, size, frame.jitter.xy);
        hit = load_hit(id.xy);
        if hit.hit {
            hit = with_position(ray, hit);
        }
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);

    // The water's pixels: their see-through albedo, and their mirror on a tier that traces one.
    let water_hit = in_bounds && hit.hit && is_water(hit.material);
    var water_trace = false;
    var water_dir = vec3<f32>(0.0, 0.0, 1.0);
    var water_riser = false;
    if water_hit {
        let style = water_style(hit);
        // lighting: Per-Voxel colour variation
        let deep = surface_albedo(hit, false);
        // lighting: Water
        let see_through = water_see_through(ray, hit, deep, false, style);
        textureStore(water_albedo_out, id.xy, vec4<f32>(see_through, 1.0));
        if frame.water_tier.y == 1u {
            // lighting: Water
            let surface = water_surface(ray, hit, style);
            // A mirror of nothing (the foam takes all of it) is not traced.
            if surface.fresnel > 0.001 {
                water_trace = true;
                water_dir = surface.reflected;
                water_riser = surface.riser;
            }
        }
    }

    // The glossy reflection ray: a water pixel does none; the smooth non-water pixels trace one on
    // the anchors of the tier's block, and the rest of the block reuse it.
    let glossy_hit = in_bounds && hit.hit && !is_water(hit.material);
    let glossy_rough = select(1.0, roughness(hit.material), glossy_hit);
    let glossy_fade = select(0.0, specular_fade(glossy_rough, metalness(hit.material)), glossy_hit);
    let glossy_trace = glossy_hit && frame.light.y != 0u && glossy_fade > 0.0
        && frame.specular.x > 0.0 && glossy_rough <= frame.specular.x;
    let block = clamp(u32(frame.specular.y), 1u, 8u);
    let lx = id.x & 7u;
    let ly = id.y & 7u;
    let local = lx + ly * 8u;
    let anchor_local = (lx / block) * block + ((ly / block) * block) * 8u;
    let is_anchor = lx % block == 0u && ly % block == 0u;
    let glossy_anchor = glossy_trace && is_anchor;
    let trace_here = water_trace || glossy_anchor;
    var traced = vec4<f32>(0.0);
    if trace_here {
        let dir = select(glossy_reflected(ray, hit, glossy_normal(id.xy, hit)), water_dir, water_trace);
        let seed = select(pixel_hash(id.xy, GLOSSY_SEED), pixel_hash(id.xy, WATER_SEED), water_trace);
        traced = traced_reflection(ray, hit, dir, select(false, water_riser, water_trace), water_trace, uv, seed);
        if !water_trace && traced.w < 0.5 {
            // lighting: Sky and atmosphere
            traced = vec4<f32>(escaped_sky(dir), 1.0);
        }
    }
    if is_anchor {
        glossy_shared[local] = select(vec4<f32>(0.0), traced, glossy_anchor);
    }
    workgroupBarrier();
    if glossy_trace && !is_anchor {
        traced = glossy_shared[anchor_local];
    }
    if in_bounds {
        if is_water(hit.material) {
            textureStore(water_mirror_out, id.xy, select(vec4<f32>(0.0), traced, water_trace));
        } else {
            textureStore(glossy_out, id.xy, traced);
        }
    }
}

// The hit of a reflection ray (water's mirror or a glossy reflection), lit and hazed, with 1 in w;
// or 0 in w where the ray found the sky (and for a riser, whose mirror is the sky alone). One
// function for both, so the radiance cache's work is compiled once (#369, #404).
fn traced_reflection(ray: Ray, hit: Hit, dir: vec3<f32>, riser: bool, skip_stairs: bool, uv: vec2<f32>, pixel_seed: u32) -> vec4<f32> {
    if riser {
        return vec4<f32>(0.0);
    }
    let start = leave(ray, hit, dir);
    // A water mirror that finds its own staircase step traces past it, so a cliff or a fall behind
    // the step still shows (#386). A glossy reflection of a non-water surface does not.
    var mirror = start;
    var landed = miss();
    var skipped = 0.0;
    if skip_stairs {
        // lighting: Water
        let traced = trace_past_stairs(start, hit, frame.gi_reach.x);
        mirror = traced.ray;
        landed = traced.hit;
        skipped = traced.skipped;
    } else {
        // lighting: Glossy reflections
        landed = trace_within(start, frame.gi_reach.x);
    }
    if !landed.hit {
        return vec4<f32>(0.0);
    }
    var incident = vec3<f32>(0.0);
    if frame.light.y == 0u {
        incident = gi_sun(mirror, landed, sample_group(pixel_seed, frame.gi.x, GI_GROUP_FILL, false).zw);
    } else if frame.light.y == 2u {
        incident = vec3<f32>(0.25) + gi_sun(mirror, landed, sample_group(pixel_seed, frame.gi.x, GI_GROUP_FILL, false).zw);
    } else {
        // lighting: Bounce light
        let cell = cache_incident(landed.voxel, landed.normal, gi_distance(mirror, landed));
        incident = cell.light;
        let every = select(GI_REFRESH_ONE_IN, GI_REFRESH_ONE_IN_AFTER_EDIT, cell.boosted);
        let chosen = pixel_hash(vec2<u32>(pixel_seed, frame.gi.x), WATER_SEED) % every == 0u;
        if !cell.known || (cell.age > REFRESH_AGE && chosen) {
            let fresh = gi_fill(mirror, landed, pixel_seed);
            cache_add(cell, fresh);
            if !cell.known {
                incident = fresh;
            }
        }
    }
    // lighting: Emissive Voxels
    var light = emission(landed.material) * f32(frame.light.z);
    // lighting: Per-Voxel colour variation
    light += surface_albedo(landed, false) * incident;
    // Finite and what a half float holds, as the denoiser's samples are.
    light = select(vec3<f32>(0.0), min(light, vec3<f32>(60000.0)), light == light);
    // lighting: Sky and atmosphere
    return vec4<f32>(hazed(light, skipped + landed.t, uv, mirror.dir), 1.0);
}
