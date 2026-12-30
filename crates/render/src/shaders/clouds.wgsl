// The Primary view's clouds (#335, slice 1a of docs/clouds.md, ADR 0013). Joined after
// atmosphere_model.wgsl (see shaders.rs `CLOUDS`). Nothing here reads the Planet's bricks: the pass
// reads the G-buffer's hit distance, the lit image and textures, so it is the same on the hardware
// and the compute backends (it has no `trace(` and no ray query, and a test holds that).
//
// Units: metres, from the Planet's centre. Kernels (they run in the one timed pass `clouds`):
//   noise_init      the tileable 3D noise (once)
//   march_pass      the march, at a quarter of the internal size: the cloud's light and its
//                   transmittance, jittered over the block by a Bayer pattern
//   resolve_pass    the cloud's own temporal history, reprojected at the transmittance-weighted
//                   front depth (never through the upscaler's history, never off)
//   composite_pass  L = L_cloud + T_cloud * L_surface at the internal size
//
// The tiers (docs/clouds.md "Scaling"; clouds.rs `CloudTier`, the controller of cloud_control.rs):
// the floor is quarter resolution, one octave, no density cache and no extras; the ceiling the full
// internal resolution, three octaves, the density cache's levels and the extras (the ground bounce and
// the per-step transmittance of the air). The cache (#337) is `cache_fill`: the density function on a
// camera-following grid in clipmap levels, which the light marches and the shadow map's fill read in
// place of the function wherever a level holds the place.
//
// The cloud's light is `cloud_light` (single scattering plus the octaves of Wrenninge's sum): one
// function, so that the Reference view's estimator (slice 4) calls the same one. Every use of it
// and of the sky's tables has a `// lighting:` comment, which the check of shaders.rs reads: ADR
// 0005's row for Clouds is "primary only" until then.

// The most feet of falls the uniform holds: the ceiling of the falls' list (brick-store `MAX_FALLS`).
const MAX_FALLS = 24u;

struct CloudU {
    // The camera, planet-centred, in metres; the Weather's held time in seconds.
    cam: vec4<f32>,
    // The unit vector towards the key light, then the Planet's radius in metres.
    key_dir: vec4<f32>,
    // The key light's radiance (a multiple of a surface's colour), then 1 if the key is the moon.
    key_rad: vec4<f32>,
    // The march's size, then the internal size.
    sizes: vec4<u32>,
    // The octaves, the layer count, flags (1: counters on, 2: history valid), then unused.
    cfg: vec4<u32>,
    // The frame, the block (2 or 4), the light march's steps, the most steps on a ray's segment.
    run: vec4<u32>,
    // The step's growth per metre of distance, the range of the detail erosion in metres, the
    // distance along a ray a lit sample's light is reused (0: none), then what the history, stored
    // at the last frame's pre-exposure (#488), is multiplied by to be at this frame's.
    march: vec4<f32>,
    // Two layers: base, top, cover, kind (0 cumulus, 1 deck, 2 cirrus, 3 tower, 4 sea); then the
    // extinction per metre at density 1, the weather map's cell in metres, then two unused.
    layer0: vec4<f32>,
    layer0b: vec4<f32>,
    layer1: vec4<f32>,
    layer1b: vec4<f32>,
    // The Weather's wind in metres a second (the clouds' drift), then what a stored value of the
    // history is multiplied by to be light (the inverse of the frame's pre-exposure, #488).
    wind: vec4<f32>,
    // The previous frame's camera (planet-centred), its right, up and forward, and tan(fov/2).
    prev_cam: vec4<f32>,
    prev_right: vec4<f32>,
    prev_up: vec4<f32>,
    prev_fwd: vec4<f32>,
    // The Beer shadow map of the generation being filled (cloud_shadow.rs, `Geometry`): the unit
    // vector towards the key light, then the plane's right and up (unit vectors across the light),
    // and for each cascade the centre of its square in the plane's coordinates (`dot(p, right)`,
    // `dot(p, up)`) and its half side in metres.
    sm_light: vec4<f32>,
    sm_right: vec4<f32>,
    sm_up: vec4<f32>,
    sm_casc: array<vec4<f32>, 4>,
    // The rows this frame fills: the first, how many, the map's size, and in w the cascades (the
    // low 16 bits), the test pattern's flag (bit 16, see `shadow_fill`) and the flag that the sky
    // pass writes the clear table as it is (bit 17: the sky has no clouds in it).
    sm_fill: vec4<u32>,
    // The density cache (#337): the levels of the generation that is read, the cells on a side, the
    // cells deep, and the flags (EXTRA_BOUNCE, EXTRA_AIR).
    cache: vec4<u32>,
    // The generation that is read: the unit vector up through the grid's middle, the two across it
    // (the horizontal axes), and each level's floor in metres over sea level.
    cl_up: vec4<f32>,
    cl_east: vec4<f32>,
    cl_north: vec4<f32>,
    cl_floor: vec4<f32>,
    // The generation being filled, the same.
    cb_up: vec4<f32>,
    cb_east: vec4<f32>,
    cb_north: vec4<f32>,
    cb_floor: vec4<f32>,
    // The slabs this frame fills: the first, how many, and the levels of the generation.
    cb_fill: vec4<u32>,
    // How far the clouds of the generation that is read have drifted since it was filled (metres): its
    // cells are read at the place moved by it.
    cl_shift: vec4<f32>,
    // The feet of the falls near the camera (#371), in metres from the Planet's centre; `cfg.w` says
    // how many hold a foot.
    falls: array<vec4<f32>, MAX_FALLS>,
    // The mist at each foot: its spread across and its height in metres in x and y.
    fall_sizes: array<vec4<f32>, MAX_FALLS>,
    // The share of the key light that gets past the land to each foot's mist, low in the ball in x
    // and high in it in y (`mist_sun` in shade.wgsl).
    fall_sun: array<vec4<f32>, MAX_FALLS>,
}

// The camera, the frame and `output` (the composite's image) are common.wgsl's.
@group(1) @binding(24) var<uniform> cu: CloudU;
@group(1) @binding(5) var gbuffer: texture_2d<u32>;
// The lit image the composite passes through, as linear light.
@group(1) @binding(25) var lit_in: texture_2d<f32>;
@group(1) @binding(6) var cur_w: texture_storage_2d<rgba16float, write>;
@group(1) @binding(7) var cur_aux_w: texture_storage_2d<rg32float, write>;
@group(1) @binding(8) var hist_r: texture_2d<f32>;
@group(1) @binding(9) var hist_aux_r: texture_2d<f32>;
@group(1) @binding(10) var hist_w: texture_storage_2d<rgba16float, write>;
@group(1) @binding(18) var hist_aux_w: texture_storage_2d<rg32float, write>;
@group(1) @binding(19) var cur_r: texture_2d<f32>;
@group(1) @binding(20) var cur_aux_r: texture_2d<f32>;
@group(1) @binding(21) var noise: texture_3d<f32>;
@group(1) @binding(22) var nsamp: sampler;
// The composite's image, which `copy_pass` writes over the lit image.
@group(1) @binding(27) var cloud_out: texture_2d<f32>;
@group(1) @binding(26) var<storage, read_write> counters: array<atomic<u32>, 16>;
@group(1) @binding(30) var noise_w: texture_storage_3d<rgba8unorm, write>;
// The sun-free sky table as the atmosphere made it, with no clouds: what a cloud takes its ambient
// light from (the table the views read, `ground_sky`, has the clouds over black in it: `sky_clouds_pass`).
@group(1) @binding(31) var ground_sky_clear: texture_2d<f32>;
@group(1) @binding(32) var ground_sky_w: texture_storage_2d<rgba16float, write>;
// The Beer shadow map being filled: one layer a cascade, a texel of (front, mean extinction,
// maximum optical depth, 1 where there is a cloud).
@group(1) @binding(33) var shadow_w: texture_storage_2d_array<rgba32float, write>;
// The density cache: the generation that is read (the levels one above another, coarse first, a layer
// a cell deep; the extinction a metre in the first channel), and the one being filled.
@group(1) @binding(34) var cloud_cache: texture_3d<f32>;
@group(1) @binding(35) var cache_w: texture_storage_3d<rgba16float, write>;

const PI = 3.14159265358979;
const NO_DEPTH = 1.0e9;
// The depth at which a cumulus's cauliflower erosion saturates (see `layer_ext`).
const FINE_BITE = 0.50;

// Counters (see clouds.rs `Counters`): kept only when the flag says, for the bench's diagnostic
// frames, which are not timed.
const C_RAYS = 0u;
const C_STEPS = 1u;
const C_STEPS_MAX = 2u;
const C_PIXELS = 3u;
const C_HIST_VALID = 4u;
const C_HIST_CLAMPED = 5u;
const C_HIST_DEPTH_REJECT = 6u;
const C_INSIDE = 7u;
const C_CLOUD_PIXELS = 8u;
const C_HIST_NEW = 9u;
const C_LMAX = 10u;
const C_BAD = 11u;
// Valid history fetches whose position is not a low-resolution texel's centre by more than 0.02
// texel: none for a still camera (the fetch is of the block's centre, so it does not blur).
const C_HIST_OFFCENTRE = 12u;
// Light-march samples of the march pass that the density cache served, and ones that it did not.
const C_CACHE_HIT = 13u;
const C_CACHE_MISS = 14u;

// The flags of `cu.cache.w`: the extras of the ceiling.
const EXTRA_BOUNCE = 1u;
const EXTRA_AIR = 2u;

fn counters_on() -> bool {
    return (cu.cfg.z & 1u) != 0u;
}

// ------------------------------------------------------------------------------------------
// The tileable noise: rgba8, 64^3, repeating. r: value-noise fbm; g, b, a: Worley billows
// (inverted nearest-point distance, so 1 is a cell's centre): g at 4, 8 and 16 cells a tile, b at
// 4 and 8 (the smooth billows of the puffs), a at 16, 24 and 32.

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
    // One octave only (4 cells a tile): the finer octaves were narrow ridges in the weather field,
    // thinner than a cloud's billows, and became detached crumbs, holes, lone balls and thin fingers
    // beside the large shapes instead of shaping them.
    for (var o = 0; o < 1; o++) {
        let cells = 4 << u32(o);
        fbm += amp * vnoise_t(u * f32(cells), cells);
        norm += amp;
        amp *= 0.5;
    }
    let g = worley_t(u * 4.0, 4) * 0.625 + worley_t(u * 8.0, 8) * 0.25 + worley_t(u * 16.0, 16) * 0.125;
    // b is the round billows of the puffs, at two large enough scales that eight texels or more
    // sample a Worley cell (the 16- and 32-cell octaves of g and a are only 2 to 4 texels a cell
    // and show their grid as facets when an edge is crisp).
    let b = worley_t(u * 4.0, 4) * 0.62 + worley_t(u * 8.0, 8) * 0.38;
    let a = worley_t(u * 16.0, 16) * 0.625 + worley_t(u * 24.0, 24) * 0.25 + worley_t(u * 32.0, 32) * 0.125;
    textureStore(noise_w, id, vec4<f32>(fbm / norm, g, b, a));
}

fn nz(p: vec3<f32>) -> vec4<f32> {
    return textureSampleLevel(noise, nsamp, p, 0.0);
}

// ------------------------------------------------------------------------------------------
// The density (Nubis style): a height profile by kind, shaped by a 2D weather field and eroded by
// the tileable noise. The weather field here is the Weather override's regime, cover and wind over
// a fixed procedural field; slice 3a's seeded fields come in through the same uniform.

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
    return cu.cfg.y;
}

// The weather field, ranked: three scales of value noise, summed, sit near 0.5 with a spread of about
// 0.07, and a smoothstep of the sum is close to its cumulative distribution, so the result is spread
// evenly over 0 to 1 and a cover `c` has clouds over the share `c` of a layer's ground (a test holds it:
// `cover_is_the_share_of_the_ground_the_clouds_stand_over`). `scale` sets the size of the field's
// structure: the cumulus's is small (a fair sky is many clouds a kilometre or two wide), the decks' big.
const WEATHER_SPREAD = 2.10;

fn weather(q: vec3<f32>, cell: f32, kind: f32) -> f32 {
    // The weights of the three scales: the decks' field is mostly its big one, the cumulus's the
    // middle ones, the towers' the two big ones (their small scale made thin separate fins beside
    // the towers, which read as wavy vertical ribbons).
    let fine = kind < 0.5 || (kind > 2.5 && kind < 3.5);
    let tower = kind > 2.5 && kind < 3.5;
    let k = select(
        select(vec3<f32>(0.5, 0.32, 0.18), vec3<f32>(0.3, 0.4, 0.3), fine),
        vec3<f32>(0.45, 0.45, 0.10),
        tower,
    );
    let w = nz(q / (cell * 14.0)).r * k.x + nz(q / (cell * 4.7) + vec3<f32>(0.37, 0.11, 0.73)).r * k.y
        + nz(q / (cell * 1.6) + vec3<f32>(0.71, 0.53, 0.29)).r * k.z;
    return smoothstep(0.0, 1.0, clamp(0.5 + (w - 0.5) * WEATHER_SPREAD, 0.0, 1.0));
}

// The cover where the synoptic field says it is cloudier, or clearer, than the mean (the sky varies
// from one region to the next; a quarter more or less).
fn cover_of(q: vec3<f32>, cell: f32, cover: f32) -> f32 {
    let syn = clamp((nz(q / (cell * 40.0) + vec3<f32>(0.23, 0.61, 0.07)).r - 0.25) * 4.0, 0.8, 1.25);
    // (A little over the cover: the cloud skin that is too thin to see and the erosion of the edge
    // take a fifth of what is clouded, which the test of the cover measures.)
    return select(0.0, clamp(cover * syn * 1.22 + 0.03, 0.0, 1.0), cover > 0.0);
}

// The billows of a puff, about -0.5 to 0.5: a round 3D Worley field of the place in the cloud on
// all three axes, at a period scaled to the cloud's size (the layer's cell times the caller's
// scale). The b channel holds the two smooth Worley scales (4 and 8 cells a tile): the 16- and
// 32-cell octaves of g and a are only 2 to 4 texels a cell and their grid showed as facets on a
// crisp edge. The caller adds a broad billow for the body and a finer one for the cauliflower; the
// asymmetric gain keeps a lobe a bump on the shape rather than a lone ball.
fn puff_billows(pk: vec3<f32>, period: f32, offset: vec3<f32>, amp: f32) -> f32 {
    let v = nz(pk / period + offset).b - 0.50;
    // Erode inward more than the billow bulges outward: the bays round the body, while a lobe stays
    // a bump on the shape and cannot stand out from it as a lone ball.
    return select(v, v * 0.50, v > 0.0) * amp;
}

// The raw billow value, about -0.5 to 0.5, for a caller that shapes positive and negative lobes
// differently (the cumulus).
fn puff_raw(pk: vec3<f32>, period: f32, offset: vec3<f32>) -> f32 {
    return nz(pk / period + offset).b - 0.50;
}

// The extinction per metre of layer `l` at `p` (radius r, direction dir).
fn layer_ext(p: vec3<f32>, r: f32, dir: vec3<f32>, l: Layer, detail: bool, soft: bool) -> f32 {
    let hf = (r - cu.key_dir.w - l.base) / (l.top - l.base);
    if hf <= 0.0 || hf >= 1.0 {
        return 0.0;
    }
    let drift = cu.wind.xyz * cu.cam.w;
    let cell = l.cell;
    // The cumulus's and the towers' fields are finer than the decks': many clouds, not one mass.
    let fine = l.kind < 0.5 || (l.kind > 2.5 && l.kind < 3.5);
    // The weather field is sampled on the sea-level sphere, so without the height term a cloud is
    // a vertical extrusion of a 2-D contour (straight vertical sides and a flat top). The cumulus
    // samples it a little further out with height (0.45 of the height over the layer's base): the
    // body tapers and leans in 3-D, and a small weather peak at one height no longer makes a tall
    // fin. The towers keep one coherent column.
    let h_above = r - cu.key_dir.w - l.base;
    let q = dir * (cu.key_dir.w + h_above * select(0.0, 0.45, l.kind < 0.5)) + drift;
    let w = weather(q, cell * select(1.0, select(0.55, 0.7, l.kind < 0.5), fine), l.kind);
    let cov = cover_of(q, cell, l.cover);
    if cov <= 0.0 {
        return 0.0;
    }
    // How far inside a cloud this column is: 0 at its edge (where the ranked field is 1 - cover), up
    // to 1 at its core. The puffs use the signed value: a lobe may reach a little outside the weather
    // contour, so a billow rounds off over the contour instead of ending at a vertical wall, and its
    // negative side lets the same billow bite into the cloud without a flat clamp.
    let core_raw = (w - (1.0 - cov)) / max(cov, 0.05);
    let core = clamp(core_raw, 0.0, 1.0);
    let pk = p + drift;
    var base = 0.0;
    var d = 0.0;
    if l.kind < 0.5 {
        // Cumulus: a flat base and rounded puffy body, its sides and top shaped by two scales of
        // billows (broad and cauliflower) whose size grows with the cloud's core (`size`). Both
        // scales are eroded harder than the lobes bulge (the positive lobes are gated by `gate` near
        // the weather contour so a peak cannot stand out as a lone ball), the edge threshold has a
        // small floor (-0.03) to suppress tiny peaks, and `thr` closes the top before the layer's
        // bounds. The cauliflower's erosion saturates (`FINE_BITE`): its cells are only 130 to 250 m
        // across, and a deep bay of one cut a pit with a thin skin over it, which read as a dark hollow
        // inside a lit billow (#452); a shallow crease is cut as deep as ever, so the silhouette stays
        // crisp. The weather field's height term above makes the footprint vary in 3D instead of
        // extruding vertically; the wider soft ramp (`ext_soft`) keeps the light march smooth.
        if core_raw <= 0.0 {
            return 0.0;
        }
        let size = mix(0.50, 1.0, smoothstep(0.0, 0.25, core_raw));
        let big = puff_raw(pk, cell * 1.50, vec3<f32>(0.0));
        let fine = puff_raw(pk, cell * 0.34, vec3<f32>(0.13, 0.57, 0.29));
        let gate = smoothstep(0.03, 0.14, core_raw);
        let h2 = hf * hf;
        let h3 = h2 * hf;
        let h4 = h2 * h2;
        let thr = 0.03 + 0.35 * hf + 1.32 * h3 + 0.66 * h4;
        // The cauliflower erodes at full gain but saturates: a shallow crease is cut as deep as it is,
        // a deep one stops at `FINE_BITE` so it cannot become a pit.
        let fine_v = min(fine, 0.0) * 1.5 * size;
        let fine_lo = fine_v / (1.0 - fine_v / FINE_BITE);
        let billow = select(big, big * gate * 0.8, big > 0.0) * 1.8 * size
            + select(fine_lo, fine * gate * 0.9 * size, fine > 0.0);
        let edge = core_raw * 1.25 + billow - thr - 0.03;
        let base_f = smoothstep(0.0, 0.075, hf);
        d = smoothstep(select(0.0, -0.38, soft), 0.008, edge) * base_f;
    } else if l.kind < 1.5 {
        // A deck: thick and even.
        base = core * smoothstep(0.0, 0.2, hf) * smoothstep(1.0, 0.65, hf);
    } else if l.kind < 2.5 {
        // Cirrus: thin, high.
        base = core * smoothstep(0.0, 0.3, hf) * smoothstep(1.0, 0.5, hf);
    } else if l.kind < 3.5 {
        // Towers: one big column on a tall profile: a broad connected body out of a soft flat-ish
        // base, narrowing up the stem, flowing out into an anvil just below the top and closing in a
        // puffy crown. `thr` is how far inside the weather field the cloud must be at this height;
        // the broad and cauliflower billows at periods scaled to the tower are scaled with the core,
        // so the body stays one silhouette and the billows sit on its sides and top rather than
        // breaking it into balls; cloud exists only inside the weather footprint.
        if core_raw <= 0.0 {
            return 0.0;
        }
        let size = mix(0.50, 1.0, smoothstep(0.0, 0.30, core_raw));
        let lobe = puff_billows(pk, cell * 1.25, vec3<f32>(0.19, 0.43, 0.67), 1.15 * size);
        let cauli = puff_billows(pk, cell * 0.32, vec3<f32>(0.13, 0.57, 0.29), 0.68 * size);
        let body = 0.42 * (0.25 * hf + 0.75 * smoothstep(0.0, 0.50, hf));
        let anvil = 0.22 * smoothstep(0.66, 0.78, hf) * (1.0 - smoothstep(0.80, 0.94, hf));
        let crown = 1.65 * smoothstep(0.76, 0.99, hf);
        let thr = 0.04 + body - anvil + crown;
        let edge = core_raw * 1.35 + lobe + cauli - thr;
        let base_f = smoothstep(0.0, 0.04, hf);
        d = smoothstep(select(0.0, -0.10, soft), 0.009, edge) * base_f;
    } else {
        // A sea of clouds: a flat top and a thick body that fills the low ground.
        let wh = w + 0.18;
        base = clamp(remap(wh, 1.0 - cov, 1.0, 0.0, 1.0), 0.0, 1.0) * smoothstep(0.0, 0.12, hf) * smoothstep(1.0, 0.8, hf);
    }
    if l.kind > 0.5 && l.kind < 2.5 || l.kind > 3.5 {
        // The layers that are not puffs (a deck, cirrus, a sea) are a shape eroded by the noise.
        if base <= 0.0 {
            return 0.0;
        }
        var shape_noise = nz(pk / (cell * 0.22)).g;
        if l.kind > 1.5 && l.kind < 2.5 {
            // Cirrus: streaks along the wind.
            shape_noise = nz(pk / vec3<f32>(cell * 0.9, cell * 0.12, cell * 0.9)).g;
        }
        d = clamp(remap(base, (1.0 - shape_noise) * 0.55, 1.0, 0.0, 1.0), 0.0, 1.0);
    }
    if detail && d > 0.0 {
        let puffy = l.kind < 0.5 || (l.kind > 2.5 && l.kind < 3.5);
        if !puffy {
            let wisps = nz(pk / (cell * 0.02) + vec3<f32>(0.0, cu.cam.w * 0.01, 0.0));
            d = clamp(d - wisps.b * 0.28 * (1.0 - d), 0.0, 1.0);
            if cu.cfg.x >= 2u && d > 0.0 {
                d = clamp(d - wisps.a * 0.12 * (1.0 - d), 0.0, 1.0);
            }
            if cu.cfg.x >= 3u && d > 0.0 {
                // The third octave: finer still (a quarter of the second's size).
                let fine = nz(pk / (cell * 0.0075) + vec3<f32>(0.41, 0.17, 0.83));
                d = clamp(d - fine.b * 0.06 * (1.0 - d), 0.0, 1.0);
            }
        }
    }
    return d * l.scale;
}

fn ext_at(p: vec3<f32>, detail: bool) -> f32 {
    let r = length(p);
    let dir = p / r;
    var e = 0.0;
    for (var i = 0u; i < layer_count(); i++) {
        e += layer_ext(p, r, dir, layer_of(i), detail, false);
    }
    return e;
}

// The density for the light and the shadow map: the same body with the puffs' edge ramp widened
// (the cumulus's to -0.38, a whole light step's reach, so its steep edge no longer leaves vertical
// hair; the towers' to -0.10), so that the light march's steps integrate a smooth optical depth
// instead of jumping when one of them crosses the edge contour.
fn ext_soft(p: vec3<f32>) -> f32 {
    let r = length(p);
    let dir = p / r;
    var e = 0.0;
    for (var i = 0u; i < layer_count(); i++) {
        e += layer_ext(p, r, dir, layer_of(i), false, true);
    }
    return e;
}

// ------------------------------------------------------------------------------------------
// The falls' mist (#371, docs/water.md "Falls"): a light, low density at the foot of each fall
// near the camera, in the same march and lit and shadowed like the clouds. `cfg.w` says how many
// feet are in `cu.falls` (0: none, and the mist code does nothing). It drifts with the water time
// and the wind the water reads (`frame.water` and `frame.water_wind`).
// The mist at a fall's foot is a soft haze of spray: its density falls off as a Gaussian from a
// middle just above the foot, `size.x` metres across, `size.y` down and `MIST_RISE` times that up,
// and reaches nothing smoothly on every side, so it has no dome and no flat bottom. Its thickness is given as
// the optical depth through its middle: a great fall's mist takes about three quarters of what is
// behind it there and little at its sides, a small one's less (`size.z`).
const MIST_DEPTH = 1.4;
// The most the mist of feet that overlap takes a metre.
const MIST_MAX_EXTINCTION = 0.12;
// The exponent at which the mist ends, how many heights above the foot its middle stands, and how
// many times its spread above the middle is that below it: the spray drifts up.
const MIST_CUT = 3.4;
const MIST_LIFT = 0.6;
const MIST_RISE = 1.6;

// Near and far distance of the ray in the ellipsoid about a foot that holds its mist; far < near if
// it misses. The ellipsoid is the upper half's, which holds the lower one too.
fn mist_span(ro: vec3<f32>, rd: vec3<f32>, foot: vec3<f32>, size: vec2<f32>) -> vec2<f32> {
    let up = normalize(foot);
    let out = ro - foot - up * (MIST_LIFT * size.y);
    let across = sqrt(2.0 * MIST_CUT) * size.x;
    let high = sqrt(2.0 * MIST_CUT) * size.y * MIST_RISE;
    // Squeezed so that the ellipsoid is the unit ball.
    let o = (out - up * dot(out, up)) / across + up * (dot(out, up) / high);
    let d = (rd - up * dot(rd, up)) / across + up * (dot(rd, up) / high);
    let a = dot(d, d);
    let b = dot(o, d);
    let h = b * b - a * (dot(o, o) - 1.0);
    if h < 0.0 {
        return vec2<f32>(0.0, -1.0);
    }
    let s = sqrt(h);
    return vec2<f32>(-b - s, -b + s) / a;
}

fn fall_count() -> u32 {
    return cu.cfg.w;
}

// The extinction per metre of the mist at `p`, summed over the feet near the camera, or 0 with none,
// in x, and in y the share of the key light that the land lets through to it.
fn mist_at(p: vec3<f32>) -> vec2<f32> {
    let n = min(fall_count(), MAX_FALLS);
    if n == 0u {
        return vec2<f32>(0.0, 1.0);
    }
    let drift = frame.water_wind.xyz * frame.water.x;
    let end = exp(-MIST_CUT);
    var d = 0.0;
    var lit = 0.0;
    for (var i = 0u; i < n; i++) {
        let foot = cu.falls[i].xyz;
        let r = length(foot);
        let up = select(vec3<f32>(0.0, 1.0, 0.0), foot / max(r, 1.0e-6), r > 1.0);
        let rel = p - foot;
        let size = cu.fall_sizes[i].xyz;
        let along = dot(rel, up);
        let flat = rel - up * along;
        let h = along - MIST_LIFT * size.y;
        let tall = size.y * select(1.0, MIST_RISE, h > 0.0);
        let q = dot(flat, flat) / (2.0 * size.x * size.x) + h * h / (2.0 * tall * tall);
        if q >= MIST_CUT {
            continue;
        }
        let puff = (exp(-q) - end) / (1.0 - end);
        // The wisps churn with the wind and the water time.
        let w = nz((p - drift) / 8.0 + vec3<f32>(0.13, 0.29, 0.41)).g;
        // Through the middle the ball's integral is sqrt(2 pi) of its spread.
        let peak = MIST_DEPTH * size.z / (2.5066 * size.x);
        let e = peak * puff * (0.6 + 0.6 * smoothstep(0.2, 0.85, w));
        let sun = cu.fall_sun[i];
        d += e;
        lit += e * mix(sun.x, sun.y, smoothstep(0.35 * size.y, 1.6 * size.y, along));
    }
    return vec2<f32>(min(d, MIST_MAX_EXTINCTION), select(1.0, lit / d, d > 0.0));
}

fn mist_ext(p: vec3<f32>) -> f32 {
    return mist_at(p).x;
}

// ------------------------------------------------------------------------------------------
// The density cache (#337): `ext_at(p, false)` on a grid about the camera, in clipmap levels, coarse
// first (the cell of each, in metres). A level is `cu.cache.y` cells on a side and `cu.cache.z` deep,
// about the direction `cl_up`: a place's horizontal coordinates are the gnomonic ones in metres at
// sea level and its vertical one is its height over sea level, from the level's floor.
const CACHE_CELL = array<f32, 3>(128.0, 32.0, 8.0);

// The extinction the cache holds at `p`, blended from the eight cells about it, from the finest level
// that holds the place with a cell to spare; -1 where there is none (no generation is live, or the place
// is outside every level).
fn cache_ext(at: vec3<f32>) -> f32 {
    let levels = cu.cache.x;
    if levels == 0u {
        return -1.0;
    }
    // The clouds have drifted since the generation was filled: what is at `at` now was at `at + shift`
    // then (the density function reads the noise at the place plus the wind's drift). Its height in the
    // layer is the place's own, as the function's is (`layer_ext`), so only the direction is shifted:
    // a wind that points up or down here moves the noise, not the layer.
    let dir = normalize(at + cu.cl_shift.xyz);
    let r = length(at);
    let c = dot(dir, cu.cl_up.xyz);
    if c < 0.5 {
        return -1.0;
    }
    let radius = cu.key_dir.w;
    let xy = vec2<f32>(dot(dir, cu.cl_east.xyz), dot(dir, cu.cl_north.xyz)) / c * radius;
    let h = r - radius;
    let across = f32(cu.cache.y);
    let deep = f32(cu.cache.z);
    for (var i = 0u; i < levels; i++) {
        let k = levels - 1u - i;
        let cell = CACHE_CELL[k];
        let uv = xy / (across * cell) + 0.5;
        let w = (h - cu.cl_floor[k]) / (deep * cell);
        if all(uv > vec2<f32>(1.0 / across)) && all(uv < vec2<f32>(1.0 - 1.0 / across)) && w > 1.0 / deep && w < 1.0 - 1.0 / deep {
            let layer = (f32(k) + w) / f32(levels);
            return max(textureSampleLevel(cloud_cache, nsamp, vec3<f32>(uv, layer), 0.0).x, 0.0);
        }
    }
    return -1.0;
}

// Whether this invocation counts the samples that the cache serves: `march_pass` does, on a frame that
// counts. The shadow fill and the sky pass sample far more places, mostly far from the camera, and would
// bury the march's own rate.
var<private> count_cache_samples = false;

// The extinction for the light's march and the shadow map's fill (no detail): the cache's where a level
// holds the place, and the density function's elsewhere (and on the floor, which has no cache).
fn ext_lit(p: vec3<f32>) -> f32 {
    let cached = cache_ext(p);
    let mist = mist_ext(p);
    if cached >= 0.0 {
        if count_cache_samples {
            atomicAdd(&counters[C_CACHE_HIT], 1u);
        }
        if mist > 0.0 {
            return cached + mist;
        }
        return cached;
    }
    if count_cache_samples {
        atomicAdd(&counters[C_CACHE_MISS], 1u);
    }
    let clouds = ext_soft(p);
    if mist > 0.0 {
        return clouds + mist;
    }
    return clouds;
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
// as `octaves` octaves of Wrenninge's sum: each has less extinction and a broader phase, and
// carries a share of the light of the one before. `puff` is 1 for a cumulus or a tower in
// daylight and 0 otherwise. A puff's octaves each carry as much as the first (#487), so that its
// lit side is white by its own scattering; and a puff takes three octaves on every tier, those past
// the tier's own with no phase of their own (isotropic), so that a small machine's puffs are as
// white and shaded as softly.
fn sun_scatter(od: f32, cos_t: f32, octaves: u32, puff: f32) -> f32 {
    let share = mix(0.62, PUFF_OCTAVE_SHARE, puff);
    let reach = mix(0.45, PUFF_OCTAVE_EXTINCTION, puff);
    let count = select(octaves, max(octaves, 3u), puff > 0.5);
    var s = 0.0;
    var a = 1.0;
    var b = 1.0;
    var c = 1.0;
    for (var k = 0u; k < count; k++) {
        // The forward lobe and the back one, and a share of isotropic scattering (1 over 4 pi): a puff lit from the
        // side is bright on its lit side and not only when the sun is behind it, so it reads as a round
        // white body with a shaded side.
        var ph = 0.0796;
        if k < octaves {
            ph = mix(mix(hg(cos_t, 0.75 * c), hg(cos_t, -0.25 * c), 0.3), 0.0796, ISOTROPIC);
        }
        s += b * ph * exp(-od * a);
        a *= reach;
        b *= share;
        c *= 0.5;
    }
    return s;
}

// The share of a cloud's scattering that goes everywhere alike.
const ISOTROPIC = 0.4;
// What each octave of a puff's light carries of the one before (a deck, cirrus and the sea: 0.62).
const PUFF_OCTAVE_SHARE = 1.0;
// What is left of the extinction from each octave of a puff to the next (elsewhere: 0.45). The
// later, stronger octaves are held nearer the lit side, so the shade stays a shade.
const PUFF_OCTAVE_EXTINCTION = 0.6;
// The light march's steps: shorter than the first build's so the self-shadow of a lobe (a few
// hundred metres across) is resolved rather than aliased by a 600 m step.
const LIGHT_STEPS = array<f32, 8>(10.0, 20.0, 35.0, 70.0, 130.0, 230.0, 380.0, 560.0);

// The optical depth from `p` towards the key light, from the density cache where it holds the place
// and from the density function elsewhere (the floor has no cache): the steps' midpoints,
// deterministically, with steps short enough that a lobe's self-shadow is resolved and no step so
// long that its density sample flips between empty and full over a pixel. (Jittered point samples
// turned the cloud's self-shadow into temporal noise, and the bands between the steps read as
// stripes.)
fn light_od(p: vec3<f32>) -> f32 {
    var od = 0.0;
    var t = 0.0;
    let n = min(cu.run.z, 8u);
    for (var i = 0u; i < n; i++) {
        let dt = LIGHT_STEPS[i];
        t += dt;
        od += ext_lit(p + cu.key_dir.xyz * (t - 0.5 * dt)) * dt;
    }
    return od;
}

// The light of the key reaches p: the Planet does not hide it (a soft edge).
fn key_visible(p: vec3<f32>) -> f32 {
    return smoothstep(-0.10, 0.12, dot(normalize(p), cu.key_dir.xyz));
}

// The sun-free sky as a surface sees it, by the cosine with the up: the light a cloud takes from
// the sky.
fn sky_table(mu: f32) -> vec3<f32> {
    return from_stored(textureSampleLevel(ground_sky_clear, nsamp, vec2<f32>(0.5, clamp(mu, 0.0, 1.0)), 0.0).xyz);
}

// The light a cloud sends towards the camera from a point at the height fraction `hf` of its
// layer, the optical depth `od_l` away from the key light, seen at the cosine `cos_t` from the
// light: the key's single scattering with the octaves, and the sky's ambient, darker at the base
// (#319) and brighter on the tops. `puff_weight` is 1 for a cumulus or a tower and 0 for a deck, cirrus
// or the sea. The one function of the cloud's light, which the Reference view calls too (slice 4).
fn cloud_light(od_l: f32, cos_t: f32, hf: f32, visible: f32, amb_top: vec3<f32>, amb_hor: vec3<f32>, ground: vec3<f32>, puff_weight: f32) -> vec3<f32> {
    // The sun is the light every other surface has: no boost of its own for a cloud (#487). The moon,
    // which is the key at night, keeps its small lift on the puffs until the night look (#490).
    let moon = cu.key_rad.w;
    let direct_puff = mix(1.0, 1.22, moon);
    // Daylight only: the moon's puffs keep the light they had.
    let puff = puff_weight * (1.0 - moon);
    let direct = cu.key_rad.xyz * (PI * mix(1.0, direct_puff, puff_weight) * sun_scatter(od_l, cos_t, cu.cfg.x, puff) * visible);
    // The sky's light on a cloud is the sun-free table's own colour, with no tint and no wash toward
    // grey (#487): a blue sky gives a blue-grey shade. The bases are darker than the tops (#319, the
    // Elements reveal's). The puffs' higher-contrast ambient (darker bases, brighter tops) is daylight
    // only; at night they keep the light they had.
    let sky = mix(
        mix(amb_hor * 1.1, amb_top * 1.9, hf),
        mix(amb_hor * 0.70, amb_top * 1.20, hf),
        puff,
    );
    let base_light = mix(
        mix(0.45, 1.0, smoothstep(0.0, 0.6, hf)),
        mix(0.28, 1.0, smoothstep(0.0, 0.65, hf)) * 0.78,
        puff,
    );
    return direct + sky * base_light + ground;
}

// The light that the ground sends up into a cloud's base (an extra of the ceiling): the ground's albedo
// times the key light on it and the horizon sky's, weakening with the height over the ground and towards
// the layer's top. Black where the tier has no ground bounce.
const GROUND_ALBEDO = 0.22;
fn ground_bounce(p: vec3<f32>, hf: f32, amb_hor: vec3<f32>) -> vec3<f32> {
    if (cu.cache.w & EXTRA_BOUNCE) == 0u {
        return vec3<f32>(0.0);
    }
    let on_ground = max(dot(normalize(p), cu.key_dir.xyz), 0.0);
    let alt = length(p) - cu.key_dir.w;
    let reach = exp(-max(alt, 0.0) / 1500.0) * (1.0 - hf);
    return GROUND_ALBEDO * (cu.key_rad.xyz * on_ground + amb_hor) * 0.5 * reach;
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

// The mist along one ray over `[t0, t1]`, the span inside the bounding spheres of the feet, lit
// through the one `cloud_light` as the clouds are.
fn march_mist(
    ro: vec3<f32>,
    rd: vec3<f32>,
    t0: f32,
    t1: f32,
    jit: f32,
    cos_t: f32,
    amb_top: vec3<f32>,
    amb_hor: vec3<f32>,
) -> Marched {
    var out: Marched;
    out.l = vec3<f32>(0.0);
    out.t = 1.0;
    out.front = -1.0;
    out.steps = 0u;
    out.entered = false;
    let len = t1 - t0;
    if len <= 0.0 {
        return out;
    }
    let n = clamp(u32(ceil(len / 0.5)), 4u, 128u);
    let step = len / f32(n);
    var t = t0 + jit * step;
    var wsum = 0.0;
    var dsum = 0.0;
    var od_last = 0.0;
    var t_od = -1.0e9;
    for (var i = 0u; i < 128u && t < t1; i++) {
        let p = ro + rd * t;
        out.steps += 1u;
        let at = mist_at(p);
        let d = at.x;
        if d > 1.0e-5 {
            out.entered = true;
            let a = 1.0 - exp(-d * step);
            if a > 1.0e-5 {
                var od_l = od_last;
                if t - t_od >= cu.march.z {
                    od_l = light_od(p);
                    od_last = od_l;
                    t_od = t;
                }
                // The mist is thin spray open to the whole sky, not the shaded base of a cloud: so
                // `cloud_light` sees it where a layer has no base darkening. In the land's shadow the
                // sky is all the light it has, and as a base it could not be seen there.
                let hf = 0.6;
                // lighting: Clouds
                let s_light = cloud_light(
                    od_l,
                    cos_t,
                    hf,
                    // The Planet's shadow, and the land's (`mist_sun`).
                    key_visible(p) * at.y,
                    amb_top,
                    amb_hor,
                    ground_bounce(p, hf, amb_hor),
                    0.45,
                );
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
        }
        t += step;
    }
    if wsum > 0.0 {
        out.front = dsum / wsum;
    }
    return out;
}

// `uv` is the pixel's place in the image, for the air's per-step transmittance (the extra EXTRA_AIR),
// which `air` says to apply: the sky pass marches in no pixel's frame and has none.
fn march_core(ro: vec3<f32>, rd: vec3<f32>, t_max: f32, jit: f32, uv: vec2<f32>, air: bool, mist: bool) -> Marched {
    var out: Marched;
    out.l = vec3<f32>(0.0);
    out.t = 1.0;
    out.front = -1.0;
    out.steps = 0u;
    out.entered = false;
    let radius = cu.key_dir.w;
    // lighting: Sky and atmosphere
    let amb_top = sky_table(0.97);
    // lighting: Sky and atmosphere
    let amb_hor = sky_table(0.08);
    let cos_t = dot(rd, cu.key_dir.xyz);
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
    var steps = 0u;
    let budget = cu.run.w;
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
        let want = 12.0 + cu.march.x * seg.x;
        let n = clamp(u32(ceil(len / want)), 6u, budget);
        // A step is never longer than 300 m: a longer one would saturate on a single sample of a
        // thin cloud (a ray along the horizon crosses tens of km of the layer); what the
        // iterations do not reach is cut off (the orbit's stand-in is slice 5).
        let step = min(len / f32(n), 300.0);
        // A puff's outline is crisp and a deck's is not: only the puffs' (cumulus and towers) are looked for
        // finely, in the empty air before them and at their surface.
        let puffy = ls.kind < 0.5 || (ls.kind > 2.5 && ls.kind < 3.5);
        var skip = 1.0;
        var t = seg.x + jit * step;
        // The last sample that had no cloud in it, to look for a cloud's edge from.
        var t_empty = seg.x;
        var was_empty = true;
        // Where the ray last went into a cloud.
        var t_in = t;
        // The optical depth towards the light of the last sample that was lit, and where it was: a tier that
        // reuses it (`cu.march.z` metres) lights a run of close samples once.
        var od_last = 0.0;
        var t_od = -1.0e9;
        for (var i = 0u; i < 256u && t < seg.y && i < n * 4u; i++) {
            var p = ro + rd * t;
            var d_low = ext_at(p, false);
            steps += 1u;
            if d_low <= 1e-6 {
                // Empty air before a puff is walked in strides grown by 1.25 to at most twice the
                // step (the other kinds 1.4 to 3): the denser billowed body hides the thin fringes
                // the old 1.5 cap was watching for, and the cache probe still shortens long strides.
                skip = select(min(skip * 1.4, 3.0), min(skip * 1.25, 2.0), puffy);
                t_empty = t;
                was_empty = true;
                // A new cloud body gets its own light: do not carry one across the gap.
                t_od = -1.0e9;
                var adv = step * skip;
                if puffy {
                    // A sparse stride can jump clean over a thin lobe (the dots on a far tower's side);
                    // where the coarse density cache says there is cloud at a quarter or three quarters
                    // of the stride, take a short step instead of the long one.
                    adv = min(adv, 450.0);
                    if adv > 60.0 && cu.cache.x > 0u {
                        let a1 = cache_ext(ro + rd * (t + 0.25 * adv));
                        let a2 = cache_ext(ro + rd * (t + 0.75 * adv));
                        if (a1 >= 0.0 && a1 > 1.0e-5) || (a2 >= 0.0 && a2 > 1.0e-5) {
                            adv = min(adv, 60.0);
                        } else if a1 < 0.0 && a2 < 0.0 {
                            adv = min(adv, 120.0);
                        }
                    }
                }
                t += adv;
                continue;
            }
            if puffy && was_empty && t - t_empty > 4.0 {
                // A cloud after an empty sample: its edge is somewhere between the two samples, and
                // a crisp one (a puff's) must not be found at whatever distance the stride landed on, or
                // every ray would see a different surface and the clouds would be banded. Four halvings
                // put the edge to within a sixteenth of the stride.
                var lo = t_empty;
                var hi = t;
                for (var b = 0u; b < 4u; b++) {
                    let mid = 0.5 * (lo + hi);
                    if ext_at(ro + rd * mid, false) > 1e-6 {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                steps += 4u;
                // The zero contour is the foot of the density ramp and holds almost nothing. Step a
                // short, fixed distance into it, so the first sample that counts sits on the surface
                // rather than a whole stride inside it: that is what makes a near puff's silhouette
                // firm instead of blurred over a stride, and deterministic rather than dithered.
                t = hi + 0.8 + 0.0003 * t;
                p = ro + rd * t;
                d_low = ext_at(p, false);
            }
            if was_empty {
                t_in = t;
            }
            was_empty = false;
            skip = 1.0;
            // The non-puff kinds' wisps of erosion sculpt their near surface; a puff's cauliflower
            // lumps are part of its shape now, so the near surface needs no second density evaluation.
            var d = d_low;
            if !puffy && t < 1500.0 {
                d = ext_at(p, true);
            }
            // In a cloud the stride is short enough that one sample is at most 1.2 of optical depth (a thick
            // body is crossed in a handful of samples, the ray is done by then). The cloud's surface, which
            // is what a puff's outline is in the picture, is crossed finely: 5 m and three tenths of a
            // percent of the distance, for the first 25 m (and three thousandths of the distance) after
            // the ray went in, and wherever the cloud is dense and the ray has not gone far into it. In a
            // thin cloud, or deep in one, it is as long as the budget says (24 m and 3% of the distance,
            // never over 300 m). The puff's stride is a distance from the camera, not a share of the
            // ray's segment: a segment's length varies with the terrain and the layer behind the puff,
            // which put the same cloud at different strides in neighbouring pixels. (A deck, cirrus and
            // the sea have no outline to cross finely: their stride is the march's.)
            let near = t - t_in < 25.0 + 0.003 * t;
            let fine = puffy && (near || (d > 0.004 && out.t > 0.7));
            var dt = select(step, clamp(1.2 / max(d, 1e-4), 4.0, min(300.0, select(24.0 + 0.03 * t, 5.0 + 0.003 * t, fine))), puffy);
            let a = 1.0 - exp(-d * dt);
            // A sample of a cloud's fringe is nothing to light: its share of the ray is under two thousandths.
            if a > 2e-3 {
                var od_l = od_last;
                if t - t_od >= cu.march.z {
                    od_l = light_od(p);
                    od_last = od_l;
                    t_od = t;
                }
                let hf = clamp((length(p) - radius - ls.base) / (ls.top - ls.base), 0.0, 1.0);
                // lighting: Clouds
                var s_light = cloud_light(od_l, cos_t, hf, key_visible(p), amb_top, amb_hor, ground_bounce(p, hf, amb_hor), select(0.0, 1.0, puffy));
                if air {
                    // The air between the camera and this sample takes its share of the cloud's light.
                    // lighting: Sky and atmosphere
                    let through = hazed(vec3<f32>(1.0), t * AIR_VOXELS_PER_METRE, uv, rd);
                    // lighting: Sky and atmosphere
                    let none = hazed(vec3<f32>(0.0), t * AIR_VOXELS_PER_METRE, uv, rd);
                    s_light *= max(through - none, vec3<f32>(0.0));
                }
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
    if wsum > 0.0 {
        out.front = dsum / wsum;
    }
    out.steps = steps;
    if mist && fall_count() > 0u {
        // The mist's spans on the ray: each foot's bounding ellipsoid clipped to the surface's
        // distance, sorted along the ray and merged where they overlap, so a ray through two
        // falls' mist marches each stretch of air once.
        let nf = min(fall_count(), MAX_FALLS);
        var segs: array<vec2<f32>, MAX_FALLS>;
        var nsegs = 0u;
        for (var i = 0u; i < nf; i++) {
            let s = mist_span(ro, rd, cu.falls[i].xyz, cu.fall_sizes[i].xy);
            let a = max(s.x, 0.0);
            let b = min(s.y, t_max);
            if b > a {
                segs[nsegs] = vec2<f32>(a, b);
                nsegs += 1u;
            }
        }
        // Insertion sort by the start along the ray (at most 24 spans).
        for (var i = 1u; i < nsegs; i++) {
            let v = segs[i];
            var j = i;
            while (j > 0u && segs[j - 1u].x > v.x) {
                segs[j] = segs[j - 1u];
                j -= 1u;
            }
            segs[j] = v;
        }
        // Merge the overlapping spans, in place at the front of the array.
        var merged = 0u;
        for (var i = 0u; i < nsegs; i++) {
            if merged > 0u && segs[i].x <= segs[merged - 1u].y {
                segs[merged - 1u].y = max(segs[merged - 1u].y, segs[i].y);
            } else {
                segs[merged] = segs[i];
                merged += 1u;
            }
        }
        let cloud_start = select(1.0e30, seg_a.x, seg_a.y > seg_a.x);
        let first_start = select(1.0e30, segs[0].x, merged > 0u);
        var mo: Marched;
        mo.l = vec3<f32>(0.0);
        mo.t = 1.0;
        mo.front = -1.0;
        mo.steps = 0u;
        mo.entered = false;
        for (var i = 0u; i < merged; i++) {
            let m = march_mist(ro, rd, segs[i].x, segs[i].y, jit, cos_t, amb_top, amb_hor);
            mo.steps += m.steps;
            mo.entered = mo.entered || m.entered;
            if m.entered || m.t < 1.0 {
                // Near to far: each span is seen through the ones before it.
                mo.l += mo.t * m.l;
                mo.t *= m.t;
                if mo.front < 0.0 {
                    mo.front = m.front;
                }
            }
        }
        out.steps += mo.steps;
        out.entered = out.entered || mo.entered;
        if mo.entered || mo.t < 1.0 {
            if first_start < cloud_start {
                let behind = out.l;
                let behind_t = out.t;
                let behind_front = out.front;
                out.l = mo.l + mo.t * behind;
                out.t = mo.t * behind_t;
                out.front = select(behind_front, mo.front, mo.front >= 0.0);
            } else {
                out.l = out.l + out.t * mo.l;
                out.t *= mo.t;
                if out.front < 0.0 {
                    out.front = mo.front;
                }
            }
        }
    }
    return out;
}

// The march seen from the camera: the air between it and the cloud's front is applied.
fn march(ro: vec3<f32>, rd: vec3<f32>, t_max: f32, jit: f32, uv: vec2<f32>) -> Marched {
    let per_step = (cu.cache.w & EXTRA_AIR) != 0u;
    var out = march_core(ro, rd, t_max, jit, uv, per_step, true);
    if out.front >= 0.0 {
        // The air between the camera and the cloud's front, applied once, with the `hazed` the
        // lit image's surfaces are hazed with: the cloud's light goes through it, and the air's own
        // light along that ray is added in proportion to how much cloud there is (`1 - T`): the
        // rest of the ray's air is in what the cloud lets through, the surface's haze or the sky.
        // `hazed` of black is that air's light alone.
        let front_voxels = out.front * AIR_VOXELS_PER_METRE;
        // With the air's transmittance taken sample by sample, only its own light is left to add.
        // lighting: Sky and atmosphere
        let air_light = hazed(vec3<f32>(0.0), front_voxels, uv, rd);
        if per_step {
            out.l = out.l + air_light * (1.0 - out.t);
        } else {
            // lighting: Sky and atmosphere
            let through = hazed(out.l, front_voxels, uv, rd);
            // The air's own light cannot be more than the light that went through it, up to rounding.
            out.l = max(through - air_light * out.t, vec3<f32>(0.0));
        }
    }
    return out;
}

fn pixel_dir(px: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let aspect = size.x / size.y;
    let ndc = px / size * 2.0 - 1.0;
    let tan_half = camera.params.x;
    return normalize(camera.forward.xyz + camera.right.xyz * (ndc.x * aspect * tan_half) - camera.up.xyz * (ndc.y * tan_half));
}

// The distance of the surface at `px` from the camera, in metres; NO_DEPTH where the ray hits
// nothing.
fn hit_distance(px: vec2<u32>) -> f32 {
    let g = textureLoad(gbuffer, px, 0);
    let t = bitcast<f32>(g.x);
    return select(NO_DEPTH, t / AIR_VOXELS_PER_METRE, t >= 0.0);
}

// Which pixel of its block the frame's ray goes through: a rotation over the block's pixels, in a
// 4 x 4 Bayer order (or the 2 x 2 one).
const BAYER = array<u32, 16>(0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u);
const BAYER2 = array<u32, 4>(0u, 3u, 1u, 2u);

fn block_offset(frame: u32, block: u32) -> vec2<u32> {
    if block == 1u {
        // The full resolution: every pixel is marched, with the jitter of its own ray.
        return vec2<u32>(0u);
    }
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
    // Interleaved gradient noise (Jimenez), turned by the golden ratio each frame: deterministic,
    // spatially blue and with no RNG state, so the march's per-pixel start offset is the same in
    // every view.
    let p = vec2<f32>(px) + 0.5;
    let ign = fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
    return fract(ign + f32(frame) * 0.61803398875);
}

@compute @workgroup_size(8, 8)
fn march_pass(@builtin(global_invocation_id) id: vec3<u32>) {
    let low = vec2<u32>(cu.sizes.xy);
    let full = vec2<u32>(cu.sizes.zw);
    if id.x >= low.x || id.y >= low.y {
        return;
    }
    let block = cu.run.y;
    count_cache_samples = counters_on();
    let off = block_offset(cu.run.x, block);
    let px = min(id.xy * block + off, full - vec2<u32>(1u));
    let size = vec2<f32>(full);
    let centre = vec2<f32>(px) + 0.5;
    let rd = pixel_dir(centre, size);
    let t_max = hit_distance(px);
    let jit = interleaved_noise(id.xy, cu.run.x);
    let uv = centre / size;
    let m = march(cu.cam.xyz, rd, t_max, jit, uv);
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
    textureStore(cur_w, id.xy, vec4<f32>(to_stored(l_out), t_out));
    textureStore(cur_aux_w, id.xy, vec4<f32>(m.front, t_max, 0.0, 0.0));
    if counters_on() {
        atomicAdd(&counters[C_PIXELS], 1u);
        if m.entered {
            atomicAdd(&counters[C_RAYS], 1u);
            atomicAdd(&counters[C_STEPS], m.steps);
            atomicMax(&counters[C_STEPS_MAX], m.steps);
            atomicMax(&counters[C_LMAX], bitcast<u32>(max(max(l_out.x, l_out.y), l_out.z)));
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
    // Where the history of this sample is: the world point at the front depth, seen by the old
    // camera (a ray with no cloud is reprojected as a point far away). The ray is the one through
    // the **block's centre**, which is where the history texel is taken to be (the composite's
    // texel-centre assumption), and not the jittered pixel that was marched: the front depth is
    // that of the jittered ray, and the clouds' fronts are smooth over a block. With the jittered
    // ray a still camera would fetch the history off the texel's centre every frame, and the
    // bilinear fetch would blur by up to 37% of a neighbour a frame.
    let centre_px = vec2<f32>(id.xy * block) + 0.5 * f32(block);
    let rd = pixel_dir(centre_px, size);
    let depth = select(aux.x, 60000.0, aux.x < 0.0);
    let point = cu.cam.xyz + rd * depth;
    let rel = point - cu.prev_cam.xyz;
    let z = dot(rel, cu.prev_fwd.xyz);
    var history_ok = (cu.cfg.z & 2u) != 0u && z > 0.1;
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
            // The front depth of the taps that have a cloud, weighted: a tap with none stores -1,
            // which must not be mixed into a depth.
            var depth_sum = 0.0;
            var depth_w = 0.0;
            for (var k = 0u; k < 4u; k++) {
                let o = vec2<i32>(i32(k & 1u), i32(k >> 1u));
                let q = clamp(i0 + o, vec2<i32>(0), vec2<i32>(low) - vec2<i32>(1));
                let wk = select(1.0 - fr.x, fr.x, o.x == 1) * select(1.0 - fr.y, fr.y, o.y == 1);
                h += textureLoad(hist_r, vec2<u32>(q), 0) * vec4<f32>(vec3<f32>(cu.march.w), 1.0) * wk;
                let tap_depth = textureLoad(hist_aux_r, vec2<u32>(q), 0).x;
                if tap_depth >= 0.0 {
                    depth_sum += tap_depth * wk;
                    depth_w += wk;
                }
            }
            let hist_depth = select(-1.0, depth_sum / depth_w, depth_w > 1.0e-4);
            let hc = clamp(h, lo, hi);
            // A history whose front depth disagrees with this frame's is another cloud.
            var depth_ok = true;
            if aux.x >= 0.0 && hist_depth >= 0.0 {
                depth_ok = abs(hist_depth - aux.x) < 0.3 * max(aux.x, 50.0);
            } else if (aux.x >= 0.0) != (hist_depth >= 0.0) && max(cur.w, h.w) < 0.9 {
                depth_ok = false;
            }
            if counters_on() {
                atomicAdd(&counters[C_HIST_VALID], 1u);
                let off_centre = abs(fr - round(fr));
                if max(off_centre.x, off_centre.y) > 0.02 {
                    atomicAdd(&counters[C_HIST_OFFCENTRE], 1u);
                }
                let in_light = vec4<f32>(vec3<f32>(cu.wind.w), 1.0);
                if length((hc - h) * in_light) > 0.05 * (0.05 + length(h * in_light)) {
                    atomicAdd(&counters[C_HIST_CLAMPED], 1u);
                }
                if !depth_ok {
                    atomicAdd(&counters[C_HIST_DEPTH_REJECT], 1u);
                }
            }
            // Stationary samples average over the frames of the block's rotation.
            let alpha = select(1.0, 1.0 / f32(block * block + 2u), depth_ok);
            result = mix(hc, cur, max(alpha, 0.06));
            if depth_ok && hist_depth >= 0.0 && aux.x >= 0.0 {
                depth_out = mix(hist_depth, aux.x, max(alpha, 0.06));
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
    let lit = textureLoad(lit_in, id.xy, 0);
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
    // lighting: Clouds
    // Both are stored pre-exposed (#488); their sum is held in a half float too.
    textureStore(output, id.xy, vec4<f32>(min(c.xyz + c.w * lit.xyz, vec3<f32>(65504.0)), lit.w));
}

// ------------------------------------------------------------------------------------------
// The composite's image over the lit image, inside the timed pass (a copy command would not be).

@compute @workgroup_size(8, 8)
fn copy_pass(@builtin(global_invocation_id) id: vec3<u32>) {
    let full = vec2<u32>(cu.sizes.zw);
    if id.x >= full.x || id.y >= full.y {
        return;
    }
    textureStore(output, id.xy, textureLoad(cloud_out, id.xy, 0));
}

// ------------------------------------------------------------------------------------------
// The Beer shadow map (#336, slice 1b): for each texel of a plane across the key light, the clouds
// on the line along the light through it: where the first one is (`front`, the line's coordinate
// `dot(p, light)` in metres), the mean extinction from there to the last, and the optical depth of
// them all. A place's depth is read against them (`cloud_shadow.wgsl`, in the lit image's module).
// The line is through the Planet's centre's plane, so its closest point to the centre is the
// texel's own and the chords of the shells are `sqrt(r^2 - m^2)` from it. A frame fills a few rows
// (`cu.sm_fill`); the generation is read from the frame after its last.

@compute @workgroup_size(8, 8)
fn shadow_fill(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = cu.sm_fill.z;
    if id.x >= size || id.y >= cu.sm_fill.y {
        return;
    }
    let grow = cu.sm_fill.x + id.y;
    let cascade = grow / size;
    if cascade >= (cu.sm_fill.w & 0xffffu) {
        return;
    }
    let row = grow % size;
    let cs = cu.sm_casc[cascade];
    let uv = (vec2<f32>(f32(id.x), f32(row)) + 0.5) / f32(size) * 2.0 - 1.0;
    let a = cs.x + uv.x * cs.z;
    let b = cs.y + uv.y * cs.z;
    var texel = vec4<f32>(0.0);
    if ((cu.sm_fill.w >> 16u) & 1u) != 0u {
        // The test pattern: a hard edge in the plane's `right` coordinate, at `sm_light.w` metres
        // (the Planet's own clouds have none that sharp), a thick cloud from it on. For a test of
        // what the denoiser does to a cloud shadow's edge (tests/clouds.rs).
        if a > cu.sm_light.w {
            texel = vec4<f32>(1.0e6, 4.0e-3, 4.0, 1.0);
        }
        textureStore(shadow_w, vec2<u32>(id.x, row), cascade, texel);
        return;
    }
    let o = cu.sm_right.xyz * a + cu.sm_up.xyz * b;
    let l = cu.sm_light.xyz;
    let m = sqrt(a * a + b * b);
    let radius = cu.key_dir.w;
    var od = 0.0;
    var front = -1.0e9;
    var back = 0.0;
    // The layers from the highest down, so that the light's way is followed.
    for (var j = 0u; j < layer_count(); j++) {
        let ls = layer_of(layer_count() - 1u - j);
        let r1 = radius + ls.top;
        if m >= r1 {
            continue;
        }
        let r0 = radius + ls.base;
        let t_out = sqrt((r1 - m) * (r1 + m));
        let t_in = select(-t_out, sqrt((r0 - m) * (r0 + m)), m < r0);
        let len = t_out - t_in;
        let n = clamp(u32(ceil(len / 200.0)), 8u, 48u);
        let dt = len / f32(n);
        for (var k = 0u; k < n; k++) {
            let t = t_out - (f32(k) + 0.5) * dt;
            let e = ext_lit(o + l * t);
            od += e * dt;
            if e > 1.0e-4 {
                if front < -1.0e8 {
                    front = t;
                }
                back = t;
            }
        }
    }
    if front > -1.0e8 && od > 0.0 {
        texel = vec4<f32>(front, od / max(front - back, 30.0), od, 1.0);
    }
    textureStore(shadow_w, vec2<u32>(id.x, row), cascade, texel);
}

// ------------------------------------------------------------------------------------------
// The clouds over black in the sun-free sky table (Frostbite's recipe): the table the views read as
// the sky a surface sees is `clouds + transmittance * clear sky`, each texel from the camera's
// view of the sky in that direction, the mean of its two mirrored azimuths (the table is of the
// azimuth from the sun, 0 to pi, the same on both sides of the sun's plane, and a cloud's sky is not).

@compute @workgroup_size(8, 8)
fn sky_clouds_pass(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= GROUND_SKY_W || id.y >= GROUND_SKY_H {
        return;
    }
    let clear = textureLoad(ground_sky_clear, id.xy, 0);
    if ((cu.sm_fill.w >> 17u) & 1u) != 0u {
        // A sky with no clouds in it (the Reference's frames, a clear Weather): the table as the
        // atmosphere made it.
        // (Stored as it is, pre-exposed already.)
        textureStore(ground_sky_w, id.xy, clear);
        return;
    }
    let dphi = (f32(id.x) + 0.5) / f32(GROUND_SKY_W) * ATMO_PI;
    let sin_el = (f32(id.y) + 0.5) / f32(GROUND_SKY_H);
    let cos_el = sqrt(max(1.0 - sin_el * sin_el, 0.0));
    let up = atmo.up.xyz;
    let towards = sun_horizontal();
    let across = cross(up, towards);
    let flat_a = cos(dphi) * towards + sin(dphi) * across;
    let flat_b = cos(dphi) * towards - sin(dphi) * across;
    let da = normalize(cos_el * flat_a + sin_el * up);
    let db = normalize(cos_el * flat_b + sin_el * up);
    let ma = march_core(cu.cam.xyz, da, 1.0e9, 0.5, vec2<f32>(0.5), false, false);
    let mb = march_core(cu.cam.xyz, db, 1.0e9, 0.5, vec2<f32>(0.5), false, false);
    let l = 0.5 * (ma.l + mb.l);
    let t = 0.5 * (ma.t + mb.t);
    // lighting: Clouds
    textureStore(ground_sky_w, id.xy, vec4<f32>(to_stored(l) + t * clear.xyz, clear.w));
}

// The water's mirror table (#487, `reflected_sky`), bound where `ground_sky_w` is: the clouds over
// black in the sky in each direction, one march a texel, all the way round in azimuth from the sun (0
// to 1 across the table is -pi to pi, the seam opposite the sun), so a reflected cloud is where the
// cloud is. The views' table averages the two sides of the sun's plane into one. The elevation is
// `ground_sky`'s, and the clear sky behind the clouds is its own, filtered up to this size.
@compute @workgroup_size(8, 8)
fn sky_mirror_pass(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(ground_sky_w);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let phi = ((f32(id.x) + 0.5) / f32(size.x) - 0.5) * 2.0 * ATMO_PI;
    let sin_el = (f32(id.y) + 0.5) / f32(size.y);
    let cos_el = sqrt(max(1.0 - sin_el * sin_el, 0.0));
    let up = atmo.up.xyz;
    let towards = sun_horizontal();
    let across = cross(up, towards);
    let d = normalize(cos_el * (cos(phi) * towards + sin(phi) * across) + sin_el * up);
    let half = 0.5 / vec2<f32>(f32(GROUND_SKY_W), f32(GROUND_SKY_H));
    let uv = clamp(vec2<f32>(abs(phi) / ATMO_PI, sin_el), half, 1.0 - half);
    let clear = textureSampleLevel(ground_sky_clear, nsamp, uv, 0.0);
    let m = march_core(cu.cam.xyz, d, 1.0e9, 0.5, vec2<f32>(0.5), false, false);
    // lighting: Clouds
    textureStore(ground_sky_w, id.xy, vec4<f32>(to_stored(m.l) + m.t * clear.xyz, clear.w));
}

// ------------------------------------------------------------------------------------------
// The density cache's fill (#337): the density function at the cells of the generation being built.
// A frame fills the slabs of `cu.cb_fill` (a slab is one layer of one level: slab `s` is the level
// `s / depth`, coarse first, and its layer `s % depth`), which is read from the frame after the last.

@compute @workgroup_size(8, 8, 1)
fn cache_fill(@builtin(global_invocation_id) id: vec3<u32>) {
    let across = cu.cache.y;
    if id.x >= across || id.y >= across || id.z >= cu.cb_fill.y {
        return;
    }
    let deep = cu.cache.z;
    let slab = cu.cb_fill.x + id.z;
    let level = slab / deep;
    let layer = slab % deep;
    if level >= cu.cb_fill.z {
        return;
    }
    let cell = CACHE_CELL[level];
    let xy = (vec2<f32>(f32(id.x), f32(id.y)) + 0.5 - f32(across) * 0.5) * cell;
    let h = cu.cb_floor[level] + (f32(layer) + 0.5) * cell;
    let radius = cu.key_dir.w;
    let dir = normalize(cu.cb_up.xyz + cu.cb_east.xyz * (xy.x / radius) + cu.cb_north.xyz * (xy.y / radius));
    let e = ext_soft(dir * (radius + h));
    textureStore(cache_w, vec3<u32>(id.x, id.y, level * deep + layer), vec4<f32>(e, 0.0, 0.0, 0.0));
}
