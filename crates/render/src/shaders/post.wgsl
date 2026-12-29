// The art direction's display transform (#202), run on the linear HDR image of either view: auto-
// exposure, bloom and the tone curve, in that order of dependence. It lights nothing: it changes
// how the light of the image is shown, and never reads or writes a view's running mean (the
// Reference view's mean stays the light of its samples, ADR 0005).
//
// The passes, each its own line in the GPU timings:
//   exposure        the mean of the log of the luminance, one partial sum per workgroup, and after
//                   dusk the histogram of the bright pixels;
//   exposure_adapt  those summed, the exposure that puts the mean at middle grey, held within what
//                   the light allows (the Camera exposure: camera_exposure.rs), taken part of the
//                   way to the night's through the evening and closed further for bright pixels
//                   after dusk (docs/look.md), and the exposure of this frame: the one before it,
//                   moved towards that by `k` (1 - e^(-dt / tau)) in stops;
//   bloom_down      the image at a quarter of its size, a box of 4 x 4;
//   bloom_h         that blurred along x at three scales, one image each;
//   bloom_v         those blurred along y and averaged: the bloom, at a quarter of the size;
//   tone            the image with the bloom mixed in, times the exposure, through the Lottes curve,
//                   the Grade (docs/look.md) and one sRGB encode, as the 8-bit image the upscaler and
//                   the copy to the window read.
// Bloom is linear, so it is blurred before the exposure and added in the same light: it commutes
// with exposure, and the exposure of the frame need not be known when it is blurred.

struct Post {
    // The source image's size in pixels, then the bloom images' (a quarter, rounded up).
    sizes: vec4<u32>,
    // 1 if the tone curve and the Grade are on; 1 if auto-exposure is; 1 if bloom is; then 1 if
    // the image holds a debug view's colours, which are already encoded and are copied as they are.
    stages: vec4<u32>,
    // How much of the image is the bloom; the adaptation rate k (1 sets the exposure at once); 1 if
    // the exposure is held as it is; how many stops the pixels may close the camera below the
    // light's setting.
    params: vec4<f32>,
    // The three bloom blurs' standard deviations, in pixels of the bloom images; then how
    // much of the shadow lift there is at the camera's height (post.rs `lift_in_the_air`), which is
    // also how much a black pixel counts in the metering: fully on the ground, not at all in space.
    sigmas: vec4<f32>,
    // The number of partial sums (the workgroups of `exposure`); 1 if the exposure is metered on
    // 4 x 4 boxes of pixels (the Reference view's), 0 if on pixels; then what a texel of `source`
    // is multiplied by to be light (an f32's bits: the inverse of the frame's pre-exposure, #488);
    // then one unused.
    counts: vec4<u32>,
    // The stops of the light outdoors; the stops of the night limit; the stops of the most the
    // camera closes; how many stops the pixels may open it past the light's setting.
    camera: vec4<f32>,
    // How much of the night Grade's ground there is outdoors (0 to 1); how much of the night's
    // shadow lift (the same, unmuted); the share of the
    // sky at which the camera is fully outdoors; how much of the Golden hour there is (0 to 1).
    light: vec4<f32>,
    // How far the evening is from day to night (0 to 1); the stops that show what is in front of
    // the camera now as bright as the night will; how much the highlights close the camera (0 by
    // day); the Moon's share of the night's light, as strongly as the look tints by it at this
    // hour and height (0 to 1 in the game).
    dusk: vec4<f32>,
}

@group(0) @binding(0) var<uniform> post: Post;
@group(0) @binding(1) var source: texture_2d<f32>;
// One partial sum for each workgroup of `exposure`: the weighted log luminance and the weight.
@group(0) @binding(2) var<storage, read_write> partials: array<vec2<f32>>;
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
// x is the share of the sky that the camera sees, 0 to 1; y the share of the probe's rays that end
// in foliage (sky_probe.wgsl).
@group(0) @binding(16) var<storage, read> sky_share: array<f32>;
// The bright pixels, by how far they are over HIGHLIGHT at the night limit's exposure: bins of half
// a stop from HIGHLIGHT_FIRST. The first HIGHLIGHT_BINS words count each bin's pixels, the rest sum
// how far into the bin they are, in sixteenths of it.
@group(0) @binding(17) var<storage, read_write> highlights: array<atomic<u32>, 64>;

// The grey that the exposure puts the image's mean at.
const MIDDLE_GREY = 0.18;
// How far past the widest the camera may open a pixel's own wish still counts, in stops. A pixel
// darker than that counts as this dark: otherwise a black cave mouth on a quarter of a noon picture
// opens the camera all the way and burns out the rest of it.
const PAST_THE_WINDOW = 3.0;
// In space, where black pixels do not count, a pixel's weight rises from none at the darkest the
// metering looks at to all of it this many stops above.
const SPACE_FADE_STOPS = 2.0;
// The highlights (#490): after dusk the camera closes until the brightest HIGHLIGHT_SHARE of the
// picture sits at HIGHLIGHT (linear, before the curve) in the log mean, so that a lamp is not a
// white patch. No further than HIGHLIGHT_MOST stops under the night limit's exposure.
const HIGHLIGHT = 2.0;
const HIGHLIGHT_SHARE = 0.02;
const HIGHLIGHT_MOST = 6.0;
const HIGHLIGHT_BINS = 32u;
const HIGHLIGHT_FIRST = -4.0;
const HIGHLIGHT_STEP = 0.5;

// Under a canopy (camera_exposure.rs `canopy_stops`, which says what these are).
const CANOPY_SHARE = vec2<f32>(0.2, 0.55);
const CANOPY_MOON_STOPS = 4.0;
const CANOPY_GOLDEN_STOPS = 0.35;
// How much the Grade lifts the darkest tones under a canopy by the Moon (#621), as a share of each:
// trunks and the ground close by can be made out. A lift in the Grade and not more exposure, which
// the highlights guard holds, so that a lamp there looks as it does without it.
const CANOPY_MOON_LIFT = 0.8;
// The lift takes every tone up to the first of these (in the Grade's square-root space), tinted or
// not, and none of the untinted ones past the second: a leaf lit only by a bounce off brown bark
// reads as warm to `moon_tinted` and would stay a black speck among the lifted ones.
const CANOPY_LIFT_DARK = vec2<f32>(0.09, 0.17);

// The Lottes curve (post.rs `Lottes`): contrast, shoulder, the most light it holds, and the grey
// it takes to what grey.
const LOTTES_A = 1.5;
const LOTTES_D = 0.91;
const LOTTES_MAX = 8.0;
const LOTTES_MID_IN = 0.26;
const LOTTES_MID_OUT = 0.32;

// The Grade (post.rs has the same, and says what each is for).
const TEAL = 0.10;
const TEAL_HUE = 210.0;
const TEAL_HUE_HALF_WIDTH = 20.0;
const GAIN = 1.05;
const VIGNETTE = 0.05;
const LIFT = 0.03;
const NIGHT_LIFT = 0.04;
const NIGHT_COOL = vec3<f32>(0.83, 1.01, 1.40);
const NIGHT_DIM = vec2<f32>(0.04, 0.25);
const MOONLIT_MUTE = 0.27;
const MOONLIT_COOL = vec3<f32>(0.64, 1.015, 1.92);
const MOONLIT_DIM = vec2<f32>(0.3, 0.9);
const GOLDEN_BALANCE = vec3<f32>(0.98, 1.0, 0.95);
const GOLDEN_SLOPE = vec3<f32>(1.175, 0.99, 0.81);

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// The light that `source` or a bloom image holds: they are stored pre-exposed, to keep the detail
// of dim light in half floats (camera_exposure.rs `pre_exposure_scale`). A debug view's colours are
// not light, and are not stored so.
fn light_of(stored: vec3<f32>) -> vec3<f32> {
    return stored * bitcast<f32>(post.counts.z);
}

// How much of the camera's setting is the daylight's (camera_exposure.rs `daylight_weight`).
fn daylight_weight() -> f32 {
    return smoothstep(0.0, post.light.z, sky_share[0]);
}

// How far under a canopy the camera counts itself, 0 to 1.
fn canopy_share() -> f32 {
    return smoothstep(CANOPY_SHARE.x, CANOPY_SHARE.y, sky_share[1]);
}

// The stops the camera opens further under a canopy (camera_exposure.rs `canopy_stops`): by the
// Moon, and at the Golden hour.
fn canopy_stops() -> f32 {
    return canopy_share() * (CANOPY_MOON_STOPS * saturate(post.dusk.w)
        + CANOPY_GOLDEN_STOPS * post.light.w * daylight_weight());
}

// The least and the most stops the light allows (camera_exposure.rs `exposure_window`). Outdoors
// that is a trim about the light's own setting; with no sky the pixels alone set it, up to the night
// limit.
fn stops_window() -> vec2<f32> {
    let day = post.camera.x;
    let night = post.camera.y;
    let brightest = post.camera.z;
    let up = post.camera.w;
    let down = post.params.w;
    let w = daylight_weight();
    let upper = min(mix(night, day, w) + up, night);
    let lower = min(mix(brightest, min(day - down, night), w), upper);
    return vec2<f32>(lower, upper);
}

// The luminance the exposure puts the image's mean at.
fn grey_luminance() -> f32 {
    return MIDDLE_GREY;
}

// A pixel's log2 luminance times its weight in the mean, and that weight.
fn metered(pixel: f32) -> vec2<f32> {
    let darkest = log2(grey_luminance()) - stops_window().y - PAST_THE_WINDOW;
    var value = darkest;
    // False for a pixel that is not a number, which counts as black.
    if pixel > 0.0 {
        value = max(log2(pixel), darkest);
    }
    let lit = smoothstep(0.0, SPACE_FADE_STOPS, value - darkest);
    let weight = mix(lit, 1.0, post.sigmas.w);
    return vec2<f32>(value * weight, weight);
}

var<workgroup> sums: array<vec2<f32>, 256>;
var<workgroup> bright: array<atomic<u32>, 64>;

// Counts a pixel into the histogram of the highlights.
fn count_highlight(pixel: f32) {
    var over = HIGHLIGHT_FIRST;
    // False for a pixel that is not a number, which counts as black.
    if pixel > 0.0 {
        over = log2(pixel / HIGHLIGHT) + post.camera.y;
    }
    let at = clamp((over - HIGHLIGHT_FIRST) / HIGHLIGHT_STEP, 0.0, f32(HIGHLIGHT_BINS));
    let bin = min(u32(at), HIGHLIGHT_BINS - 1u);
    atomicAdd(&bright[bin], 1u);
    atomicAdd(&bright[HIGHLIGHT_BINS + bin], u32(round((at - f32(bin)) * 16.0)));
}

// The mean over HIGHLIGHT, in stops at the night limit's exposure, of the brightest
// HIGHLIGHT_SHARE of the pixels counted, and empties the histogram.
fn highlight_mean() -> f32 {
    var counts: array<u32, 32>;
    var into: array<u32, 32>;
    var total = 0.0;
    for (var i = 0u; i < HIGHLIGHT_BINS; i++) {
        counts[i] = atomicExchange(&highlights[i], 0u);
        into[i] = atomicExchange(&highlights[HIGHLIGHT_BINS + i], 0u);
        total += f32(counts[i]);
    }
    let wanted = total * HIGHLIGHT_SHARE;
    var left = wanted;
    var sum = 0.0;
    for (var i = i32(HIGHLIGHT_BINS) - 1; i >= 0; i--) {
        // Part of a bin is taken at the bin's mean.
        let taken = min(f32(counts[i]), left);
        let mean = f32(into[i]) / (16.0 * max(f32(counts[i]), 1.0));
        sum += taken * (HIGHLIGHT_FIRST + HIGHLIGHT_STEP * (f32(i) + mean));
        left -= taken;
    }
    return select(HIGHLIGHT_FIRST, sum / wanted, wanted > 0.0);
}

@compute @workgroup_size(16, 16)
fn exposure(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) local: u32,
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
) {
    var value = vec2<f32>(0.0);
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
            let y = luminance(light_of(c));
            value = metered(y);
            if post.dusk.z > 0.0 {
                count_highlight(y);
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
    if local < 2u * HIGHLIGHT_BINS {
        let count = atomicLoad(&bright[local]);
        if count > 0u {
            atomicAdd(&highlights[local], count);
        }
    }
}

@compute @workgroup_size(256)
fn exposure_adapt(@builtin(local_invocation_index) local: u32) {
    var sum = vec2<f32>(0.0);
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
        // What puts the mean of the log luminance at middle grey, held within the window. With
        // nothing lit to meter (empty space) the camera opens all the way.
        let window = stops_window();
        var target_stops = window.y;
        if sums[0].y > 0.0 {
            let mean = sums[0].x / sums[0].y;
            // What the camera would do with no night limit.
            let w = daylight_weight();
            let open = mix(post.camera.y, post.camera.x, w) + post.camera.w;
            var stops = clamp(log2(grey_luminance()) - mean, window.x, open);
            // The evening (#490): the camera follows the falling light only in part, so that the
            // picture goes evenly from what it is by day to what it will be by night. No sky, no
            // evening.
            stops -= post.dusk.x * w * max(stops - post.dusk.y, 0.0);
            target_stops = min(stops, window.y);
        }
        // Under a canopy it opens further, past the night limit too (#621); before the highlights,
        // which still close it for a lamp.
        target_stops += canopy_stops();
        // The highlights close the camera further once the sun is down: a lamp.
        if post.dusk.z > 0.0 {
            let held = post.camera.y - min(highlight_mean(), HIGHLIGHT_MOST);
            target_stops -= post.dusk.z * max(target_stops - held, 0.0);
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

// Lottes's curve on each channel: linear light in, linear display light out, 0 to 1.
fn lottes(colour: vec3<f32>) -> vec3<f32> {
    let a = LOTTES_A;
    let ad = LOTTES_A * LOTTES_D;
    let max_a = pow(LOTTES_MAX, a);
    let max_ad = pow(LOTTES_MAX, ad);
    let mid_a = pow(LOTTES_MID_IN, a);
    let mid_ad = pow(LOTTES_MID_IN, ad);
    let denom = (max_ad - mid_ad) * LOTTES_MID_OUT;
    let b = (max_a * LOTTES_MID_OUT - mid_a) / denom;
    let c = (max_ad * mid_a - max_a * mid_ad * LOTTES_MID_OUT) / denom;
    let x = max(colour, vec3<f32>(1e-10));
    return clamp(pow(x, vec3<f32>(a)) / (pow(x, vec3<f32>(ad)) * b + c), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Hue (0 to 1), saturation and value.
fn rgb_to_hsv(c: vec3<f32>) -> vec3<f32> {
    let p = select(vec4<f32>(c.b, c.g, -1.0, 2.0 / 3.0), vec4<f32>(c.g, c.b, 0.0, -1.0 / 3.0), c.g >= c.b);
    let q = select(vec4<f32>(p.x, p.y, p.w, c.r), vec4<f32>(c.r, p.y, p.z, p.x), c.r >= p.x);
    let d = q.x - min(q.w, q.y);
    let e = 1e-6;
    return vec3<f32>(abs(q.z + (q.w - q.y) / (6.0 * d + e)), d / (q.x + e), q.x);
}

fn hsv_to_rgb(c: vec3<f32>) -> vec3<f32> {
    let p = abs(fract(c.x + vec3<f32>(1.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0);
    let sv = clamp(c.yz, vec2<f32>(0.0), vec2<f32>(1.0));
    return sv.y * mix(vec3<f32>(1.0), clamp(p - 1.0, vec3<f32>(0.0), vec3<f32>(1.0)), sv.x);
}

// 1 at the hue `centre`, falling smoothly to 0 at `half_width` degrees from it.
fn hue_pulse(hue: f32, centre: f32, half_width: f32) -> f32 {
    let wrapped = fract((hue - centre + 180.0) / 360.0) * 360.0 - 180.0;
    let d = abs(wrapped) / half_width;
    return select(1.0 - d * d * (3.0 - 2.0 * d), 0.0, d > 1.0);
}

// A gain that leaves black, white and the middle where they are and bends the rest.
fn photon_gain(x: f32, k: f32) -> f32 {
    return select(1.0 - 0.5 * pow(max(2.0 * (1.0 - x), 0.0), k), 0.5 * pow(max(2.0 * x, 0.0), k), x < 0.5);
}

// The night Grade's ground (#490): dim things go toward a silver-blue of their own luminance, as
// eyes see by a Moon; lit things keep their colour. `moonlit` (0 with no Moon) makes it bluer, and
// reach brighter ground. The CPU twin is `post::night_mute`.
fn night_mute(colour: vec3<f32>, weight: f32, moonlit: f32) -> vec3<f32> {
    let y = dot(colour, vec3<f32>(0.2126, 0.7152, 0.0722));
    let dim = mix(NIGHT_DIM, MOONLIT_DIM, saturate(moonlit));
    let k = weight * (1.0 - smoothstep(dim.x, dim.y, y));
    return mix(colour, y * mix(NIGHT_COOL, MOONLIT_COOL, moonlit), k);
}

// The Grade, in square-root space: the Golden hour's slope, the teal of skies and water, the gain,
// and the shadow lift where daylight and air reach, more of it at night so that what the Moon does
// not light is dark but not black. Linear display light in and out.
fn grade(colour: vec3<f32>, golden: f32, muted: f32, moonlit: f32) -> vec3<f32> {
    var rgb = sqrt(clamp(colour, vec3<f32>(0.0), vec3<f32>(1.0)));
    rgb = min(rgb * mix(vec3<f32>(1.0), GOLDEN_SLOPE, golden), vec3<f32>(1.0));
    var hsv = rgb_to_hsv(rgb);
    if hsv.y >= 1e-2 && hsv.z >= 1e-2 {
        hsv.y *= 1.0 + TEAL * hue_pulse(hsv.x * 360.0, TEAL_HUE, TEAL_HUE_HALF_WIDTH);
    }
    rgb = hsv_to_rgb(hsv);
    rgb = vec3<f32>(photon_gain(rgb.r, GAIN), photon_gain(rgb.g, GAIN), photon_gain(rgb.b, GAIN));
    // The night's part is silver-blue as the night's dim things are, and nothing by day.
    let night = post.light.y + muted * (sqrt(mix(NIGHT_COOL, MOONLIT_COOL, moonlit)) - vec3<f32>(1.0));
    let lift = LIFT + NIGHT_LIFT * night;
    rgb += lift * post.sigmas.w * daylight_weight() * pow(max(1.0 - rgb, vec3<f32>(0.0)), vec3<f32>(4.0));
    // `moonlit` is none for the sky's gaps and for a lamp's pool, so their bright tones keep theirs.
    let brightest = max(rgb.r, max(rgb.g, rgb.b));
    let dark = saturate(post.dusk.w) * (1.0 - smoothstep(CANOPY_LIFT_DARK.x, CANOPY_LIFT_DARK.y, brightest));
    let shade = canopy_share() * max(saturate(moonlit), dark);
    rgb *= 1.0 + CANOPY_MOON_LIFT * shade * pow(max(1.0 - rgb, vec3<f32>(0.0)), vec3<f32>(4.0));
    return clamp(rgb * rgb, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn vignette(uv: vec2<f32>) -> f32 {
    let x = 16.0 * (uv.x * uv.y - uv.x) * (uv.x * uv.y - uv.y);
    return pow(max(x, 0.0), VIGNETTE);
}

// Linear colour to the image's sRGB-encoded values with the true curve, clamped to 0..1 (the same
// as `encode` in common.wgsl, which the kernels use; this file is a module of its own).
fn encode_srgb(linear: vec3<f32>) -> vec3<f32> {
    let c = clamp(linear, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, 12.92 * c, c <= vec3<f32>(0.0031308));
}

@compute @workgroup_size(8, 8)
fn tone(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= post.sizes.x || id.y >= post.sizes.y {
        return;
    }
    let texel = textureLoad(source, vec2<i32>(id.xy), 0);
    let c = texel.rgb;
    // A debug view's colours are what the view means: not exposed, not bloomed, not toned.
    if post.stages.w != 0u {
        textureStore(shown, id.xy, vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0));
        return;
    }
    var colour = c;
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(post.sizes.xy);
    if post.stages.z != 0u {
        colour = mix(colour, textureSampleLevel(bloom_in, bloom_sampler, uv, 0.0).rgb, post.params.x);
    }
    // The bloom is linear and is stored as the image is, so the two are unscaled together.
    colour = light_of(colour);
    if post.stages.y != 0u {
        colour *= exposure_state[1];
    }
    if post.stages.x != 0u {
        // The Golden hour is the daylight's: a cave has none of it.
        let golden = post.light.w * daylight_weight();
        // The night Grade is the sky's too: a cave has none of it.
        // The Moon's own tint is the land's: alpha is how much of it the pixel takes (shade.wgsl),
        // none for the sky, so the stars stay as they are, and none in a warm lamp's pool.
        let moonlit = post.dusk.w * saturate(texel.a);
        let muted = min(post.light.x * (1.0 + MOONLIT_MUTE * saturate(moonlit)), post.light.y);
        colour = night_mute(colour, muted * daylight_weight(), moonlit);
        colour *= mix(vec3<f32>(1.0), GOLDEN_BALANCE, golden);
        colour = grade(lottes(colour), golden, muted, moonlit) * vignette(uv);
    }
    textureStore(shown, id.xy, vec4<f32>(encode_srgb(colour), 1.0));
}
