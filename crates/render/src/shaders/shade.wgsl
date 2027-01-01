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
// The traced glossy reflection (#404), written by the `specular` pass for polished surfaces on a tier
// that traces one and read by `shade_pass`; rgb is the reflected light, w is 1 when a ray was
// traced (else the pixel uses the rough sky/cache approximation).
@group(1) @binding(32) var glossy_out: texture_storage_2d<rgba16float, write>;
@group(1) @binding(31) var glossy: texture_2d<f32>;

// The incident light at `pixel`, from the denoiser's result.
fn denoised_gi(pixel: vec2<u32>) -> vec3<f32> {
    // A half-float plane holds it pre-exposed, a 32-bit one as it is: `z` says which.
    return textureLoad(denoised_light, pixel, 0).xyz * frame.pre_exposure.z;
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
    hit.level = g.w & 0xffu;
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
        // Far ground takes the normal of the ground under its grass (sun.wgsl, #806).
        var drawn: vec3<f32>;
        if is_water(hit.material) {
            drawn = water_lighting_normal(hit);
        } else {
            drawn = far_normal(hit, far_share_at(hit, hit.t));
        }
        normal = vec4<f32>(drawn, 1.0);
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
        // Far ground and grass take the smooth surface's sun (sun.wgsl, #806): their share of it.
        // lighting: Sun and shadows
        let part = far_sun_share(ray, hit);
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
            // The share that a ray that sees the sun counts by in `through`.
            var counts = 1.0;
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
            if part > 0.0 {
                // A face that the rules above give nothing comes in by its share alone.
                counts = select(part, 1.0, shoot);
                lobe = mix(select(0.0, lobe, shoot), max(facing, 0.0), part);
                shoot = shoot || lobe > 0.0;
            }
            if shoot {
                // lighting: Sun and shadows
                // lighting: Leaf translucency
                var vis = 0.0;
                if water_shadow {
                    vis = occluded_past_stairs(water_sun_ray(ray, hit, to_sun), hit, 3.4e38, frame.gi.w);
                } else {
                    vis = sun_seen(ray, hit, to_sun, normal, part, 3.4e38, frame.gi.w);
                }
                if vis > 0.0 {
                    lit += lobe * vis;
                    through += counts * vis;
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

// The sun at the falls' mist (#371, docs/water.md "Falls"): the share of the key light that reaches
// each foot's mist past the land, by the surfaces' own shadow rays, one invocation a fall. The rays
// start on a ring across the mist and in its middle, low in the ball and high in it, so that a
// cliff's shadow dims the mist by the part of it that it covers. The cloud pass reads the two shares
// (`march_mist`).
const MIST_FEET = 24u;
// A ray that is stopped this near, in Voxels, started in rock or in the falling water: what is there
// is not mist that is seen, so it has no say in the share.
const MIST_IN_ROCK = 2.0;
// Where across the mist, in its spreads, the rays of one height start.
const MIST_SUN_ACROSS = array<vec2<f32>, 9>(
    vec2<f32>(0.0, 0.0),
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.707, 0.707),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(-0.707, 0.707),
    vec2<f32>(-1.0, 0.0),
    vec2<f32>(-0.707, -0.707),
    vec2<f32>(0.0, -1.0),
    vec2<f32>(0.707, -0.707),
);

struct MistFeet {
    // Each foot, in metres from the Planet's centre.
    foot: array<vec4<f32>, MIST_FEET>,
    // Its mist's spread across and height, in metres, in x and y.
    size: array<vec4<f32>, MIST_FEET>,
}

@group(1) @binding(40) var<uniform> mist_feet: MistFeet;
// One texel for each foot: the share of the sun low in its mist and high in it. A texture, so the
// module's storage buffers stay within the count the brick pages are sized by (paging.rs).
@group(1) @binding(41) var mist_sun_out: texture_storage_2d<rgba32float, write>;

// The share of the key light that reaches the places about `middle`, `across` metres to each side
// along `side` and `other`.
fn mist_sunlit(middle: vec3<f32>, side: vec3<f32>, other: vec3<f32>, across: f32) -> f32 {
    var lit = 0.0;
    var seen = 0.0;
    for (var k = 0u; k < 9u; k++) {
        let o = MIST_SUN_ACROSS[k] * across;
        let at = (middle + side * o.x + other * o.y) * AIR_VOXELS_PER_METRE;
        var ray: Ray;
        ray.cell = vec3<i32>(floor(at));
        ray.origin = at - floor(at);
        // lighting: Sun and shadows
        ray.dir = normalize(frame.sun.xyz);
        // lighting: Sun and shadows
        let through = trace_through(ray, 3.4e38, frame.gi.w);
        if through.hit.hit && through.hit.t < MIST_IN_ROCK {
            continue;
        }
        seen += 1.0;
        // lighting: Sun and shadows
        lit += select(through.transmittance, 0.0, through.hit.hit);
    }
    return lit / max(seen, 1.0);
}

@compute @workgroup_size(1)
fn mist_sun(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i >= MIST_FEET {
        return;
    }
    let foot = mist_feet.foot[i].xyz;
    let size = mist_feet.size[i].xy;
    let up = normalize(foot);
    let side = normalize(cross(up, select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(up.x) > 0.9)));
    let other = cross(up, side);
    let low = mist_sunlit(foot + up * (0.35 * size.y), side, other, size.x);
    let high = mist_sunlit(foot + up * (1.6 * size.y), side, other, size.x);
    textureStore(mist_sun_out, vec2<u32>(i, 0u), vec4<f32>(low, high, 0.0, 0.0));
}

// The light leaving the hit, towards the camera; `colour` is its surface_albedo, `sun` the weight of
// the sun's light there (`shadows`) and `gi` the incident light from everything else (`gi_trace`,
// gi.wgsl); `uv` is the pixel's place in the image, 0 to 1, which the air between it and the camera
// is looked up by (sky.wgsl). `water` is the water's surface (water.wgsl) where the hit is on water:
// the body, `colour` with its foam, takes (1 - fresnel) of the light, and what the mirror sees of the
// sky takes the rest (ADR 0005's "Water" row). `traced` is the mirror ray's hit, lit (`water_pass`), where
// the tier traces one and it found a surface: the mirror is that, and not the sky, and the sun's disc is
// not in it (a surface hides it). A hit that is not on water passes a mirror of nothing.
fn shade(ray: Ray, hit: Hit, colour: vec3<f32>, sun: f32, gi: vec3<f32>, uv: vec2<f32>, water: WaterSurface, traced: vec4<f32>, specular: vec3<f32>, kept: vec3<f32>) -> vec3<f32> {
    if !hit.hit {
        // lighting: Sky and atmosphere
        return sky(ray.dir);
    }
    // The light of the bounces, the sky and the emitters on the surface is `gi`'s; the flat 0.25 that
    // stood in for it before #54 (`frame.light.y` 2) is the bench's "before" and nothing else's.
    // lighting: Bounce light
    // lighting: Ambient term
    let bounce = select(gi, vec3<f32>(0.25), frame.light.y == 2u);
    // The Lambertian part is the Material's colour less its metallic share and less the share the
    // glossy lobe reflects (`kept`, `diffuse_kept`); the lobe's own light is in `specular` (#404).
    // lighting: Glossy reflections
    let diffuse_colour = colour * (1.0 - metalness(hit.material)) * kept;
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
            mirror = water_sky(water.reflected, water.plane, water.glitter, clamp(sun / facing, 0.0, 1.0), water.glint);
        }
        // lighting: Water
        light = mix(light, mirror, water.fresnel);
    }
    // lighting: Sky and atmosphere
    return low_haze(hazed(light, hit.t, uv, ray.dir), hit.t, ray.dir);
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

// Primary's direct sun highlight (#404): the GGX lobe's response to the sun's disc by formula
// (`disc_highlight`), multiplied by the sun's weight from `shadows` (which already carries the
// visibility and the cosine of the sun's disc). That is the same sun visibility the diffuse term
// uses, so the highlight is right on the next frame and its noise is the denoiser's sun signal.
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
    let brdf = disc_highlight(f0, alpha, normal, view_dir, to_sun, frame.sun.w);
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

// The light around a surface along `dir`, for a lobe that sends no ray (#404): the sky above the
// horizon, as far as the face sees the sky there (the share of its cache cell's samples that
// escaped, `CacheCell::sky`), and below it the surfaces around the face, the sunlit ground before a
// wall or the shaded floor at golden hour: what the cell's samples got from them
// (`CacheCell::surfaces`) over the share of the samples that met one. The edge between them is as
// wide as the lobe. A face with no cell yet takes the bounce light, so a cave never starts out lit
// by the sky.
fn glossy_surroundings(face: vec3<f32>, dir: vec3<f32>, alpha: f32, bounce_env: vec3<f32>, cell: CacheCell) -> vec3<f32> {
    if !cell.known {
        return bounce_env;
    }
    let up = select(vec3<f32>(0.0, 1.0, 0.0), atmo.up.xyz, atmosphere_on());
    let facing_up = dot(face, up);
    // The share of a face's cosine-weighted hemisphere that is above the horizon, over flat ground.
    let above = 0.5 * (1.0 + facing_up);
    let surfaces = cell.surfaces / max(1.0 - cell.sky, 0.25);
    let open = clamp(cell.sky / max(above, 1e-3), 0.0, 1.0);
    if open <= 0.0 {
        return surfaces;
    }
    let width = clamp(2.0 * alpha, 0.1, 0.8);
    // A face that looks up has no ground below it: its whole lobe is the sky and what hides it.
    let window = mix(smoothstep(-width, width, dot(dir, up)), 1.0, max(facing_up, 0.0));
    // lighting: Sky and atmosphere
    let sky = reflected_sky(dir);
    return mix(surfaces, sky, open * window);
}

// The cache's cell as a glossy surface reads it (`glossy_surroundings`): its sky share and its
// surfaces' light blended between the four cells of the face's plane nearest to the hit. A cell is
// 40 cm across or more, and a rough metal that took one cell a pixel showed each as a flat block.
// A cell the table does not have yet leaves its share to the others.
fn glossy_cell(ray: Ray, hit: Hit) -> CacheCell {
    // lighting: Bounce light
    var cell = cache_incident(hit.voxel, hit.normal, hit.t);
    let side = 8 << cache_level(hit.t);
    let inside = clamp(hit.position - vec3<f32>(hit.voxel - ray.cell), vec3<f32>(0.0), vec3<f32>(1.0));
    let axis = cache_face(hit.normal) >> 1u;
    let along = vec2<u32>((axis + 1u) % 3u, (axis + 2u) % 3u);
    // Which neighbour along each of the face's axes, and how much of it.
    var toward = vec2<i32>(0);
    var share = vec2<f32>(0.0);
    for (var i = 0u; i < 2u; i++) {
        let a = along[i];
        let from_centre = (f32(hit.voxel[a] & (side - 1)) + inside[a]) / f32(side) - 0.5;
        toward[i] = select(side, -side, from_centre < 0.0);
        share[i] = abs(from_centre);
    }
    var sky = 0.0;
    var surfaces = vec3<f32>(0.0);
    var total = 0.0;
    for (var k = 0u; k < 4u; k++) {
        var voxel = hit.voxel;
        var weight = 1.0;
        for (var i = 0u; i < 2u; i++) {
            if (k & (1u << i)) != 0u {
                voxel[along[i]] += toward[i];
                weight *= share[i];
            } else {
                weight *= 1.0 - share[i];
            }
        }
        var found = cell;
        if k != 0u {
            // lighting: Bounce light
            found = cache_incident(voxel, hit.normal, hit.t);
        }
        if found.known {
            sky += weight * found.sky;
            surfaces += weight * found.surfaces;
            total += weight;
        }
    }
    cell.known = total > 0.0;
    cell.sky = sky / max(total, 1e-6);
    cell.surfaces = surfaces / max(total, 1e-6);
    return cell;
}

// Primary's indirect glossy reflection (#404): the lobe's share of the surrounding light
// (`specular_dfg`) times that light. The surroundings are `glossy_surroundings` along the lobe's
// dominant direction, which leans from the mirror toward the normal as the lobe widens; the
// `specular` pass's mirror ray takes over from them as far as `mirror_weight` says (on a tier that
// traces one).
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
    let dfg = specular_dfg(f0, rough, ndotv);
    let alpha = specular_alpha(rough);
    // The peak of a rough GGX lobe (Lagarde and de Rousiers, "Moving Frostbite to PBR", 2014).
    let lean = (1.0 - alpha) * (sqrt(1.0 - alpha) + alpha);
    let dir = normalize(mix(normal, glossy_reflected(ray, hit, normal), lean));
    // Without bounce light there is no cache: the sky along the lobe as it is.
    // lighting: Sky and atmosphere
    var surroundings = reflected_sky(dir);
    if frame.light.y == 1u {
        // lighting: Bounce light
        let cell = glossy_cell(ray, hit);
        surroundings = glossy_surroundings(hit.normal, dir, alpha, bounce_env, cell);
    }
    // The widest lobes reach all round: their light is the hemisphere's mean.
    let rough_env = mix(surroundings, bounce_env, smoothstep(0.5, 1.0, rough));
    // Without the `specular` pass the texture holds nothing of this frame.
    let mirrored = select(0.0, mirror_weight(rough), frame.specular.x > 0.5 && traced.w > 0.5);
    return dfg * mix(rough_env, traced.xyz, mirrored);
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
    // The share of the diffuse light the surface keeps beside its glossy lobe.
    var kept = vec3<f32>(1.0);
    var normal = vec3<f32>(0.0, 1.0, 0.0);
    var view_dir = vec3<f32>(0.0, 1.0, 0.0);
    if hit.hit {
        if is_water(hit.material) {
            // The animated normal, the Fresnel term and the foam (water.wgsl), at the camera's first hit;
            // the body's own light is the still normal's, from the denoised signals below. Its albedo is
            // what `water_pass` saw through it, and the mirror's hit is its too.
            // lighting: Water
            water = water_surface(ray, hit, water_style(hit), pixel_angle(size.y));
            // lighting: Water
            colour = water_body(textureLoad(water_albedo, id.xy, 0).xyz, water);
            // lighting: Water
            traced = textureLoad(water_mirror, id.xy, 0);
            traced = vec4<f32>(from_stored(traced.xyz), traced.w);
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
        var mirrored = textureLoad(glossy, id.xy, 0);
        mirrored = vec4<f32>(from_stored(mirrored.xyz), mirrored.w);
        let metal = metalness(hit.material);
        let rough = roughness(hit.material);
        // lighting: Glossy reflections
        kept = diffuse_kept(specular_f0(colour, metal) * specular_fade(rough, metal), rough, max(dot(normal, view_dir), 0.0));
        specular = glossy_sun(colour, hit.material, normal, view_dir, sun)
            + glossy_indirect(ray, hit, colour, normal, view_dir, bounce_env, mirrored);
    }
    // Alpha is how much of the Moon's tint the pixel takes (post.wgsl): none for the sky.
    // lighting: Sun and shadows
    let tinted = select(0.0, moon_tinted(gi + frame.sun_radiance.xyz * sun), hit.hit);
    textureStore(output, id.xy, vec4<f32>(to_stored(shade(ray, hit, colour, sun, gi, uv, water, traced, specular, kept)), tinted));
}

// How the water's pixels are seen (#369, ADR 0005's "Water" row), in a pass of its own, `water`, so
// that its cost has a line: for every pixel whose first hit is water, the albedo of the water seen
// straight on (water.wgsl: the bed within D through it, or the deep colour) and, on a tier that traces
// the reflection, the light of the one mirror ray's hit. A pixel of anything else does no work.
//
// The mirror's hit is lit as the bounce's landings are (`traced_reflection`). A mirror that finds no
// surface (the sky) is `shade_pass`'s: it knows the sun's weight at the pixel, which weighs the disc.
const WATER_SEED = 0x7761746du;

@compute @workgroup_size(8, 8)
fn water_pass(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(gbuffer);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    var hit = load_hit(id.xy);
    // The debug views that primary visibility drew are not lit (`shade_pass` returns for them too).
    if frame.params.z != 0u && frame.params.z != VIEW_HISTORY_LENGTH && frame.params.z != VIEW_CACHE_CELLS {
        return;
    }
    if !hit.hit || !is_water(hit.material) {
        return;
    }
    let ray = camera_ray(id.xy, size, frame.jitter.xy);
    hit = with_position(ray, hit);
    let style = water_style(hit);
    // lighting: Per-Voxel colour variation
    let deep = surface_albedo(hit, false);
    // lighting: Water
    let see_through = water_see_through(ray, hit, deep, false, style);
    textureStore(water_albedo_out, id.xy, vec4<f32>(see_through, 1.0));
    var traced = vec4<f32>(0.0);
    if frame.water_tier.y == 1u {
        // lighting: Water
        let surface = water_surface(ray, hit, style, pixel_angle(size.y));
        // A mirror of nothing (the foam takes all of it) is not traced. A riser of the sea's
        // staircase mirrors the sky alone (water.wgsl), as the Reference's does.
        if surface.fresnel > 0.001 && !surface.riser {
            let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
            traced = traced_reflection(water_leave(ray, hit, surface), hit, true, uv, pixel_hash(id.xy, WATER_SEED));
        }
    }
    textureStore(water_mirror_out, id.xy, vec4<f32>(to_stored(traced.xyz), traced.w));
}

const GLOSSY_SEED = 0x676c6f73u;

// The one mirror ray of polished surfaces (#404), in a pass of its own, `specular`, dispatched on
// the tier that traces it: for every pixel whose first hit shines and is smooth enough for the ray
// to stand for part of its surroundings (`mirror_weight`), the light along the mirror direction,
// lit as a water mirror's hit is, or the sky's. 0 in w everywhere else.
@compute @workgroup_size(8, 8)
fn specular(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(gbuffer);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    // The debug views that primary visibility drew are not lit (`shade_pass` returns for them too).
    if frame.params.z != 0u && frame.params.z != VIEW_HISTORY_LENGTH && frame.params.z != VIEW_CACHE_CELLS {
        return;
    }
    var hit = load_hit(id.xy);
    var traced = vec4<f32>(0.0);
    if frame.specular.x > 0.5 && frame.light.y != 0u && hit.hit && !is_water(hit.material) {
        let rough = roughness(hit.material);
        if specular_fade(rough, metalness(hit.material)) > 0.0 && mirror_weight(rough) > 0.0 {
            let ray = camera_ray(id.xy, size, frame.jitter.xy);
            hit = with_position(ray, hit);
            let dir = glossy_reflected(ray, hit, glossy_normal(id.xy, hit));
            let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
            traced = traced_reflection(leave(ray, hit, dir), hit, false, uv, pixel_hash(id.xy, GLOSSY_SEED));
            if traced.w < 0.5 {
                // lighting: Sky and atmosphere
                traced = vec4<f32>(reflected_sky(dir), 1.0);
            }
        }
    }
    textureStore(glossy_out, id.xy, vec4<f32>(to_stored(traced.xyz), traced.w));
}

// The hit of a reflection ray (water's mirror or a polished surface's), lit and hazed, with 1 in w;
// or 0 in w where the ray found the sky. It is lit as the bounce's landings are: its emitted light,
// and its colour times the radiance cache's incident light there (`cache_incident`: the sun's and the
// bounces', counted once, in the cell), worked out for the pixel (`gi_fill`) and added to the cache
// where the cell has none, or has not been fed for a while; then the air along the ray's segment
// (`hazed`), as the Reference hazes the mirror's first hit with its `mirror_t`.
fn traced_reflection(start: Ray, hit: Hit, skip_stairs: bool, uv: vec2<f32>, pixel_seed: u32) -> vec4<f32> {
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
                incident = fresh.light;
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
    let far = skipped + landed.t;
    return vec4<f32>(low_haze(hazed(light, far, uv, mirror.dir), far, mirror.dir), 1.0);
}
