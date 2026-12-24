// The art direction's display transform (#202), run on the linear HDR image of either view: auto-
// exposure, bloom and the tone curve, in that order of dependence. It lights nothing: it changes
// how the light of the image is shown, and never reads or writes a view's running mean (the
// Reference view's mean stays the light of its samples, ADR 0005).
//
// The passes, each its own line in the GPU timings:
//   exposure        the mean of the log of the luminance, one partial sum per workgroup;
//   exposure_adapt  those summed, the exposure that puts the mean at middle grey (within -3 to +5
//                   stops), and the exposure of this frame: the one before it, moved towards that
//                   by `k` (1 - e^(-dt / tau)) in stops;
//   bloom_down      the image at a quarter of its size, a box of 4 x 4;
//   bloom_h         that blurred along x at three scales, one image each;
//   bloom_v         those blurred along y and averaged: the bloom, at a quarter of the size;
//   tone            the image, plus `bloom_strength` of the bloom, times the exposure, through the
//                   tone curve (the AgX-like one is the encoded image itself; Neutral is followed
//                   by the sRGB encoding), as the 8-bit image the upscaler and the copy to the
//                   window read.
// Bloom is linear, so it is blurred before the exposure and added in the same light: it commutes
// with exposure, and the exposure of the frame need not be known when it is blurred.

struct Post {
    // The source image's size in pixels, then the bloom images' (a quarter, rounded up).
    sizes: vec4<u32>,
    // The tone curve (0 off, 1 Neutral, 2 AgX, 3 Neutral desaturated); 1 if auto-exposure is on;
    // 1 if bloom is; then 1 if the image holds a debug view's colours, which are already encoded
    // and are copied as they are.
    stages: vec4<u32>,
    // How much of the bloom is added; the adaptation rate k (1 sets the exposure at once); 1 if the
    // exposure is held as it is; the share of colour that curve 3 keeps.
    params: vec4<f32>,
    // The three bloom blurs' standard deviations, in pixels of the bloom images; then the share of
    // middle grey that the exposure aims at (1 by day, less at night).
    sigmas: vec4<f32>,
    // The number of partial sums (the workgroups of `exposure`); 1 if the exposure is metered on
    // 4 x 4 boxes of pixels (the Reference view's), 0 if on pixels; then two unused.
    counts: vec4<u32>,
    // Diagnostic (not for art): x is 1 when a fixed exposure is set (the look-dev sweep), then
    // its value in stops (log2 of the exposure), overriding auto-exposure; z and w unused.
    fixed: vec4<f32>,
    // Look-dev (#469): x is 1 when the light-driven exposure is on, y its base exposure in stops
    // (log2 in U space), z the pixel trim limit in stops, w unused. All zero by default.
    look: vec4<f32>,
    // Look-dev: x is 1 when the bloom is mixed (not added), y the mix strength, z the chain
    // (0 plain, 1 AgX + CDL + grade_out, 2 Lottes + grade_out), w the CDL power. All zero by
    // default.
    look2: vec4<f32>,
    // Look-dev: x the CDL saturation, y the grade_out teal boost, z the grade_out gain, w the
    // vignette intensity. All zero by default.
    look3: vec4<f32>,
}

@group(0) @binding(0) var<uniform> post: Post;
@group(0) @binding(1) var source: texture_2d<f32>;
// One partial sum of the log luminance for each workgroup of `exposure`.
@group(0) @binding(2) var<storage, read_write> partials: array<f32>;
// The exposure's state: x is the exposure in stops (log2), y the exposure, z is 1 once it has been
// set (the first frame sets it at once).
@group(0) @binding(3) var<storage, read_write> exposure_state: array<f32>;
@group(0) @binding(4) var down_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var down_in: texture_2d<f32>;
@group(0) @binding(6) var blur_h0: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var blur_h1: texture_storage_2d<rgba16float, write>;
@group(0) @binding(8) var blur_h2: texture_storage_2d<rgba16float, write>;
@group(0) @binding(9) var blur_in0: texture_2d<f32>;
@group(0) @binding(10) var blur_in1: texture_2d<f32>;
@group(0) @binding(11) var blur_in2: texture_2d<f32>;
@group(0) @binding(12) var bloom_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(13) var bloom_in: texture_2d<f32>;
@group(0) @binding(14) var bloom_sampler: sampler;
@group(0) @binding(15) var shown: texture_storage_2d<rgba8unorm, write>;

// The grey that the exposure puts the image's mean at, and how far it may go: -3 to +5 stops.
const MIDDLE_GREY = 0.18;
const MIN_EXPOSURE = 0.125;
const MAX_EXPOSURE = 32.0;

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// The exposure that puts the mean of the log luminance at middle grey, within its range.
// `grey_share` is how much of middle grey it aims at: 1 by day, less at night (#203), so a night's
// dim scene is not shown as bright as a day's.
fn settled_exposure(mean_log_luminance: f32, grey_share: f32) -> f32 {
    return clamp(MIDDLE_GREY * grey_share / exp(mean_log_luminance), MIN_EXPOSURE, MAX_EXPOSURE);
}

var<workgroup> sums: array<f32, 256>;

@compute @workgroup_size(16, 16)
fn exposure(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
) {
    var value = 0.0;
    if id.x < post.sizes.x && id.y < post.sizes.y {
        let boxes = post.counts.y != 0u;
        // Metered on boxes, the thread at a box's corner takes the box's mean and the rest of the
        // box's threads count nothing: a few noisy samples' dark pixels then weigh as the box's
        // light does, not each as the darkest the exposure looks at.
        if !boxes || (id.x % 4u == 0u && id.y % 4u == 0u) {
            var c = vec3<f32>(0.0);
            if boxes {
                let last = vec2<i32>(post.sizes.xy) - 1;
                for (var y = 0; y < 4; y++) {
                    for (var x = 0; x < 4; x++) {
                        c += textureLoad(source, min(vec2<i32>(id.xy) + vec2<i32>(x, y), last), 0).rgb;
                    }
                }
                c /= 16.0;
            } else {
                c = textureLoad(source, vec2<i32>(id.xy), 0).rgb;
            }
            // A pixel that is black or not a number counts as the darkest the exposure looks at.
            value = log(max(luminance(c), 1e-4));
            if value != value {
                value = log(1e-4);
            }
        }
    }
    sums[local] = value;
    workgroupBarrier();
    for (var stride = 128u; stride > 0u; stride >>= 1u) {
        if local < stride {
            sums[local] += sums[local + stride];
        }
        workgroupBarrier();
    }
    if local == 0u {
        partials[group.y * groups.x + group.x] = sums[0];
    }
}

@compute @workgroup_size(256)
fn exposure_adapt(@builtin(local_invocation_index) local: u32) {
    var sum = 0.0;
    for (var i = local; i < post.counts.x; i += 256u) {
        sum += partials[i];
    }
    sums[local] = sum;
    workgroupBarrier();
    for (var stride = 128u; stride > 0u; stride >>= 1u) {
        if local < stride {
            sums[local] += sums[local + stride];
        }
        workgroupBarrier();
    }
    if local == 0u {
        var pixels = f32(post.sizes.x) * f32(post.sizes.y);
        if post.counts.y != 0u {
            pixels = f32(post.sizes.z) * f32(post.sizes.w);
        }
        let mean = sums[0] / pixels;
        var target_stops = log2(settled_exposure(mean, post.sigmas.w));
        // Look-dev (#469): the exposure is driven by the light's EV100 and the pixel metering is
        // only a trim within +/- look.z stops of it.
        if post.look.x != 0.0 {
            let pixel_stops = log2(MIDDLE_GREY) - mean / 0.6931471805599453;
            target_stops = clamp(pixel_stops, post.look.y - post.look.z, post.look.y + post.look.z);
        }
        // The eye adapts in stops, so a step of N stops takes the same time to cross whether the
        // image went brighter or darker. The first frame has nothing to adapt from.
        var stops = target_stops;
        if exposure_state[2] != 0.0 {
            // A rate of 1 sets the exposure at once: exactly, not through
            // `old + (target - old)`, whose rounding can differ from `target` by an ulp.
            if post.params.y < 1.0 {
                stops = exposure_state[0] + (target_stops - exposure_state[0]) * post.params.y;
            }
            // A held exposure is the one already metered (the Reference view's, once it has enough
            // samples to meter): it is kept as it is.
            if post.params.z != 0.0 {
                stops = exposure_state[0];
            }
        }
        // The diagnostic fixed exposure overrides auto-exposure and its adaptation.
        if post.fixed.x != 0.0 {
            stops = post.fixed.y;
        }
        exposure_state[0] = stops;
        exposure_state[1] = exp2(stops);
        exposure_state[2] = 1.0;
    }
}

@compute @workgroup_size(8, 8)
fn bloom_down(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= post.sizes.z || id.y >= post.sizes.w {
        return;
    }
    let last = vec2<i32>(post.sizes.xy) - 1;
    var sum = vec3<f32>(0.0);
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let at = clamp(vec2<i32>(id.xy) * 4 + vec2<i32>(x, y), vec2<i32>(0), last);
            sum += textureLoad(source, at, 0).rgb;
        }
    }
    textureStore(down_out, id.xy, vec4<f32>(sum / 16.0, 1.0));
}

// One Gaussian of standard deviation `sigma` over `image` at `at`, along `axis`, with the image's
// edge repeated beyond it (as the CPU prototype's was).
fn blur(image: texture_2d<f32>, at: vec2<i32>, axis: vec2<i32>, sigma: f32) -> vec3<f32> {
    let last = vec2<i32>(post.sizes.zw) - 1;
    let radius = i32(ceil(sigma * 3.0));
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var i = -radius; i <= radius; i++) {
        let w = exp(-f32(i * i) / (2.0 * sigma * sigma));
        sum += textureLoad(image, clamp(at + axis * i, vec2<i32>(0), last), 0).rgb * w;
        total += w;
    }
    return sum / total;
}

@compute @workgroup_size(8, 8)
fn bloom_h(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= post.sizes.z || id.y >= post.sizes.w {
        return;
    }
    let at = vec2<i32>(id.xy);
    textureStore(blur_h0, id.xy, vec4<f32>(blur(down_in, at, vec2<i32>(1, 0), post.sigmas.x), 1.0));
    textureStore(blur_h1, id.xy, vec4<f32>(blur(down_in, at, vec2<i32>(1, 0), post.sigmas.y), 1.0));
    textureStore(blur_h2, id.xy, vec4<f32>(blur(down_in, at, vec2<i32>(1, 0), post.sigmas.z), 1.0));
}

@compute @workgroup_size(8, 8)
fn bloom_v(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= post.sizes.z || id.y >= post.sizes.w {
        return;
    }
    let at = vec2<i32>(id.xy);
    let glow = blur(blur_in0, at, vec2<i32>(0, 1), post.sigmas.x)
        + blur(blur_in1, at, vec2<i32>(0, 1), post.sigmas.y)
        + blur(blur_in2, at, vec2<i32>(0, 1), post.sigmas.z);
    textureStore(bloom_out, id.xy, vec4<f32>(glow / 3.0, 1.0));
}

// The Khronos PBR Neutral tone mapper: colour-faithful until a colour is close to white, then a
// shoulder that rolls the brightest channel off towards 1 and desaturates what is brightest. The
// constants are the standard's; this is the owner's pick of #148.
fn neutral(colour: vec3<f32>) -> vec3<f32> {
    let start_compression = 0.8 - 0.04;
    let desaturation = 0.15;
    let lowest = min(colour.x, min(colour.y, colour.z));
    var offset = 0.04;
    if lowest < 0.08 {
        offset = lowest - 6.25 * lowest * lowest;
    }
    var c = colour - offset;
    let peak = max(c.x, max(c.y, c.z));
    if peak < start_compression {
        return c;
    }
    let d = 1.0 - start_compression;
    let new_peak = 1.0 - d * d / (peak + d - start_compression);
    c *= new_peak / peak;
    let g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return mix(c, vec3<f32>(new_peak), g);
}

// The prototype's AgX-like curve (Sobotka's, in the polynomial form of Wrensch), as it rendered the
// look-dev sheet (#200). Its result is already display-encoded.
fn agx(colour: vec3<f32>) -> vec3<f32> {
    let agx_in = mat3x3<f32>(
        vec3<f32>(0.842479, 0.04232824, 0.04237565),
        vec3<f32>(0.0784336, 0.8784686, 0.0784336),
        vec3<f32>(0.07922374, 0.07916613, 0.87914297),
    );
    let agx_out = mat3x3<f32>(
        vec3<f32>(1.1968790, -0.05289685, -0.05297164),
        vec3<f32>(-0.09802088, 1.1519031, -0.09804345),
        vec3<f32>(-0.09902974, -0.09896118, 1.1510737),
    );
    let min_ev = -12.47393;
    let max_ev = 4.026069;
    let v = agx_in * max(colour, vec3<f32>(1e-10));
    let x = (clamp(log2(v), vec3<f32>(min_ev), vec3<f32>(max_ev)) - min_ev) / (max_ev - min_ev);
    let x2 = x * x;
    let x4 = x2 * x2;
    let curve = 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2
        + 0.1191 * x - 0.00232;
    return clamp(agx_out * curve, vec3<f32>(0.0), vec3<f32>(1.0));
}

// Linear colour to the image's sRGB-encoded values with the true curve, clamped to 0..1 (the same
// as `encode` in common.wgsl, which the kernels use; this file is a module of its own).
fn encode_srgb(linear: vec3<f32>) -> vec3<f32> {
    let c = clamp(linear, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, 12.92 * c, c <= vec3<f32>(0.0031308));
}

// ---- Look-dev chains (#469), only reached when post.look2.z is non-zero.

// The Punchy-like CDL on the AgX output: power, then saturation about Rec.709 luminance.
fn cdl(colour: vec3<f32>) -> vec3<f32> {
    let p = pow(clamp(colour, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(post.look2.w));
    let luminance = dot(p, vec3<f32>(0.2126, 0.7152, 0.0722));
    return clamp(vec3<f32>(luminance) + (p - vec3<f32>(luminance)) * post.look3.x,
        vec3<f32>(0.0), vec3<f32>(1.0));
}

// Timothy Lottes' 2016 filmic curve with Photon's constants, per channel.
fn lottes(colour: vec3<f32>) -> vec3<f32> {
    let a = vec3<f32>(1.5);
    let d = vec3<f32>(0.91);
    let hdr_max = vec3<f32>(8.0);
    let mid_in = vec3<f32>(0.26);
    let mid_out = vec3<f32>(0.32);
    let ad = a * d;
    let b = (-pow(mid_in, a) + pow(hdr_max, a) * mid_out)
        / ((pow(hdr_max, ad) - pow(mid_in, ad)) * mid_out);
    let c = (pow(hdr_max, ad) * pow(mid_in, a)
        - pow(hdr_max, a) * pow(mid_in, ad) * mid_out)
        / ((pow(hdr_max, ad) - pow(mid_in, ad)) * mid_out);
    let x = max(colour, vec3<f32>(0.0));
    return clamp(pow(x, a) / (pow(x, ad) * b + c), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Photon's periodic smooth bump and hue isolation, for the output grade.
fn pulse_hue(x: f32, center: f32, width: f32, period: f32) -> f32 {
    let t = (x - center + 0.5 * period) / period;
    let wrapped = fract(t) * period - 0.5 * period;
    let d = abs(wrapped) / width;
    if d > 1.0 {
        return 0.0;
    }
    return 1.0 - d * d * (3.0 - 2.0 * d);
}

fn isolate_hue(hsl: vec3<f32>, center: f32, width: f32) -> f32 {
    if hsl.y < 1e-2 || hsl.z < 1e-2 {
        return 0.0;
    }
    return pulse_hue(hsl.x * 360.0, center, width, 360.0);
}

fn rgb_to_hsl(c: vec3<f32>) -> vec3<f32> {
    let k = vec4<f32>(0.0, -1.0 / 3.0, 2.0 / 3.0, -1.0);
    let s1 = step(c.b, c.g);
    let p = mix(vec4<f32>(c.b, c.g, k.w, k.z), vec4<f32>(c.g, c.b, k.x, k.y),
        vec4<f32>(s1, s1, s1, s1));
    let s2 = step(p.x, c.r);
    let q = mix(vec4<f32>(p.x, p.y, p.w, c.r), vec4<f32>(c.r, p.y, p.z, p.x),
        vec4<f32>(s2, s2, s2, s2));
    let d = q.x - min(q.w, q.y);
    let e = 1e-6;
    return vec3<f32>(abs(q.z + (q.w - q.y) / (6.0 * d + e)), d / (q.x + e), q.x);
}

fn hsl_to_rgb(c: vec3<f32>) -> vec3<f32> {
    let k = vec4<f32>(1.0, 2.0 / 3.0, 1.0 / 3.0, 3.0);
    let sat = clamp(c.y, 0.0, 1.0);
    let light = clamp(c.z, 0.0, 1.0);
    let p = abs(fract(vec3<f32>(c.x) + k.xyz) * 6.0 - vec3<f32>(k.w));
    let mixed = mix(vec3<f32>(k.x),
        clamp(p - vec3<f32>(k.x), vec3<f32>(0.0), vec3<f32>(1.0)),
        vec3<f32>(sat, sat, sat));
    return vec3<f32>(light) * mixed;
}

fn photon_gain(x: vec3<f32>, k: f32) -> vec3<f32> {
    var out = vec3<f32>(0.0);
    for (var i = 0; i < 3; i++) {
        let v = x[i];
        if v < 0.5 {
            out[i] = 0.5 * pow(2.0 * v, k);
        } else {
            out[i] = 1.0 - 0.5 * pow(2.0 * (1.0 - v), k);
        }
    }
    return out;
}

// Photon's grade_output: sqrt space, teal saturation boost, S-curve gain, then squared.
fn grade_out(colour: vec3<f32>) -> vec3<f32> {
    let rgb = sqrt(clamp(colour, vec3<f32>(0.0), vec3<f32>(1.0)));
    var hsl = rgb_to_hsl(rgb);
    let teal = isolate_hue(hsl, 210.0, 20.0);
    hsl.y = hsl.y * (1.0 + post.look3.y * teal);
    let graded = hsl_to_rgb(hsl);
    let gained = photon_gain(graded, post.look3.z);
    return clamp(gained * gained, vec3<f32>(0.0), vec3<f32>(1.0));
}

// Photon's vignette: 1 at the centre, falling toward the edges.
fn vignette(uv: vec2<f32>) -> f32 {
    let x = 16.0 * (uv.x * uv.y - uv.x) * (uv.x * uv.y - uv.y);
    return pow(max(x, 0.0), post.look3.w);
}

@compute @workgroup_size(8, 8)
fn tone(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= post.sizes.x || id.y >= post.sizes.y {
        return;
    }
    let c = textureLoad(source, vec2<i32>(id.xy), 0).rgb;
    // A debug view's colours are what the view means: not exposed, not bloomed, not toned.
    if post.stages.w != 0u {
        textureStore(shown, id.xy, vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0));
        return;
    }
    var colour = c;
    if post.stages.z != 0u {
        let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(post.sizes.xy);
        let bloomed = textureSampleLevel(bloom_in, bloom_sampler, uv, 0.0).rgb;
        if post.look2.x != 0.0 {
            colour = mix(c, bloomed, post.look2.y);
        } else {
            colour += post.params.x * bloomed;
        }
    }
    if post.stages.y != 0u {
        colour *= exposure_state[1];
    }
    if post.look2.z == 1.0 {
        var graded = cdl(agx(max(colour, vec3<f32>(0.0))));
        graded = grade_out(graded);
        let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(post.sizes.xy);
        textureStore(shown, id.xy, vec4<f32>(graded * vignette(uv), 1.0));
        return;
    }
    if post.look2.z == 2.0 {
        // Photon's Lottes and grade_output are in linear display space and its sRGB framebuffer
        // encodes the result; `shown` is display-encoded, so encode here.
        var graded = lottes(max(colour, vec3<f32>(0.0)));
        graded = grade_out(graded);
        let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(post.sizes.xy);
        textureStore(shown, id.xy, vec4<f32>(encode_srgb(graded * vignette(uv)), 1.0));
        return;
    }
    if post.stages.x == 2u {
        textureStore(shown, id.xy, vec4<f32>(agx(max(colour, vec3<f32>(0.0))), 1.0));
        return;
    }
    if post.stages.x != 0u {
        colour = neutral(max(colour, vec3<f32>(0.0)));
    }
    if post.stages.x == 3u {
        let luminance = dot(colour, vec3<f32>(0.2126, 0.7152, 0.0722));
        colour = vec3<f32>(luminance) + (colour - vec3<f32>(luminance)) * post.params.w;
    }
    textureStore(shown, id.xy, vec4<f32>(encode_srgb(colour), 1.0));
}
