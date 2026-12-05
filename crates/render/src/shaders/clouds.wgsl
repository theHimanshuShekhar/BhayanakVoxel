// SPIKE (#323), throwaway: clouds for the cost spike. Joined after atmosphere_model.wgsl (see
// shaders.rs `CLOUDS`). Nothing here reads the Planet's bricks: the pass reads the G-buffer's hit
// distance, the lit image and textures, so it is the same on the hardware and compute backends.
//
// Units: metres, from the Planet's centre. Kernels:
//   noise_init     the tileable 3D noise (once)
//   grid_fill      the camera-following density grid (one level), a cache of `ext_at(p, false)`
//   shadow_fill    the Beer shadow map from the key light
//   shadow_apply   multiplies the sun's weight at each hit by the cloud shadow
//   march          the cloud march at a fraction of the internal resolution
//   resolve        the cloud's own temporal history, reprojected at the front depth
//   composite      L = L_cloud + T_cloud * L_surface at the internal resolution
//   probe          the density at caller-given points (the bench finds its places with it)
// and the Reference's (`ref_*`, appended by shaders.rs from clouds_ref.wgsl).

struct Camera {
    cell: vec4<i32>,
    origin: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    forward: vec4<f32>,
    params: vec4<f32>,
}

struct CloudU {
    // The camera, planet-centred, in metres; the weather time in seconds.
    cam: vec4<f32>,
    // The unit vector towards the key light, then the Planet's radius in metres.
    key_dir: vec4<f32>,
    // The key light's radiance (a multiple of a surface's colour), then 1 if the key is the moon.
    key_rad: vec4<f32>,
    // The march's size, the internal size.
    sizes: vec4<u32>,
    // The regime (1: A, 2: B), the octaves, 1 if the grid is used, flags (1: counters, 2: history,
    // 4: hit shadows read, 8: look-dev truth).
    cfg: vec4<u32>,
    // The frame, the block (2 or 4), the grid is valid, light steps.
    run: vec4<u32>,
    // The near steps, the step growth per metre, the detail range, the impostor's start (0: off).
    march: vec4<f32>,
    // Two layers: base, top, cover, kind (0 cumulus, 1 deck, 2 cirrus); scale (extinction per
    // metre at density 1), the map's cell in metres, then two unused.
    layer0: vec4<f32>,
    layer0b: vec4<f32>,
    layer1: vec4<f32>,
    layer1b: vec4<f32>,
    // The wind's velocity in metres a second, then the weather's size scale.
    wind: vec4<f32>,
    // The grid: its first texel's corner (planet-centred), then the horizontal cell; the axes.
    grid_o: vec4<f32>,
    grid_e: vec4<f32>,
    grid_n: vec4<f32>,
    grid_u: vec4<f32>,
    grid_dim: vec4<f32>,
    // The shadow map: its centre and half extent; its right and up; the light's direction of
    // travel and the lift of the plane towards the light.
    sm_o: vec4<f32>,
    sm_r: vec4<f32>,
    sm_u: vec4<f32>,
    sm_d: vec4<f32>,
    // The previous frame's camera (planet-centred), its right, up and forward, and tan(fov/2).
    prev_cam: vec4<f32>,
    prev_right: vec4<f32>,
    prev_up: vec4<f32>,
    prev_fwd: vec4<f32>,
    // The sun-free sky at the zenith and at the horizon (set by the CPU from nothing: the shader
    // reads the table), the impostor's fade width, the reference's samples so far, then one unused.
    extra: vec4<f32>,
}

@group(1) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(2) var<uniform> cu: CloudU;
@group(1) @binding(3) var gbuffer: texture_2d<u32>;
@group(1) @binding(4) var lit_in: texture_2d<f32>;
@group(1) @binding(5) var out_img: texture_storage_2d<rgba16float, write>;
@group(1) @binding(6) var cur_w: texture_storage_2d<rgba16float, write>;
@group(1) @binding(7) var cur_aux_w: texture_storage_2d<rg32float, write>;
@group(1) @binding(8) var hist_r: texture_2d<f32>;
@group(1) @binding(9) var hist_aux_r: texture_2d<f32>;
@group(1) @binding(10) var hist_w: texture_storage_2d<rgba16float, write>;
@group(1) @binding(11) var<uniform> atmo: Atmo;
@group(1) @binding(12) var sky_view: texture_2d<f32>;
@group(1) @binding(13) var aerial_scatter: texture_3d<f32>;
@group(1) @binding(14) var aerial_transmittance: texture_3d<f32>;
@group(1) @binding(15) var ground_sky: texture_2d<f32>;
@group(1) @binding(16) var<storage, read> sky_cdf: array<f32>;
@group(1) @binding(17) var sky_sampler: sampler;
@group(1) @binding(18) var hist_aux_w: texture_storage_2d<rg32float, write>;
@group(1) @binding(19) var cur_r: texture_2d<f32>;
@group(1) @binding(20) var cur_aux_r: texture_2d<f32>;
@group(1) @binding(21) var noise: texture_3d<f32>;
@group(1) @binding(22) var nsamp: sampler;
@group(1) @binding(23) var<storage, read_write> counters: array<atomic<u32>, 32>;
@group(1) @binding(24) var grid_w: texture_storage_3d<rgba16float, write>;
@group(1) @binding(25) var grid_r: texture_3d<f32>;
@group(1) @binding(26) var shadow_w: texture_storage_2d<rgba16float, write>;
@group(1) @binding(27) var shadow_map: texture_2d<f32>;
@group(1) @binding(28) var sun_rw: texture_storage_2d<r32float, read_write>;
@group(1) @binding(29) var<storage, read> probe_in: array<vec4<f32>>;
@group(1) @binding(30) var noise_w: texture_storage_3d<rgba8unorm, write>;
@group(1) @binding(31) var<storage, read_write> probe_out: array<vec4<f32>>;
@group(1) @binding(32) var<storage, read_write> ref_acc: array<vec4<f32>>;
@group(1) @binding(33) var<storage, read> ref_acc_r: array<vec4<f32>>;
@group(1) @binding(34) var ref_hdr_in: texture_2d<f32>;
@group(1) @binding(35) var ref_out_w: texture_storage_2d<rgba16float, write>;

const PI = 3.14159265358979;
const VOXELS_PER_METRE = 20.0;
const AIR_VOXELS_PER_METRE = 20.0;
const NO_DEPTH = 1.0e9;

// Counters (see clouds.rs `Counters`).
const C_RAYS = 0u;
const C_STEPS = 1u;
const C_STEPS_MAX = 2u;
const C_PIXELS = 3u;
const C_HIST_VALID = 4u;
const C_HIST_CLAMPED = 5u;
const C_HIST_DEPTH_REJECT = 6u;
const C_INSIDE = 7u;
const C_LIGHT_SAMPLES = 8u;
const C_DENSITY_EVALS = 9u;
const C_GRID_HITS = 10u;
const C_IMPOSTOR_RAYS = 11u;
const C_CLOUD_PIXELS = 12u;
const C_HIST_NEW = 13u;
const C_BAD = 15u;
const C_LMAX = 14u;
// The Reference's.
const C_R_RAYS = 16u;
const C_R_NULL = 17u;
const C_R_REAL = 18u;
const C_R_RATIO_STEPS = 19u;
const C_R_COLLISIONS_MAX = 20u;
const C_R_BOUNCE_RAYS = 21u;
const C_R_BOUNCE_STEPS = 22u;
const C_R_BOUNCE_LIVE = 24u;
const C_R_SHADOW_RAYS = 25u;

fn counters_on() -> bool {
    return (cu.cfg.w & 1u) != 0u;
}

fn count(i: u32, by: u32) {
    if counters_on() {
        atomicAdd(&counters[i], by);
    }
}

// ------------------------------------------------------------------------------------------
// The tileable noise: rgba8, 64^3, repeating. r: value-noise fbm; g, b, a: Worley billows of
// rising frequency (inverted nearest-point distance, so 1 is a cell's centre).

fn hash_u(v: vec3<u32>) -> u32 {
    var h = v.x * 0x8da6b343u ^ v.y * 0xd8163841u ^ v.z * 0xcb1ab31fu;
    h ^= h >> 15u;
    h *= 0x2c1b3c6du;
    h ^= h >> 12u;
    h *= 0x297a2d39u;
    h ^= h >> 15u;
    return h;
}

fn hash01(v: vec3<u32>) -> f32 {
    return f32(hash_u(v) >> 8u) / 16777216.0;
}

fn wrap3(i: vec3<i32>, period: i32) -> vec3<u32> {
    return vec3<u32>(((i % period) + period) % period);
}

fn vnoise_t(p: vec3<f32>, period: i32) -> f32 {
    let i = vec3<i32>(floor(p));
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash01(wrap3(i, period));
    let b = hash01(wrap3(i + vec3<i32>(1, 0, 0), period));
    let c = hash01(wrap3(i + vec3<i32>(0, 1, 0), period));
    let d = hash01(wrap3(i + vec3<i32>(1, 1, 0), period));
    let e = hash01(wrap3(i + vec3<i32>(0, 0, 1), period));
    let g = hash01(wrap3(i + vec3<i32>(1, 0, 1), period));
    let h = hash01(wrap3(i + vec3<i32>(0, 1, 1), period));
    let k = hash01(wrap3(i + vec3<i32>(1, 1, 1), period));
    return mix(mix(mix(a, b, u.x), mix(c, d, u.x), u.y), mix(mix(e, g, u.x), mix(h, k, u.x), u.y), u.z);
}

fn worley_t(p: vec3<f32>, period: i32) -> f32 {
    let i = vec3<i32>(floor(p));
    let f = fract(p);
    var best = 4.0;
    for (var z = -1; z <= 1; z++) {
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let o = vec3<i32>(x, y, z);
                let c = wrap3(i + o, period);
                let pt = vec3<f32>(o) + vec3<f32>(
                    hash01(c + vec3<u32>(11u, 0u, 0u)),
                    hash01(c + vec3<u32>(0u, 23u, 0u)),
                    hash01(c + vec3<u32>(0u, 0u, 37u)),
                );
                best = min(best, length(pt - f));
            }
        }
    }
    return 1.0 - clamp(best, 0.0, 1.0);
}

@compute @workgroup_size(4, 4, 4)
fn noise_init(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(noise_w);
    if id.x >= size.x || id.y >= size.y || id.z >= size.z {
        return;
    }
    let u = (vec3<f32>(id) + 0.5) / vec3<f32>(size);
    var fbm = 0.0;
    var amp = 0.5;
    var norm = 0.0;
    for (var o = 0; o < 4; o++) {
        let cells = 4 << u32(o);
        fbm += amp * vnoise_t(u * f32(cells), cells);
        norm += amp;
        amp *= 0.5;
    }
    let g = worley_t(u * 4.0, 4) * 0.625 + worley_t(u * 8.0, 8) * 0.25 + worley_t(u * 16.0, 16) * 0.125;
    let b = worley_t(u * 8.0, 8) * 0.625 + worley_t(u * 16.0, 16) * 0.25 + worley_t(u * 32.0, 32) * 0.125;
    let a = worley_t(u * 16.0, 16) * 0.625 + worley_t(u * 24.0, 24) * 0.25 + worley_t(u * 32.0, 32) * 0.125;
    textureStore(noise_w, id, vec4<f32>(fbm / norm, g, b, a));
}

fn nz(p: vec3<f32>) -> vec4<f32> {
    return textureSampleLevel(noise, nsamp, p, 0.0);
}

// ------------------------------------------------------------------------------------------
// The density (Nubis style): a height profile by kind, shaped by a 2D weather/cover field (a
// fixed procedural one stands in for the Weather model, drifting with the wind) and eroded by
// the tileable noise.

fn remap(v: f32, a: f32, b: f32, c: f32, d: f32) -> f32 {
    return c + (v - a) / (b - a) * (d - c);
}

struct Layer {
    base: f32,
    top: f32,
    cover: f32,
    kind: f32,
    scale: f32,
    cell: f32,
}

fn layer_of(i: u32) -> Layer {
    var l: Layer;
    let a = select(cu.layer0, cu.layer1, i == 1u);
    let b = select(cu.layer0b, cu.layer1b, i == 1u);
    l.base = a.x;
    l.top = a.y;
    l.cover = a.z;
    l.kind = a.w;
    l.scale = b.x;
    l.cell = b.y;
    return l;
}

fn layer_count() -> u32 {
    return select(1u, 2u, cu.cfg.x == 2u);
}

// The weather field: cover at several scales, contrast-stretched (value noise sits near 0.5).
fn weather(q: vec3<f32>, cell: f32) -> f32 {
    let w = nz(q / (cell * 14.0)).r * 0.5 + nz(q / (cell * 4.7) + vec3<f32>(0.37, 0.11, 0.73)).r * 0.32
        + nz(q / (cell * 1.6) + vec3<f32>(0.71, 0.53, 0.29)).r * 0.18;
    return clamp((w - 0.5) * 2.6 + 0.5, 0.0, 1.0);
}

// The cover where the synoptic field says it is cloudy.
fn cover_of(q: vec3<f32>, cell: f32, cover: f32) -> f32 {
    let syn = clamp((nz(q / (cell * 40.0) + vec3<f32>(0.23, 0.61, 0.07)).r - 0.25) * 4.0, 0.6, 1.5);
    return clamp(cover * syn, 0.0, 1.0);
}

// The extinction per metre of layer `l` at `p` (radius r, direction dir).
fn layer_ext(p: vec3<f32>, r: f32, dir: vec3<f32>, l: Layer, detail: bool) -> f32 {
    let hf = (r - cu.key_dir.w - l.base) / (l.top - l.base);
    if hf <= 0.0 || hf >= 1.0 {
        return 0.0;
    }
    let drift = cu.wind.xyz * cu.cam.w;
    let q = dir * cu.key_dir.w + drift;
    let cell = l.cell;
    // The weather: cover at several scales, and the synoptic modulation (where it is cloudy).
    let w = weather(q, cell);
    let cov = cover_of(q, cell, l.cover);
    var g = 0.0;
    var wh = w;
    if l.kind < 0.5 {
        g = smoothstep(0.0, 0.08, hf) * smoothstep(1.0, 0.55, hf);
        wh = w - hf * 0.22;
    } else if l.kind < 1.5 {
        g = smoothstep(0.0, 0.2, hf) * smoothstep(1.0, 0.65, hf);
    } else {
        g = smoothstep(0.0, 0.3, hf) * smoothstep(1.0, 0.5, hf);
    }
    let base = clamp(remap(wh, 1.0 - cov, 1.0, 0.0, 1.0), 0.0, 1.0) * g;
    if base <= 0.0 {
        return 0.0;
    }
    let pk = p + drift;
    var shape_noise = nz(pk / (cell * 0.22)).g;
    if l.kind > 1.5 {
        // Cirrus: streaks along the wind.
        shape_noise = nz(pk / vec3<f32>(cell * 0.9, cell * 0.12, cell * 0.9)).g;
    }
    var d = clamp(remap(base, (1.0 - shape_noise) * 0.55, 1.0, 0.0, 1.0), 0.0, 1.0);
    if detail && d > 0.0 {
        let wisps = nz(pk / (cell * 0.02) + vec3<f32>(0.0, cu.cam.w * 0.01, 0.0));
        d = clamp(d - wisps.b * 0.28 * (1.0 - d), 0.0, 1.0);
        if cu.cfg.y >= 2u && d > 0.0 {
            d = clamp(d - wisps.a * 0.12 * (1.0 - d), 0.0, 1.0);
        }
    }
    return d * l.scale;
}

fn ext_at(p: vec3<f32>, detail: bool) -> f32 {
    let r = length(p);
    let dir = p / r;
    var e = 0.0;
    for (var i = 0u; i < layer_count(); i++) {
        e += layer_ext(p, r, dir, layer_of(i), detail);
    }
    return e;
}

// The same, for the light and shadow marches: the grid if it holds the point, else the function.
fn ext_light(p: vec3<f32>) -> f32 {
    if cu.cfg.z != 0u && cu.run.z != 0u {
        let rel = p - cu.grid_o.xyz;
        let g = vec3<f32>(dot(rel, cu.grid_e.xyz) / cu.grid_o.w, dot(rel, cu.grid_n.xyz) / cu.grid_o.w, dot(rel, cu.grid_u.xyz) / cu.grid_e.w);
        let dim = cu.grid_dim.xyz;
        if all(g > vec3<f32>(0.5)) && all(g < dim - vec3<f32>(0.5)) {
            count(C_GRID_HITS, 1u);
            return textureSampleLevel(grid_r, nsamp, g / dim, 0.0).x;
        }
    }
    count(C_DENSITY_EVALS, 1u);
    return ext_at(p, false);
}

@compute @workgroup_size(4, 4, 4)
fn grid_fill(@builtin(global_invocation_id) id: vec3<u32>) {
    let dim = vec3<u32>(cu.grid_dim.xyz);
    if id.x >= dim.x || id.y >= dim.y || id.z >= dim.z {
        return;
    }
    let g = vec3<f32>(id) + 0.5;
    let p = cu.grid_o.xyz + cu.grid_e.xyz * (g.x * cu.grid_o.w) + cu.grid_n.xyz * (g.y * cu.grid_o.w) + cu.grid_u.xyz * (g.z * cu.grid_e.w);
    textureStore(grid_w, id, vec4<f32>(ext_at(p, false), 0.0, 0.0, 0.0));
}

// ------------------------------------------------------------------------------------------
// Rays and shells.

// Near and far distance of the ray against a sphere of radius r about the centre; far < 0 if it
// misses.
fn sphere_hit(ro: vec3<f32>, rd: vec3<f32>, r: f32) -> vec2<f32> {
    let b = dot(ro, rd);
    let lr = length(ro);
    let c = (lr - r) * (lr + r);
    let h = b * b - c;
    if h < 0.0 {
        return vec2<f32>(-1.0, -1.0);
    }
    let s = sqrt(h);
    return vec2<f32>(-b - s, -b + s);
}

// The ray's segment inside the shell between radii r0 and r1, from distance 0: (start, end), or
// end <= start if there is none. Where the ray meets the ground-side sphere first, it ends there.
fn shell_seg(ro: vec3<f32>, rd: vec3<f32>, r0: f32, r1: f32) -> vec2<f32> {
    let rc = length(ro);
    let ou = sphere_hit(ro, rd, r1);
    if ou.y < 0.0 {
        return vec2<f32>(0.0, -1.0);
    }
    let inn = sphere_hit(ro, rd, r0);
    var ts = 0.0;
    var te = 0.0;
    if rc < r0 {
        ts = inn.y;
        te = ou.y;
    } else if rc < r1 {
        ts = 0.0;
        te = select(ou.y, inn.x, inn.x > 0.0);
    } else {
        ts = ou.x;
        te = select(ou.y, inn.x, inn.x > 0.0);
    }
    return vec2<f32>(max(ts, 0.0), te);
}

fn hg(c: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * pow(1.0 + g2 - 2.0 * g * c, 1.5));
}

// The key light's scattering by the cloud with `od` of optical depth between a point and the light,
// as `octaves` octaves of Wrenninge's sum: each has less extinction, less scattering and a
// broader phase.
fn sun_scatter(od: f32, cos_t: f32, octaves: u32) -> f32 {
    var s = 0.0;
    var a = 1.0;
    var b = 1.0;
    var c = 1.0;
    for (var k = 0u; k < octaves; k++) {
        let ph = mix(hg(cos_t, 0.75 * c), hg(cos_t, -0.25 * c), 0.3);
        s += b * ph * exp(-od * a);
        a *= 0.45;
        b *= 0.62;
        c *= 0.5;
    }
    return s;
}

const LIGHT_STEPS = array<f32, 8>(25.0, 50.0, 100.0, 200.0, 350.0, 600.0, 900.0, 1400.0);

// The optical depth from `p` towards the key light.
fn light_od(p: vec3<f32>) -> f32 {
    var od = 0.0;
    var t = 0.0;
    let n = min(cu.run.w, 8u);
    for (var i = 0u; i < n; i++) {
        let dt = LIGHT_STEPS[i];
        t += dt;
        od += ext_light(p + cu.key_dir.xyz * (t - dt * 0.5)) * dt;
    }
    count(C_LIGHT_SAMPLES, n);
    return od;
}

// The light of the key reaches p: the Planet does not hide it (a soft edge).
fn key_visible(p: vec3<f32>) -> f32 {
    return smoothstep(-0.10, 0.12, dot(normalize(p), cu.key_dir.xyz));
}

fn sky_table(mu: f32) -> vec3<f32> {
    return textureSampleLevel(ground_sky, sky_sampler, vec2<f32>(0.5, clamp(mu, 0.0, 1.0)), 0.0).xyz;
}

// ------------------------------------------------------------------------------------------
// Aerial perspective at the cloud's front depth (the cloud's own light through the air, and the
// air's in-scatter weighted by how much cloud there is: no haze on the empty sky).

fn hazed_cloud(l: vec3<f32>, t_cloud: f32, front: f32, dir: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    if front < 0.0 || atmo.radii.x <= 0.0 {
        return l;
    }
    let seg = air_segment(atmo.radii.z, clamp(dot(dir, atmo.up.xyz), -1.0, 1.0));
    let into_air = front - seg.x;
    if seg.y <= seg.x || into_air <= 0.0 {
        return l;
    }
    let w = aerial_depth(into_air);
    let z = max(w - 0.5 / AERIAL_SLICES, 0.5 / AERIAL_SLICES);
    let at = vec3<f32>(uv, z);
    let added = textureSampleLevel(aerial_scatter, sky_sampler, at, 0.0).xyz;
    let through = textureSampleLevel(aerial_transmittance, sky_sampler, at, 0.0).xyz;
    let fade = min(w * AERIAL_SLICES, 1.0);
    return l * mix(vec3<f32>(1.0), through, fade) + added * fade * (1.0 - t_cloud);
}

// ------------------------------------------------------------------------------------------
// The march.

struct Marched {
    l: vec3<f32>,
    t: f32,
    front: f32,
    steps: u32,
    entered: bool,
}

// The weather's cover where the ray passes a shell's middle: for the impostor.
fn cover_at(p: vec3<f32>, l: Layer) -> f32 {
    let dir = normalize(p);
    let drift = cu.wind.xyz * cu.cam.w;
    let q = dir * cu.key_dir.w + drift;
    let cell = l.cell;
    let w = weather(q, cell);
    let cov = cover_of(q, cell, l.cover);
    // The share of the column that holds cloud: the soft threshold of the profile's remap.
    return clamp(remap(w, 1.0 - cov, 1.0, 0.0, 1.0), 0.0, 1.0);
}

// A column-integrated impostor of the layers' part of the ray from `from` to `to`: optical depth
// from the weather field, lit like the cloud tops with the key light.
// The distance of the cloud it holds comes back in `imp_front` (for the haze).
var<private> imp_front: f32;

fn impostor(ro: vec3<f32>, rd: vec3<f32>, t0: f32, t1: f32, amb_top: vec3<f32>) -> vec4<f32> {
    var od = 0.0;
    var mid = 0.0;
    var wsum = 0.0;
    for (var i = 0u; i < layer_count(); i++) {
        let l = layer_of(i);
        let seg = shell_seg(ro, rd, cu.key_dir.w + l.base, cu.key_dir.w + l.top);
        let a = max(seg.x, t0);
        let b = min(seg.y, t1);
        if b <= a {
            continue;
        }
        // Four samples of the cover along the part, the mean density of a layer that has cover.
        var cover = 0.0;
        for (var k = 0u; k < 4u; k++) {
            let tk = a + (b - a) * (f32(k) + 0.5) / 4.0;
            cover += cover_at(ro + rd * tk, l);
        }
        cover *= 0.25;
        let layer_od = l.scale * 0.4 * cover * (b - a);
        od += layer_od;
        mid += 0.5 * (a + b) * layer_od;
        wsum += layer_od;
    }
    if od <= 1e-4 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let front = mid / wsum;
    imp_front = front;
    let p = ro + rd * front;
    let cos_t = dot(rd, cu.key_dir.xyz);
    let lit = cu.key_rad.xyz * PI * sun_scatter(od * 0.3, cos_t, cu.cfg.y) * key_visible(p);
    let t = exp(-od);
    return vec4<f32>((lit + amb_top * 0.8) * (1.0 - t), t);
}

fn march(ro: vec3<f32>, rd: vec3<f32>, t_max: f32, jit: f32, uv: vec2<f32>) -> Marched {
    var out: Marched;
    out.l = vec3<f32>(0.0);
    out.t = 1.0;
    out.front = -1.0;
    out.steps = 0u;
    out.entered = false;
    let radius = cu.key_dir.w;
    let imp_at = cu.march.w;
    let limit = select(t_max, min(t_max, imp_at), imp_at > 0.0);
    let amb_top = sky_table(0.97);
    let amb_hor = sky_table(0.08);
    let cos_t = dot(rd, cu.key_dir.xyz);
    let octaves = cu.cfg.y;
    var wsum = 0.0;
    var dsum = 0.0;
    // The segments of the (at most two) layers, nearest first.
    var seg_a = vec2<f32>(0.0, -1.0);
    var seg_b = vec2<f32>(0.0, -1.0);
    var layer_a = 0u;
    var layer_b = 0u;
    for (var i = 0u; i < layer_count(); i++) {
        let l = layer_of(i);
        var s = shell_seg(ro, rd, radius + l.base, radius + l.top);
        s.y = min(s.y, limit);
        if s.y > s.x {
            if seg_a.y <= seg_a.x {
                seg_a = s;
                layer_a = i;
            } else {
                seg_b = s;
                layer_b = i;
            }
        }
    }
    if seg_b.y > seg_b.x && seg_b.x < seg_a.x {
        let s = seg_a;
        seg_a = seg_b;
        seg_b = s;
        let k = layer_a;
        layer_a = layer_b;
        layer_b = k;
    }
    var steps = 0u;
    let budget = u32(cu.march.x);
    let detail_range = cu.march.z;
    for (var si = 0u; si < 2u; si++) {
        let seg = select(seg_a, seg_b, si == 1u);
        let layer = select(layer_a, layer_b, si == 1u);
        if seg.y <= seg.x || out.t < 0.01 {
            continue;
        }
        out.entered = true;
        let ls = layer_of(layer);
        let len = seg.y - seg.x;
        // Steps that grow with distance: fine near the camera, coarse far away, never more than the
        // budget on the segment.
        let want = 12.0 + cu.march.y * seg.x;
        let n = clamp(u32(ceil(len / want)), 6u, budget);
        // A step is never longer than 300 m: a longer one would saturate on a single sample of a
        // thin cloud (orbit rays cross hundreds of km); what the 256 iterations do not reach is the
        // impostor's, or cut off when there is none.
        let step = min(len / f32(n), 300.0);
        var skip = 1.0;
        var t = seg.x + jit * step;
        for (var i = 0u; i < 256u && t < seg.y && i < n * 4u; i++) {
            let p = ro + rd * t;
            let d_low = ext_at(p, false);
            steps += 1u;
            var dt = step * skip;
            if d_low <= 1e-6 {
                skip = min(skip * 1.4, 3.0);
                t += dt;
                continue;
            }
            skip = 1.0;
            var d = d_low;
            if t < detail_range {
                d = ext_at(p, true);
            }
            if d > 1e-6 {
                let od_l = light_od(p);
                let hf = clamp((length(p) - radius - ls.base) / (ls.top - ls.base), 0.0, 1.0);
                let direct = cu.key_rad.xyz * PI * sun_scatter(od_l, cos_t, octaves) * key_visible(p);
                // Ambient: the sun-free sky, darker at the base (#319), brighter on the tops.
                let ambient = mix(amb_hor * 1.1, amb_top * 1.9, hf) * mix(0.55, 1.0, hf);
                let s_light = direct + ambient;
                let a = 1.0 - exp(-d * dt);
                let w = out.t * a;
                out.l += s_light * w;
                wsum += w;
                dsum += w * t;
                out.t *= 1.0 - a;
                if out.t < 0.01 {
                    out.t = 0.0;
                    break;
                }
            }
            t += dt;
        }
    }
    // The part beyond the impostor's start.
    if imp_at > 0.0 && t_max > imp_at && out.t > 0.01 {
        let imp = impostor(ro, rd, imp_at, t_max, amb_top);
        if imp.w < 1.0 {
            count(C_IMPOSTOR_RAYS, 1u);
            let w = out.t * (1.0 - imp.w);
            // The impostor's front depth is the middle of its cloud: the haze is applied there.
            out.entered = true;
            out.l += imp.xyz * out.t;
            dsum += w * imp_front;
            wsum += w;
            out.t *= imp.w;
        }
    }
    if wsum > 0.0 {
        out.front = dsum / wsum;
    }
    out.steps = steps;
    if out.entered {
        out.l = hazed_cloud(out.l, out.t, out.front, rd, uv);
    }
    return out;
}

fn pixel_dir(px: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let aspect = size.x / size.y;
    let ndc = px / size * 2.0 - 1.0;
    let tan_half = camera.params.x;
    return normalize(camera.forward.xyz + camera.right.xyz * (ndc.x * aspect * tan_half) - camera.up.xyz * (ndc.y * tan_half));
}

fn hit_distance(px: vec2<u32>) -> f32 {
    let g = textureLoad(gbuffer, px, 0);
    let t = bitcast<f32>(g.x);
    return select(NO_DEPTH, t / VOXELS_PER_METRE, t >= 0.0);
}

// Which pixel of its block the frame's ray goes through: a rotation over the block's pixels, in a
// 4 x 4 Bayer order (or the 2 x 2 one).
const BAYER = array<u32, 16>(0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u);
const BAYER2 = array<u32, 4>(0u, 3u, 1u, 2u);

fn block_offset(frame: u32, block: u32) -> vec2<u32> {
    let n = block * block;
    let k = frame % n;
    if block == 2u {
        let o = BAYER2[k];
        return vec2<u32>(o & 1u, o >> 1u);
    }
    let o = BAYER[k];
    return vec2<u32>(o & 3u, o >> 2u);
}

fn interleaved_noise(px: vec2<u32>, frame: u32) -> f32 {
    let h = hash_u(vec3<u32>(px, frame));
    return f32(h >> 8u) / 16777216.0;
}

@compute @workgroup_size(8, 8)
fn march_pass(@builtin(global_invocation_id) id: vec3<u32>) {
    let low = vec2<u32>(cu.sizes.xy);
    let full = vec2<u32>(cu.sizes.zw);
    if id.x >= low.x || id.y >= low.y {
        return;
    }
    let block = cu.run.y;
    let off = block_offset(cu.run.x, block);
    let px = min(id.xy * block + off, full - vec2<u32>(1u));
    let size = vec2<f32>(full);
    let centre = vec2<f32>(px) + 0.5;
    let rd = pixel_dir(centre, size);
    let t_max = hit_distance(px);
    let jit = interleaved_noise(id.xy, cu.run.x);
    let uv = centre / size;
    let m = march(cu.cam.xyz, rd, t_max, jit, uv);
    var front = m.front;
    // A radiance that is not finite and sane would bloom the whole frame white: count it, drop it.
    var l_out = m.l;
    var t_out = m.t;
    if !(all(l_out < vec3<f32>(1.0e5)) && all(l_out >= vec3<f32>(0.0)) && t_out >= 0.0 && t_out <= 1.0) {
        t_out = 1.0;
        if counters_on() {
            atomicAdd(&counters[C_BAD], 1u);
        }
        l_out = vec3<f32>(0.0);
    }
    if counters_on() && m.entered {
        atomicMax(&counters[C_LMAX], bitcast<u32>(max(max(l_out.x, l_out.y), l_out.z)));
    }
    textureStore(cur_w, id.xy, vec4<f32>(l_out, t_out));
    textureStore(cur_aux_w, id.xy, vec4<f32>(front, t_max, 0.0, 0.0));
    if counters_on() {
        atomicAdd(&counters[C_PIXELS], 1u);
        if m.entered {
            atomicAdd(&counters[C_RAYS], 1u);
            atomicAdd(&counters[C_STEPS], m.steps);
            atomicMax(&counters[C_STEPS_MAX], m.steps);
        }
        if m.t < 0.95 {
            atomicAdd(&counters[C_CLOUD_PIXELS], 1u);
        }
        if m.t < 0.5 && m.front >= 0.0 && m.front < 150.0 {
            atomicAdd(&counters[C_INSIDE], 1u);
        }
    }
}

// ------------------------------------------------------------------------------------------
// The cloud's own history: reprojected at the transmittance-weighted front depth.

@compute @workgroup_size(8, 8)
fn resolve_pass(@builtin(global_invocation_id) id: vec3<u32>) {
    let low = vec2<u32>(cu.sizes.xy);
    let full = vec2<u32>(cu.sizes.zw);
    if id.x >= low.x || id.y >= low.y {
        return;
    }
    let cur = textureLoad(cur_r, id.xy, 0);
    let aux = textureLoad(cur_aux_r, id.xy, 0);
    // The neighbourhood of this frame's samples bounds what the history may be.
    var lo = cur;
    var hi = cur;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let q = clamp(vec2<i32>(id.xy) + vec2<i32>(dx, dy), vec2<i32>(0), vec2<i32>(low) - vec2<i32>(1));
            let s = textureLoad(cur_r, vec2<u32>(q), 0);
            lo = min(lo, s);
            hi = max(hi, s);
        }
    }
    let block = cu.run.y;
    let off = block_offset(cu.run.x, block);
    let px = min(id.xy * block + off, full - vec2<u32>(1u));
    let size = vec2<f32>(full);
    let rd = pixel_dir(vec2<f32>(px) + 0.5, size);
    // Where the history of this ray is: the world point at the front depth, seen by the old camera
    // (a ray with no cloud is reprojected as a point far away).
    let depth = select(aux.x, 60000.0, aux.x < 0.0);
    let point = cu.cam.xyz + rd * depth;
    let rel = point - cu.prev_cam.xyz;
    let z = dot(rel, cu.prev_fwd.xyz);
    var history_ok = (cu.cfg.w & 2u) != 0u && z > 0.1;
    var result = cur;
    var depth_out = aux.x;
    if history_ok {
        let tan_half = cu.prev_fwd.w;
        let aspect = size.x / size.y;
        let ndc = vec2<f32>(dot(rel, cu.prev_right.xyz) / (z * tan_half * aspect), -dot(rel, cu.prev_up.xyz) / (z * tan_half));
        let uv = ndc * 0.5 + 0.5;
        if uv.x < 0.0 || uv.y < 0.0 || uv.x >= 1.0 || uv.y >= 1.0 {
            history_ok = false;
        } else {
            let f = uv * vec2<f32>(low) - 0.5;
            let i0 = vec2<i32>(floor(f));
            let fr = f - floor(f);
            var h = vec4<f32>(0.0);
            var ha = vec2<f32>(0.0);
            var wsum = 0.0;
            for (var k = 0u; k < 4u; k++) {
                let o = vec2<i32>(i32(k & 1u), i32(k >> 1u));
                let q = clamp(i0 + o, vec2<i32>(0), vec2<i32>(low) - vec2<i32>(1));
                let wk = select(1.0 - fr.x, fr.x, o.x == 1) * select(1.0 - fr.y, fr.y, o.y == 1);
                h += textureLoad(hist_r, vec2<u32>(q), 0) * wk;
                ha += textureLoad(hist_aux_r, vec2<u32>(q), 0).xy * wk;
                wsum += wk;
            }
            let hc = clamp(h, lo, hi);
            // A history whose front depth disagrees with this frame's is another cloud.
            var depth_ok = true;
            if aux.x >= 0.0 && ha.x >= 0.0 {
                depth_ok = abs(ha.x - aux.x) < 0.3 * max(aux.x, 50.0);
            } else if (aux.x >= 0.0) != (ha.x >= 0.0) && max(cur.w, h.w) < 0.9 {
                depth_ok = false;
            }
            let moved = length(hc - h);
            if counters_on() {
                atomicAdd(&counters[C_HIST_VALID], 1u);
                if moved > 0.05 * (0.05 + length(h)) {
                    atomicAdd(&counters[C_HIST_CLAMPED], 1u);
                }
                if !depth_ok {
                    atomicAdd(&counters[C_HIST_DEPTH_REJECT], 1u);
                }
            }
            // Stationary samples average over the frames of the block's rotation.
            let alpha = select(1.0, 1.0 / f32(block * block + 2u), depth_ok);
            result = mix(hc, cur, max(alpha, 0.06));
            if depth_ok && ha.x >= 0.0 && aux.x >= 0.0 {
                depth_out = mix(ha.x, aux.x, max(alpha, 0.06));
            }
        }
    }
    if !history_ok && counters_on() {
        atomicAdd(&counters[C_HIST_NEW], 1u);
    }
    textureStore(hist_w, id.xy, result);
    textureStore(hist_aux_w, id.xy, vec4<f32>(depth_out, aux.y, 0.0, 0.0));
}

// ------------------------------------------------------------------------------------------
// The Beer shadow map: from the key light, for each texel the front depth of the cloud, its mean
// extinction and the optical depth through all of it.

fn shadow_lookup(q: vec3<f32>) -> vec2<f32> {
    let rel = q - cu.sm_o.xyz;
    let half = cu.sm_o.w;
    let u = dot(rel, cu.sm_r.xyz) / half;
    let v = dot(rel, cu.sm_u.xyz) / half;
    if abs(u) >= 0.98 || abs(v) >= 0.98 {
        return vec2<f32>(1.0, 0.0);
    }
    let d = dot(rel, cu.sm_d.xyz) + cu.sm_d.w;
    let s = textureSampleLevel(shadow_map, nsamp, vec2<f32>(u, v) * 0.5 + 0.5, 0.0);
    let od = min(s.z, s.y * max(d - s.x, 0.0));
    return vec2<f32>(max(exp(-od), 0.05), s.z);
}

@compute @workgroup_size(8, 8)
fn shadow_fill(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(shadow_w);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size) * 2.0 - 1.0;
    let half = cu.sm_o.w;
    let o = cu.sm_o.xyz + cu.sm_r.xyz * (uv.x * half) + cu.sm_u.xyz * (uv.y * half) - cu.sm_d.xyz * cu.sm_d.w;
    let d = cu.sm_d.xyz;
    var od = 0.0;
    var first = -1.0;
    var last = 0.0;
    for (var i = 0u; i < layer_count(); i++) {
        let l = layer_of(i);
        let seg = shell_seg(o, d, cu.key_dir.w + l.base, cu.key_dir.w + l.top);
        if seg.y <= seg.x {
            continue;
        }
        let n = 24u;
        let dt = (seg.y - seg.x) / f32(n);
        for (var k = 0u; k < n; k++) {
            let t = seg.x + (f32(k) + 0.5) * dt;
            let e = ext_at(o + d * t, false);
            od += e * dt;
            if e > 1e-4 {
                if first < 0.0 {
                    first = t;
                }
                last = t;
            }
        }
    }
    let front = max(first, 0.0);
    let mean = select(0.0, od / max(last - first + 20.0, 1.0), first >= 0.0);
    textureStore(shadow_w, id.xy, vec4<f32>(front, mean, od, 0.0));
}

@compute @workgroup_size(8, 8)
fn shadow_apply(@builtin(global_invocation_id) id: vec3<u32>) {
    let full = textureDimensions(gbuffer);
    if id.x >= full.x || id.y >= full.y {
        return;
    }
    let g = textureLoad(gbuffer, id.xy, 0);
    let t = bitcast<f32>(g.x);
    if t < 0.0 {
        return;
    }
    let rd = pixel_dir(vec2<f32>(id.xy) + 0.5, vec2<f32>(full));
    let q = cu.cam.xyz + rd * (t / VOXELS_PER_METRE);
    let s = shadow_lookup(q).x;
    let w = textureLoad(sun_rw, id.xy).x;
    textureStore(sun_rw, id.xy, vec4<f32>(w * s, 0.0, 0.0, 0.0));
}

// ------------------------------------------------------------------------------------------
// The composite: L = L_cloud + T_cloud * L_surface, with the cloud's low-resolution samples chosen
// by how near their surface depth is to this pixel's.

@compute @workgroup_size(8, 8)
fn composite_pass(@builtin(global_invocation_id) id: vec3<u32>) {
    let full = vec2<u32>(cu.sizes.zw);
    if id.x >= full.x || id.y >= full.y {
        return;
    }
    let low = vec2<i32>(cu.sizes.xy);
    let block = f32(cu.run.y);
    let lit = textureLoad(lit_in, id.xy, 0).xyz;
    let t_pix = hit_distance(id.xy);
    let f = (vec2<f32>(id.xy) + 0.5) / block - 0.5;
    let i0 = vec2<i32>(floor(f));
    let fr = f - floor(f);
    var acc = vec4<f32>(0.0);
    var wsum = 0.0;
    let lp = log2(1.0 + min(t_pix, 1.0e6) / 50.0);
    for (var k = 0u; k < 4u; k++) {
        let o = vec2<i32>(i32(k & 1u), i32(k >> 1u));
        let q = clamp(i0 + o, vec2<i32>(0), low - vec2<i32>(1));
        let wb = select(1.0 - fr.x, fr.x, o.x == 1) * select(1.0 - fr.y, fr.y, o.y == 1);
        let aux = textureLoad(hist_aux_r, vec2<u32>(q), 0);
        let lq = log2(1.0 + min(aux.y, 1.0e6) / 50.0);
        let wd = exp(-6.0 * abs(lq - lp));
        let w = wb * wd + 1e-5;
        acc += textureLoad(hist_r, vec2<u32>(q), 0) * w;
        wsum += w;
    }
    let c = acc / wsum;
    var surface = lit;
    // Cloud shadows' crude dimming of the sky's light on the ground: the cover over the place.
    if (cu.cfg.w & 4u) != 0u && t_pix < NO_DEPTH * 0.5 {
        let rd = pixel_dir(vec2<f32>(id.xy) + 0.5, vec2<f32>(full));
        let q = cu.cam.xyz + rd * t_pix;
        let od = shadow_lookup(q).y;
        surface = lit * (1.0 - 0.3 * (1.0 - exp(-0.35 * od)));
    }
    textureStore(out_img, id.xy, vec4<f32>(c.xyz + c.w * surface, 1.0));
}

// ------------------------------------------------------------------------------------------
// The density at caller-given points: (extinction with detail, optical depth towards the key
// light, extinction without detail, 0).

@compute @workgroup_size(64)
fn probe(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= arrayLength(&probe_in) {
        return;
    }
    let p = probe_in[id.x].xyz;
    probe_out[id.x] = vec4<f32>(ext_at(p, true), light_od(p), ext_at(p, false), 0.0);
}

// ------------------------------------------------------------------------------------------
// The Reference's clouds: delta tracking along the camera ray (the first real collision is where
// the cloud scatters the key light and the sky into the pixel), and ratio tracking toward the key
// light for each octave of the shared single-scatter model. Each pixel's accumulator holds the sums
// of the cloud's radiance and of the transmittance estimate (1 where the ray passes with no real
// collision); the image is `L_cloud + T * L_surface` with the Reference's own surface image, which
// is unbiased since the two estimators are independent.

var<private> rng_state: u32;

fn rnd() -> f32 {
    rng_state = rng_state * 747796405u + 2891336453u;
    var w = ((rng_state >> ((rng_state >> 28u) + 4u)) ^ rng_state) * 277803737u;
    w = (w >> 22u) ^ w;
    return f32(w >> 8u) / 16777216.0;
}

fn exp_free_path(majorant: f32) -> f32 {
    return -log(max(1.0 - rnd(), 1.0e-7)) / majorant;
}

// Transmittance of each octave from `p` towards the key light, by ratio tracking through each
// layer's shell with that layer's majorant.
fn ref_octave_transmittance(p: vec3<f32>) -> vec4<f32> {
    var tk = vec4<f32>(1.0);
    let radius = cu.key_dir.w;
    let octaves = cu.cfg.y;
    var steps = 0u;
    for (var i = 0u; i < layer_count(); i++) {
        let l = layer_of(i);
        let seg = shell_seg(p, cu.key_dir.xyz, radius + l.base, radius + l.top);
        if seg.y <= seg.x {
            continue;
        }
        var t = seg.x;
        for (var n = 0u; n < 4096u; n++) {
            t += exp_free_path(l.scale);
            if t >= seg.y {
                break;
            }
            steps += 1u;
            let r = clamp(ext_at(p + cu.key_dir.xyz * t, true) / l.scale, 0.0, 1.0);
            var a = 1.0;
            for (var k = 0u; k < octaves; k++) {
                tk[k] *= 1.0 - a * r;
                a *= 0.45;
            }
        }
    }
    count(C_R_RATIO_STEPS, steps);
    count(C_R_SHADOW_RAYS, 1u);
    return tk;
}

fn ref_scatter(tk: vec4<f32>, cos_t: f32) -> f32 {
    var s = 0.0;
    var b = 1.0;
    var c = 1.0;
    for (var k = 0u; k < cu.cfg.y; k++) {
        let ph = mix(hg(cos_t, 0.75 * c), hg(cos_t, -0.25 * c), 0.3);
        s += b * ph * tk[k];
        b *= 0.62;
        c *= 0.5;
    }
    return s;
}

@compute @workgroup_size(8, 8)
fn ref_cloud(@builtin(global_invocation_id) id: vec3<u32>) {
    let full = vec2<u32>(cu.sizes.zw);
    if id.x >= full.x || id.y >= full.y {
        return;
    }
    let first = bitcast<u32>(cu.extra.x);
    let n = bitcast<u32>(cu.extra.y);
    let idx = id.y * full.x + id.x;
    var acc = vec4<f32>(0.0);
    if first != 0u {
        acc = ref_acc[idx];
    }
    let size = vec2<f32>(full);
    let centre = vec2<f32>(id.xy) + 0.5;
    let rd = pixel_dir(centre, size);
    let t_max = hit_distance(id.xy);
    let uv = centre / size;
    let ro = cu.cam.xyz;
    let radius = cu.key_dir.w;
    let amb_top = sky_table(0.97);
    let amb_hor = sky_table(0.08);
    let cos_t = dot(rd, cu.key_dir.xyz);
    // The layers' segments, nearest first.
    var seg_a = vec2<f32>(0.0, -1.0);
    var seg_b = vec2<f32>(0.0, -1.0);
    var layer_a = 0u;
    var layer_b = 0u;
    for (var i = 0u; i < layer_count(); i++) {
        let l = layer_of(i);
        var s = shell_seg(ro, rd, radius + l.base, radius + l.top);
        s.y = min(s.y, t_max);
        if s.y > s.x {
            if seg_a.y <= seg_a.x {
                seg_a = s;
                layer_a = i;
            } else {
                seg_b = s;
                layer_b = i;
            }
        }
    }
    if seg_b.y > seg_b.x && seg_b.x < seg_a.x {
        let s = seg_a;
        seg_a = seg_b;
        seg_b = s;
        let k = layer_a;
        layer_a = layer_b;
        layer_b = k;
    }
    let entered = seg_a.y > seg_a.x;
    for (var s = 0u; s < n; s++) {
        rng_state = hash_u(vec3<u32>(id.x, id.y, first + s)) ^ 0x9e3779b9u;
        var collided = false;
        var nulls = 0u;
        var reals = 0u;
        var l_out = vec3<f32>(0.0);
        for (var si = 0u; si < 2u && !collided; si++) {
            let seg = select(seg_a, seg_b, si == 1u);
            let ls = layer_of(select(layer_a, layer_b, si == 1u));
            if seg.y <= seg.x {
                continue;
            }
            var t = seg.x;
            for (var k = 0u; k < 4096u; k++) {
                t += exp_free_path(ls.scale);
                if t >= seg.y {
                    break;
                }
                let p = ro + rd * t;
                let sigma = ext_at(p, true);
                if rnd() * ls.scale < sigma {
                    // A real collision: the key light by ratio tracking, and the sky.
                    reals += 1u;
                    let tk = ref_octave_transmittance(p);
                    let hf = clamp((length(p) - radius - ls.base) / (ls.top - ls.base), 0.0, 1.0);
                    let direct = cu.key_rad.xyz * PI * ref_scatter(tk, cos_t) * key_visible(p);
                    let ambient = mix(amb_hor * 1.1, amb_top * 1.9, hf) * mix(0.55, 1.0, hf);
                    l_out = hazed_cloud(direct + ambient, 0.0, t, rd, uv);
                    collided = true;
                    break;
                }
                nulls += 1u;
            }
        }
        if collided {
            acc = vec4<f32>(acc.xyz + l_out, acc.w);
        } else {
            acc.w += 1.0;
        }
        if counters_on() && entered {
            atomicAdd(&counters[C_R_RAYS], 1u);
            atomicAdd(&counters[C_R_NULL], nulls);
            atomicAdd(&counters[C_R_REAL], reals);
            atomicMax(&counters[C_R_COLLISIONS_MAX], nulls + reals);
        }
    }
    ref_acc[idx] = acc;
}

@compute @workgroup_size(8, 8)
fn ref_composite(@builtin(global_invocation_id) id: vec3<u32>) {
    let full = vec2<u32>(cu.sizes.zw);
    if id.x >= full.x || id.y >= full.y {
        return;
    }
    let total = f32(max(bitcast<u32>(cu.extra.z), 1u));
    let a = ref_acc_r[id.y * full.x + id.x] / total;
    let surf = textureLoad(ref_hdr_in, id.xy, 0);
    textureStore(ref_out_w, id.xy, vec4<f32>(a.xyz + a.w * surf.xyz, surf.w));
}

// The bounce probe: from each terrain hit, a cosine-weighted ray over the hemisphere, ratio tracked
// through the layers: what the Reference's bounce rays would pay in low cloud (a bounce ray's
// transmittance is the product over both layers). The work is kept alive by a sum of the results.
@compute @workgroup_size(8, 8)
fn ref_bounce(@builtin(global_invocation_id) id: vec3<u32>) {
    let full = vec2<u32>(cu.sizes.zw);
    if id.x >= full.x || id.y >= full.y {
        return;
    }
    let t_max = hit_distance(id.xy);
    if t_max >= NO_DEPTH {
        return;
    }
    let n = bitcast<u32>(cu.extra.y);
    let centre = vec2<f32>(id.xy) + 0.5;
    let rd = pixel_dir(centre, vec2<f32>(full));
    let p = cu.cam.xyz + rd * t_max;
    let up = normalize(p);
    var tx = normalize(cross(select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(up.y) > 0.9), up));
    let ty = cross(up, tx);
    let radius = cu.key_dir.w;
    var live = 0.0;
    for (var s = 0u; s < n; s++) {
        rng_state = hash_u(vec3<u32>(id.x, id.y, 7919u + s));
        let r1 = rnd();
        let r2 = rnd() * 6.2831853;
        let rr = sqrt(r1);
        let dir = normalize(tx * (rr * cos(r2)) + ty * (rr * sin(r2)) + up * sqrt(max(1.0 - r1, 0.0)));
        var trans = 1.0;
        var steps = 0u;
        for (var i = 0u; i < layer_count(); i++) {
            let l = layer_of(i);
            let seg = shell_seg(p, dir, radius + l.base, radius + l.top);
            if seg.y <= seg.x {
                continue;
            }
            var t = seg.x;
            for (var k = 0u; k < 4096u; k++) {
                t += exp_free_path(l.scale);
                if t >= seg.y {
                    break;
                }
                steps += 1u;
                trans *= 1.0 - clamp(ext_at(p + dir * t, true) / l.scale, 0.0, 1.0);
            }
        }
        live += trans;
        atomicAdd(&counters[C_R_BOUNCE_RAYS], 1u);
        atomicAdd(&counters[C_R_BOUNCE_STEPS], steps);
    }
    atomicAdd(&counters[C_R_BOUNCE_LIVE], u32(live * 16.0));
}
