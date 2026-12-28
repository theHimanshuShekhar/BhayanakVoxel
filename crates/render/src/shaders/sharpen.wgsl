// Sharpening of the upscaled image (#489): the robust contrast-adaptive sharpening of FSR 1
// (RCAS), after the upscaler and in its timed pass. It reads the history the upscaler has just
// written and writes the presented image over it, so what is sharpened is never carried into the
// next frame, and the Reference view is never sharpened (blit.wgsl mixes it in afterwards).
//
// Each pixel is pushed away from its four neighbours' mean, by no more than leaves it within 0 to 1
// of the neighbours' range, and by less where it stands out from them by itself, which is noise.

@group(0) @binding(0) var resolved: texture_2d<f32>;
@group(0) @binding(1) var image: texture_storage_2d<rgba8unorm, write>;
// x: the strength, 0 (none) to 1 (RCAS's strongest). The rest is unused.
@group(0) @binding(2) var<uniform> sharpening: vec4<f32>;

// The most a neighbour may weigh against the pixel, negatively: beyond it the four neighbours
// cancel the pixel.
const LOBE_LIMIT = 0.25 - 1.0 / 16.0;

fn load(at: vec2<i32>, size: vec2<i32>) -> vec3<f32> {
    return textureLoad(resolved, clamp(at, vec2<i32>(0), size - 1), 0).rgb;
}

fn brightness(c: vec3<f32>) -> f32 {
    return c.g + 0.5 * (c.r + c.b);
}

@compute @workgroup_size(8, 8)
fn sharpen_pass(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(textureDimensions(image));
    let pixel = vec2<i32>(id.xy);
    if pixel.x >= size.x || pixel.y >= size.y {
        return;
    }
    let up = load(pixel + vec2<i32>(0, -1), size);
    let left = load(pixel + vec2<i32>(-1, 0), size);
    let own = load(pixel, size);
    let right = load(pixel + vec2<i32>(1, 0), size);
    let down = load(pixel + vec2<i32>(0, 1), size);

    let low = min(min(up, left), min(right, down));
    let high = max(max(up, left), max(right, down));
    // How negative the neighbours' weight may be before a channel leaves 0 or 1.
    let to_black = min(low, own) / max(4.0 * high, vec3<f32>(1e-4));
    let to_white = (1.0 - max(high, own)) / min(4.0 * low - 4.0, vec3<f32>(-1e-4));
    let room = max(-to_black, to_white);
    var lobe = max(-LOBE_LIMIT, min(max(room.r, max(room.g, room.b)), 0.0)) * sharpening.x;

    let u = brightness(up);
    let l = brightness(left);
    let o = brightness(own);
    let r = brightness(right);
    let d = brightness(down);
    let range = max(max(max(u, l), max(r, d)), o) - min(min(min(u, l), min(r, d)), o);
    let spike = clamp(abs(0.25 * (u + l + r + d) - o) / max(range, 1e-4), 0.0, 1.0);
    lobe *= 1.0 - 0.5 * spike;

    let colour = (lobe * (up + left + right + down) + own) / (4.0 * lobe + 1.0);
    textureStore(image, pixel, vec4<f32>(clamp(colour, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0));
}
