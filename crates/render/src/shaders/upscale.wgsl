// The temporal upscaler (TAAU): one output pixel per invocation, built from the frame traced at
// the internal resolution and from the history of the output.
//
// Each frame is traced with its sample of every pixel at a different point of it (the jitter).
// For an output pixel this pass
//   - weighs the traced samples around it by their distance from the pixel's centre, which
//     reconstructs the pixel from whichever of them fall near it this frame;
//   - finds where the pixel was in the last frame by reprojecting the point it shows (known from
//     the G-buffer's hit distance) with the previous camera, and reads the history there;
//   - clamps the history to the range of colours of the traced samples around the pixel, so
//     that what no longer belongs there (a Voxel uncovered, a shadow that moved) is not carried
//     on; when the camera moves it also tests the history depth's 5x5 footprint around the
//     reprojected pixel (a range test for grazing slopes and a plane test per texel, choosing a
//     matching texel where the footprint crosses a silhouette), shortens and tightens the
//     history by the camera's motion at the nearest depth in that footprint, and resets the
//     history on a teleport; and
//   - blends the two, the history's share growing with the frames it has been through.
// A still camera therefore keeps adding samples from new points of each pixel, which is what
// makes the image sharp; a moving one gets the history of where its pixels were, or the current
// samples only where there is none.
//
// Colours are the sRGB-encoded values of the traced image, in the history as well. The history
// keeps, in its alpha, the number of frames each pixel has been through.

struct Camera {
    cell: vec4<i32>,
    origin: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    forward: vec4<f32>,
    // Tangent of half the vertical field of view, then three unused.
    params: vec4<f32>,
}

struct Upscale {
    camera: Camera,
    // The camera of the frame before, whose image the history is.
    previous: Camera,
    // How far `camera` is from `previous`, in Voxels, then one unused.
    shift: vec4<f32>,
    // Where in its pixel the traced sample is, (0, 0) to (1, 1), then two unused.
    jitter: vec4<f32>,
    // Where in its pixel the previous frame's traced sample was, for reconstructing the history
    // pixel's hit point, then two unused.
    previous_jitter: vec4<f32>,
    // 1 if there is a history (0 on the first frame), the debug view, 1 for the frames after an
    // Edit (the light is settling), then 1 if the camera moved since the last frame (0 for a
    // still camera, whose history is not geometry-tested).
    params: vec4<u32>,
}

@group(0) @binding(0) var<uniform> upscale: Upscale;
// The traced image (sRGB-encoded) and the G-buffer, of which this reads the hit distance (the
// first word, an f32's bits; see primary.wgsl), at the internal resolution.
@group(0) @binding(1) var colour: texture_2d<f32>;
@group(0) @binding(2) var gbuffer: texture_2d<u32>;
// The history of the last frame, read, and of this one, written; at the output resolution.
@group(0) @binding(3) var history: texture_2d<f32>;
@group(0) @binding(4) var history_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(5) var image: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(6) var history_sampler: sampler;
// The forward distance of each history pixel's surface from its camera, in Voxels, or 0 for sky:
// what tells the history of a surface from the history of something in front of it.
@group(0) @binding(7) var history_depth: texture_2d<f32>;
@group(0) @binding(8) var history_depth_out: texture_storage_2d<r32float, write>;

// Frames after which a pixel's history has the share it keeps: the current frame is then 1/16 of
// the pixel. Keep this in step with the colour scale of the history length view.
const MAX_HISTORY = 16.0;
// ... and in the frames after an Edit (`upscale.params.z`): the new light would otherwise take a
// sixteenth of a pixel a frame, and the noise of a short history is for half a second only.
const SETTLING_HISTORY = 4.0;
// 1 / (2 sigma^2) of the Gaussian that weighs traced samples by their distance, in traced pixels,
// from the centre of the output pixel.
const SHARPNESS = 8.0;
// How far (in encoded colour) the clamp may move the history before the pixel's history is
// thrown away: it was of something else.
const CLAMP_REJECT = 0.1;
// How far beyond the range of the traced samples (a share of the range's width, each side) the
// history is allowed: a pixel of noisy samples (GI) has a range that the mean of its light is
// often outside of, and a hard clamp to it takes the light away.
const CLAMP_SLACK = 1.5;
// The clamp's slack once the camera moves fast: with the history short and geometry checked,
// the wider still view's slack would only let an old colour that is within it trail behind.
const FAST_CLAMP_SLACK = 0.25;
// Keep in step with DebugView in debug_view.rs.
const VIEW_HISTORY_LENGTH = 5u;
// How far, in output pixels a frame, the camera's motion at a pixel may be before its history is
// shortened, and the history length it is shortened to: a fast pan, turn or pass by a close
// object drops the history weight so near geometry does not trail. A slow pan (about a pixel a
// frame) keeps the still view's history exactly.
const FAST_MOTION_PX = 2.0;
const FAST_HISTORY = 4.0;
// How far the current surface's depth may be outside the range of the history depths around the
// reprojected pixel, in Voxels: three quarters of a Voxel, then a share of the distance. On a
// grazing surface the neighbouring depths differ by far more than this; the range test accepts
// any current depth between the history's nearest and farthest texel, so slope is never a reason
// to drop the history, while a nearer object's history is far outside the background's range.
const DEPTH_TOLERANCE = 0.75;
const DEPTH_TOLERANCE_RELATIVE = 0.02;
// A camera that only turns less than this many output pixels a frame keeps the original path:
// below it the history is the anti-aliasing of a slow pan (and the approved panning golden), while
// a camera that translates is always geometry-tested, even at a slow walk, because a close object
// moves many pixels while the background behind it moves under one.
const ROTATION_GATE_PX = 1.0;
// How far a history texel's own surface point may be from the current surface's plane, in
// Voxels, for the colour read to keep its tap: three quarters of a Voxel plus the pixel's
// footprint there (a coarse Voxel step can be one footprint). Taps off the plane are left out of
// the colour read, so a silhouette does not carry the near object's colour over the background.
const PLANE_TOLERANCE = 0.75;
const PLANE_FOOTPRINT = 0.75;

// sRGB's transfer function and its inverse, on values in 0 to 1.
fn to_linear(encoded: vec3<f32>) -> vec3<f32> {
    let c = clamp(encoded, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn to_encoded(linear: vec3<f32>) -> vec3<f32> {
    let c = clamp(linear, vec3<f32>(0.0), vec3<f32>(1.0));
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, 12.92 * c, c <= vec3<f32>(0.0031308));
}

fn load_colour(p: vec2<i32>, size: vec2<i32>) -> vec3<f32> {
    return textureLoad(colour, clamp(p, vec2<i32>(0), size - 1), 0).rgb;
}

// The history at `position` (in output pixels, a texel's centre being at +0.5), by Catmull-Rom
// interpolation: a bilinear read would soften the image a little more every frame it moves. The
// sixteen texels that it weighs are read with five bilinear taps instead (the middle four texels
// in one, and one for each of the four texels' neighbours along an axis), leaving out the four
// corners, whose weights are small. A position at a texel's centre reads that texel alone.
fn read_history(position: vec2<f32>, size: vec2<i32>) -> vec3<f32> {
    let texel = vec2<f32>(size);
    let centre = floor(position - 0.5) + 0.5;
    let f = position - centre;
    let f2 = f * f;
    let f3 = f2 * f;
    let w0 = f2 - 0.5 * (f3 + f);
    let w1 = 1.5 * f3 - 2.5 * f2 + 1.0;
    let w3 = 0.5 * (f3 - f2);
    let w2 = 1.0 - w0 - w1 - w3;
    // The middle two texels as one bilinear tap, at the point that splits them as w1 : w2.
    let w12 = w1 + w2;
    let near = (centre + w2 / w12) / texel;
    let before = (centre - 1.0) / texel;
    let after = (centre + 2.0) / texel;
    var sum = vec3<f32>(0.0);
    sum += textureSampleLevel(history, history_sampler, vec2<f32>(near.x, before.y), 0.0).rgb * (w12.x * w0.y);
    sum += textureSampleLevel(history, history_sampler, vec2<f32>(before.x, near.y), 0.0).rgb * (w0.x * w12.y);
    sum += textureSampleLevel(history, history_sampler, near, 0.0).rgb * (w12.x * w12.y);
    sum += textureSampleLevel(history, history_sampler, vec2<f32>(after.x, near.y), 0.0).rgb * (w3.x * w12.y);
    sum += textureSampleLevel(history, history_sampler, vec2<f32>(near.x, after.y), 0.0).rgb * (w12.x * w3.y);
    let total = w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y;
    return sum / total;
}

// The colour the history length view shows: dark violet for a pixel with a frame, to yellow at
// MAX_HISTORY. (The same ramp as the sample count view.)
fn length_colour(frames: f32) -> vec3<f32> {
    let scale = clamp((frames - 1.0) / (MAX_HISTORY - 1.0), 0.0, 1.0);
    return mix(vec3<f32>(0.10, 0.0, 0.30), vec3<f32>(1.0, 0.90, 0.20), scale);
}

// The face's normal from the face code `primary.wgsl` stores in the G-buffer.
fn face_normal(code: u32) -> vec3<f32> {
    var n = vec3<f32>(0.0);
    if code != 0u {
        let axis = (code - 1u) / 2u;
        n[axis] = select(-1.0, 1.0, ((code - 1u) % 2u) == 1u);
    }
    return n;
}

// The unnormalised ray (its forward component is 1) through the sample that output pixel `q`
// traced in the previous frame: output pixel q's nearest internal sample, placed with the
// previous jitter. A point on it with forward depth z is the ray times z, so the stored forward
// depth reconstructs the exact hit point with no square root or divide.
fn previous_sample_ray(q: vec2<i32>, in_size: vec2<i32>, out_size: vec2<i32>, previous: Camera, previous_jitter: vec2<f32>) -> vec3<f32> {
    let centre = (vec2<f32>(q) + 0.5) * vec2<f32>(in_size) / vec2<f32>(out_size);
    let nearest = floor(centre - previous_jitter + 0.5);
    let ndc = (nearest + previous_jitter) / vec2<f32>(in_size) * 2.0 - 1.0;
    let aspect = f32(out_size.x) / f32(out_size.y);
    let tan_half = previous.params.x;
    return previous.forward.xyz + previous.right.xyz * (ndc.x * aspect * tan_half) - previous.up.xyz * (ndc.y * tan_half);
}

// The camera's rotation between the frames, in radians.
fn camera_rotation() -> f32 {
    let df = acos(clamp(dot(upscale.camera.forward.xyz, upscale.previous.forward.xyz), -1.0, 1.0));
    let du = acos(clamp(dot(upscale.camera.up.xyz, upscale.previous.up.xyz), -1.0, 1.0));
    let dr = acos(clamp(dot(upscale.camera.right.xyz, upscale.previous.right.xyz), -1.0, 1.0));
    return max(df, max(du, dr));
}

@compute @workgroup_size(8, 8)
fn upscale_pass(@builtin(global_invocation_id) id: vec3<u32>) {
    let out_size = vec2<i32>(textureDimensions(image));
    if i32(id.x) >= out_size.x || i32(id.y) >= out_size.y {
        return;
    }
    let in_size = vec2<i32>(textureDimensions(colour));
    let pixel = vec2<i32>(id.xy);
    // The centre of the output pixel, in traced pixels; the traced sample of pixel j is at
    // j + jitter. The nearest of them is the middle of the 3x3 that is looked at.
    let centre = (vec2<f32>(pixel) + 0.5) * vec2<f32>(in_size) / vec2<f32>(out_size);
    let jitter = upscale.jitter.xy;
    let nearest = vec2<i32>(floor(centre - jitter + 0.5));
    // The ray through this output pixel's centre, for reprojecting the history.
    let ndc = (vec2<f32>(pixel) + 0.5) / vec2<f32>(out_size) * 2.0 - 1.0;
    let aspect = f32(out_size.x) / f32(out_size.y);
    let tan_half = upscale.camera.params.x;
    let dir = normalize(upscale.camera.forward.xyz
        + upscale.camera.right.xyz * (ndc.x * aspect * tan_half)
        - upscale.camera.up.xyz * (ndc.y * tan_half));
    let g = textureLoad(gbuffer, clamp(nearest, vec2<i32>(0), in_size - 1), 0);
    let nearest_t = bitcast<f32>(g.x);
    let nearest_normal = face_normal(g.y >> 24u);
    // The exact hit point of that nearest traced sample, whose forward depth is stored as this
    // pixel's surface depth. The traced sample is along its own jittered ray, not the output
    // pixel's centre ray; the two differ by up to a traced pixel, which on a close slanted surface
    // is several Voxels of depth.
    let sample_ndc = (vec2<f32>(nearest) + jitter) / vec2<f32>(in_size) * 2.0 - 1.0;
    let sample_dir = normalize(upscale.camera.forward.xyz
        + upscale.camera.right.xyz * (sample_ndc.x * aspect * tan_half)
        - upscale.camera.up.xyz * (sample_ndc.y * tan_half));
    let point = sample_dir * nearest_t;
    let current_depth = select(0.0, dot(point, upscale.camera.forward.xyz), nearest_t >= 0.0);
    textureStore(history_depth_out, pixel, vec4<f32>(current_depth, 0.0, 0.0, 0.0));

    var low = vec3<f32>(1e9);
    var high = vec3<f32>(-1e9);
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let p = nearest + vec2<i32>(dx, dy);
            let c = load_colour(p, in_size);
            low = min(low, c);
            high = max(high, c);
            let d = vec2<f32>(p) + jitter - centre;
            let w = exp(-dot(d, d) * SHARPNESS);
            sum += to_linear(c) * w;
            total += w;
        }
    }

    var shown: vec3<f32>;
    var frames = 1.0;
    if upscale.params.x == 0u {
        // The first frame is plain primary visibility: the sample nearest to the pixel.
        shown = load_colour(nearest, in_size);
    } else {
        shown = to_encoded(sum / total);
        // Where this pixel's point was in the last frame. The point is the hit of the nearest
        // sample's distance along the ray through this pixel's centre; a miss is infinitely far,
        // so only the camera's turn moves it.
        var from_previous = dir;
        if nearest_t >= 0.0 {
            from_previous = dir * nearest_t + upscale.shift.xyz;
        }
        let z = dot(from_previous, upscale.previous.forward.xyz);
        let previous_tan_half = upscale.previous.params.x;
        let projected = vec2<f32>(
            dot(from_previous, upscale.previous.right.xyz) / (z * aspect * previous_tan_half),
            -dot(from_previous, upscale.previous.up.xyz) / (z * previous_tan_half),
        );
        let at = (projected * 0.5 + 0.5) * vec2<f32>(out_size);
        if z > 1e-4 && all(at >= vec2<f32>(0.0)) && all(at < vec2<f32>(out_size)) {
            let moved = upscale.params.w != 0u;
            let rotation_px = camera_rotation() * f32(out_size.y) / (2.0 * previous_tan_half);
            let geometry_active = moved
                && (length(upscale.shift.xyz) > 1e-4 || rotation_px > ROTATION_GATE_PX);
            if !geometry_active {
                // A still camera, or one only turning slowly, keeps the history of its subpixel
                // jittered samples: the original path, unchanged, so still views and the approved
                // panning golden cannot move.
                let past = read_history(at, out_size);
                let slack = CLAMP_SLACK * (high - low);
                let kept = clamp(past, low - slack, high + slack);
                if distance(kept, past) <= CLAMP_REJECT {
                    let longest = select(MAX_HISTORY, SETTLING_HISTORY, upscale.params.z != 0u);
                    frames = min(textureLoad(history, vec2<i32>(at), 0).a + 1.0, longest);
                    shown = to_encoded(mix(to_linear(kept), to_linear(shown), clamp(total, 0.0, 1.0) / frames));
                }
            } else {
                // The history's 4x4 colour footprint around `at` (Catmull-Rom's taps): its
                // depths, range and plane match to the current surface.
                let surface = nearest_t >= 0.0;
                let base = vec2<i32>(floor(at));
                let plane_bias = dot(nearest_normal, point + upscale.shift.xyz);
                let z_sample = select(0.0, dot(point + upscale.shift.xyz, upscale.previous.forward.xyz), surface);
                let footprint_prev = abs(z_sample) * 2.0 * previous_tan_half / f32(out_size.y);
                let plane_tol = PLANE_TOLERANCE + PLANE_FOOTPRINT * footprint_prev;
                let depth_tol = DEPTH_TOLERANCE + DEPTH_TOLERANCE_RELATIVE * abs(z_sample);
                var min_depth = 1.0e30;
                var max_depth = -1.0e30;
                var saw_sky = false;
                var all_match = true;
                var any_match = false;
                var best_q = vec2<i32>(0);
                var best_d2 = 1.0e30;
                for (var oy = -2; oy <= 2; oy++) {
                    for (var ox = -2; ox <= 2; ox++) {
                        let q = clamp(base + vec2<i32>(ox, oy), vec2<i32>(0), out_size - vec2<i32>(1));
                        let depth = textureLoad(history_depth, q, 0).x;
                        if depth > 0.0 {
                            min_depth = min(min_depth, depth);
                            max_depth = max(max_depth, depth);
                        } else {
                            saw_sky = true;
                        }
                        let ray = previous_sample_ray(q, in_size, out_size, upscale.previous, upscale.previous_jitter.xy);
                        let plane_off = abs(dot(nearest_normal, ray) * depth - plane_bias);
                        let matches = select(depth <= 0.0, depth > 0.0 && plane_off <= plane_tol, surface);
                        if !matches {
                            all_match = false;
                        } else {
                            any_match = true;
                            let dc = vec2<f32>(q) + 0.5 - at;
                            let d2 = dot(dc, dc);
                            if d2 < best_d2 {
                                best_d2 = d2;
                                best_q = q;
                            }
                        }
                    }
                }
                // The depth gate: the current surface's depth must lie in the range of the
                // history depths around `at` (plus a small tolerance). A close occluder's history
                // is far outside the background's range, while a grazing surface's large depth
                // gradient is accepted because the current pixel lies between its neighbours.
                let range_slack = depth_tol;
                let in_range = select(
                    saw_sky,
                    min_depth <= max_depth
                        && z_sample >= min_depth - range_slack
                        && z_sample <= max_depth + range_slack,
                    surface,
                );
                if in_range && any_match {
                    // The motion that decides the history's length and clamp: the camera's turn,
                    // plus its translation at the nearest surface in the history footprint, so a
                    // background pixel next to a fast close object takes the short history too.
                    let near_depth = select(1.0, max(min_depth, 1.0), min_depth < 1.0e29);
                    let focal = f32(out_size.y) / (2.0 * previous_tan_half);
                    let motion_px = rotation_px + length(upscale.shift.xyz) / near_depth * focal;
                    let speed = clamp((motion_px - FAST_MOTION_PX) / 8.0, 0.0, 1.0);
                    var past = vec3<f32>(0.0);
                    var past_frames = 0.0;
                    if all_match {
                        past = read_history(at, out_size);
                        past_frames = textureLoad(history, clamp(vec2<i32>(at), vec2<i32>(0), out_size - vec2<i32>(1)), 0).a;
                    } else {
                        past = textureLoad(history, best_q, 0).rgb;
                        past_frames = textureLoad(history, best_q, 0).a;
                    }
                    let slack = mix(CLAMP_SLACK, FAST_CLAMP_SLACK, speed) * (high - low);
                    let kept = clamp(past, low - slack, high + slack);
                    let speed_cap = mix(MAX_HISTORY, FAST_HISTORY, speed);
                    if distance(kept, past) <= CLAMP_REJECT {
                        let longest = min(select(MAX_HISTORY, SETTLING_HISTORY, upscale.params.z != 0u), speed_cap);
                        frames = min(past_frames + 1.0, longest);
                        shown = to_encoded(mix(to_linear(kept), to_linear(shown), clamp(total, 0.0, 1.0) / frames));
                    }
                }
            }
        }
    }

    textureStore(history_out, pixel, vec4<f32>(shown, frames));
    if upscale.params.y == VIEW_HISTORY_LENGTH {
        shown = length_colour(frames);
    }
    textureStore(image, pixel, vec4<f32>(shown, 1.0));
}
