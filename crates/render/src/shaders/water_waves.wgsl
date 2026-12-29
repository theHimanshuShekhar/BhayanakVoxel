// The water's animated normal, as a pure function (#368, docs/water.md "How the water moves", ADR 0014):
// no binding, no Planet, no frame uniform, so a test can run it alone (`water_tests.rs`). water.wgsl
// has the hit-level code that reads the frame and the scene and calls these; both views include
// both files, so Primary and the Reference take the water's normal and Fresnel term from the one
// function.
//
// Coordinates. A hit's level-0 Voxel modulo the tile (WATER_TILE_VOXELS, a power of two, so a mask),
// plus the offset inside the Voxel, in metres: never the f32 position, which has a spacing of about
// half a Voxel at 320 km. The tile's two axes are the two that are not the axis along which the
// surface's up is longest (the entry's frame: `a`, then `b = (a + 1) % 3` and `c = (a + 2) % 3`).
//
// Time. The CPU wraps the shown clock to WATER_PERIOD (4096 s) in f64 before it is an f32
// (tracer.rs). Every layer has a whole number of cycles in that period and a whole number of cycles
// across the tile, so at the wrap and at the tile's edge it is back at the phase it left. The wind
// only weights the layers' amplitudes: no phase ever depends on it, so a change of wind fades layers
// in and out and nothing jumps.

const WATER_TAU = 6.283185307;
const WATER_VOXELS_PER_M = 20.0;
// A power of two of Voxels: 51.2 m. Keep in step with `WAVE_TILE_M` (water.rs).
const WATER_TILE_VOXELS = 1024;
const WATER_TILE_M = 51.2;
// Keep in step with `WATER_PERIOD` (tracer.rs).
const WATER_PERIOD = 4096.0;
// Wind speed (m/s) at which every layer is fully there.
const WATER_WIND_FULL = 16.0;
// Where two axes of the surface's up are nearly as long (the Planet's 12 arcs where the frame's axis
// switches), the normal is the mix of the two frames': across a band of this much of the up's
// components' difference, from half and half at the switch to one frame alone.
const WATER_FRAME_BLEND = 0.15;

// The bank (`WAVE_BANK` in water.rs holds the same numbers, and a test reads them from here): each
// layer's whole cycles across the tile along the frame's b and c, and its cycles in the period.
const WAVE_LAYERS = 8u;
const WAVE_CYCLES = array<vec2<f32>, 8>(vec2<f32>(2.0, 1.0), vec2<f32>(5.0, 4.0), vec2<f32>(-1.0, 3.0), vec2<f32>(8.0, -13.0), vec2<f32>(4.0, -2.0), vec2<f32>(-7.0, 5.0), vec2<f32>(11.0, 3.0), vec2<f32>(-17.0, 12.0));
const WAVE_PER_PERIOD = array<f32, 8>(642.0, 1086.0, 763.0, 1677.0, 908.0, 1259.0, 1449.0, 1958.0);
// The slope (rise over run) of each layer at full wind on the open sea, and the wind (0 to 1) at which
// the layer is half there: the long steep layers need a stronger wind, the short ripples are there in a breeze.
const WAVE_SLOPE = array<f32, 8>(0.10, 0.07, 0.09, 0.04, 0.08, 0.05, 0.04, 0.03);
const WAVE_NEED = array<f32, 8>(0.45, 0.20, 0.35, 0.00, 0.28, 0.12, 0.05, 0.00);

// The river's detail: a fixed set of whole-cycle ripples with fixed phases, a tileable pattern that
// is made by arithmetic and not stored. Scrolled along the flow in two phases (below).
const DETAIL_COUNT = 6u;
const DETAIL_CYCLES = array<vec2<f32>, 6>(vec2<f32>(23.0, 5.0), vec2<f32>(-9.0, 31.0), vec2<f32>(41.0, -17.0), vec2<f32>(13.0, -47.0), vec2<f32>(-37.0, -29.0), vec2<f32>(55.0, 22.0));
const DETAIL_PHASE = array<f32, 6>(0.13, 0.71, 0.42, 0.94, 0.28, 0.57);
// The slope each ripple has at full speed.
const DETAIL_SLOPE = 0.055;
// The flow map's cycle, in seconds: it divides the period (4096 / 1024), so the wrap is not seen.
const FLOW_CYCLE = 4.0;
// The river speed (m/s) at which its ripple is at full strength.
const FLOW_FULL = 1.5;

// The wind's weight: 0.03 with no wind (nearly still, but not a mirror) up to 1.
fn water_wind_master(speed: f32) -> f32 {
    let s = clamp(speed / WATER_WIND_FULL, 0.0, 1.0);
    return 0.03 + 0.97 * s * s * (3.0 - 2.0 * s);
}

// The axis along which `up` is longest, ties to the first (`WaterEntry::axis_of`).
fn water_axis(up: vec3<f32>) -> u32 {
    let m = abs(up);
    if m.x >= m.y && m.x >= m.z {
        return 0u;
    }
    return select(2u, 1u, m.y >= m.z);
}

// The frames across a switch of the axis: the longest axis of `up` (`a`), the second longest (`a2`),
// and how much the first counts, 0.5 at the switch (where the two are the same length) up to 1.
struct WaterFrames {
    a: u32,
    a2: u32,
    weight: f32,
}

fn water_frames(up: vec3<f32>) -> WaterFrames {
    let a = water_axis(up);
    let m = abs(up);
    let b = (a + 1u) % 3u;
    let c = (a + 2u) % 3u;
    let a2 = select(c, b, m[b] >= m[c]);
    let gap = m[a] - m[a2];
    return WaterFrames(a, a2, 0.5 + 0.5 * smoothstep(0.0, WATER_FRAME_BLEND, gap));
}

// How much of the open sea's waves the entry has, 0 to 1 (`WaterEntry::calm`).
fn water_calm(word: u32) -> f32 {
    return f32((word >> 16u) & 255u) / 255.0;
}

// How big the waves are, 0 to 1: the wind's weight times the entry's share of the open sea's waves.
fn water_wave_size(speed: f32, calm: f32) -> f32 {
    return water_wind_master(speed) * calm;
}

// What the foam's reach is multiplied by at the tile point `p` and `time`, for waves of `size`: narrow
// where the sea is flat (0.7) and wider as it grows (up to 1.2), and swelling and receding with a slow
// swash (6.4 s: 640 whole cycles in the period) whose swing grows with the size, out of step along
// the shore so that the whole line does not breathe at once.
fn water_foam_scale(size: f32, p: vec2<f32>, time: f32) -> f32 {
    let r = fract(p / WATER_TILE_M);
    let swash = sin(WATER_TAU * (fract(640.0 * time / WATER_PERIOD) + dot(vec2<f32>(3.0, -2.0), r)));
    return 0.7 + 0.5 * size + 0.3 * size * swash;
}

// The wind that the waves in the frame of axis `a` see, in m/s along b and c: the wind on the
// surface's plane (its component along `up` takes no part), at its own speed whichever frame's two
// axes it is read in, along the plane's direction as these axes show it.
fn water_frame_wind(wind: vec3<f32>, up: vec3<f32>, a: u32) -> vec2<f32> {
    let tangent = wind - up * dot(wind, up);
    let across = vec2<f32>(tangent[(a + 1u) % 3u], tangent[(a + 2u) % 3u]);
    let len = length(across);
    if len < 1e-5 {
        return vec2<f32>(0.0);
    }
    return across / len * length(tangent);
}

// The entry's flow as a velocity in m/s, in the plane of the frame of axis `a` that the caller works
// in: components along `a + 1` and `a + 2`. The entry's own frame (its axis is in its flags) says how
// its two bytes are read; the velocity is tangent to the Planet at the brick (`v . up = 0`), so the
// component along the entry's axis follows (`WaterEntry::velocity`).
fn water_flow(word: u32, up: vec3<f32>, a: u32) -> vec2<f32> {
    let entry_axis = min((word >> 26u) & 3u, 2u);
    let eb = (entry_axis + 1u) % 3u;
    let ec = (entry_axis + 2u) % 3u;
    let fx = f32(bitcast<i32>(word << 24u) >> 24u) / 16.0;
    let fy = f32(bitcast<i32>(word << 16u) >> 24u) / 16.0;
    var v = vec3<f32>(0.0);
    v[eb] = fx;
    v[ec] = fy;
    let along = up[entry_axis];
    if abs(along) > 0.05 {
        v[entry_axis] = -(fx * up[eb] + fy * up[ec]) / along;
    }
    return vec2<f32>(v[(a + 1u) % 3u], v[(a + 2u) % 3u]);
}

// The point of the tile that `voxel` and `offset` (0 to 1, inside the Voxel) are, in metres, along the
// frame's b and c for the axis `a`.
fn water_tile_point(voxel: vec3<i32>, offset: vec3<f32>, a: u32) -> vec2<f32> {
    let b = (a + 1u) % 3u;
    let c = (a + 2u) % 3u;
    let whole = vec2<i32>(voxel[b] & (WATER_TILE_VOXELS - 1), voxel[c] & (WATER_TILE_VOXELS - 1));
    return (vec2<f32>(whole) + vec2<f32>(offset[b], offset[c])) / WATER_VOXELS_PER_M;
}

// The waves' slope (rise over run along b and c) at the tile point `p`, at `time`, for the wind
// `wind2` (m/s along b and c), the first `layers` of the bank, `dist_m` metres from the camera and
// `calm` of the open sea's roughness. Each layer is `slope * cos(2 pi (k . p / tile - n t / P))`
// along its direction, weighted by the wind's strength (a smooth need of its own), by how near its
// direction is to the wind's (the downwind layers are the most there, the cross ones a third) and
// faded out where its wavelength would be under about two pixels (100 to 250 wavelengths away).
fn water_wave_slope(p: vec2<f32>, time: f32, wind2: vec2<f32>, layers: u32, dist_m: f32, calm: f32) -> vec2<f32> {
    let speed = length(wind2);
    let s = clamp(speed / WATER_WIND_FULL, 0.0, 1.0);
    let master = water_wind_master(speed);
    let along = wind2 / max(speed, 1e-3) * min(speed / 2.0, 1.0);
    let t_cycles = time / WATER_PERIOD;
    let r = p / WATER_TILE_M;
    var slope = vec2<f32>(0.0);
    for (var i = 0u; i < min(layers, WAVE_LAYERS); i++) {
        let n = WAVE_CYCLES[i];
        let len = length(n);
        let dir = n / len;
        let wavelength = WATER_TILE_M / len;
        let fade = 1.0 - smoothstep(100.0 * wavelength, 250.0 * wavelength, dist_m);
        let on = smoothstep(WAVE_NEED[i] - 0.15, WAVE_NEED[i] + 0.35, s);
        let toward = 0.35 + 0.65 * max(dot(dir, along), 0.0);
        let phase = fract(dot(n, r)) - fract(WAVE_PER_PERIOD[i] * t_cycles);
        slope += dir * (WAVE_SLOPE[i] * master * on * toward * fade * cos(WATER_TAU * phase));
    }
    return slope * calm;
}

// The Moon's glitter (#621): the water's own ripples (the detail's six, and the same six a third as
// long) running as waves, whose tilts break the Moon's path into moving flecks. The slope of each.
const GLITTER_SLOPE = 0.026;

// Their slope along b and c at the tile point `p` and `time`, and in z the mean square slope along one
// axis of the ripples left out: a pixel that covers `footprint` metres of the surface sees a ripple of
// under two of those only as its share of the spread, so none flickers and the path's light is kept.
// Each runs as deep water's waves do, a whole number of cycles in the period.
fn water_glitter_slope(p: vec2<f32>, time: f32, footprint: f32) -> vec3<f32> {
    let r = fract(p / WATER_TILE_M);
    let t_cycles = time / WATER_PERIOD;
    var out = vec3<f32>(0.0);
    for (var j = 0u; j < 2u * DETAIL_COUNT; j++) {
        let k = j % DETAIL_COUNT;
        let n = DETAIL_CYCLES[k] * select(1.0, 3.0, j >= DETAIL_COUNT);
        let len = length(n);
        let wavelength = WATER_TILE_M / len;
        let seen = 1.0 - smoothstep(0.25 * wavelength, 0.5 * wavelength, footprint);
        // sqrt(9.81 / (2 pi wavelength)) Hz, in whole cycles of the period.
        let cycles = floor(WATER_PERIOD * sqrt(1.5613 / wavelength));
        let phase = fract(dot(n, r) + DETAIL_PHASE[k] - fract(cycles * t_cycles));
        let slope = (n / len) * (GLITTER_SLOPE * seen * cos(WATER_TAU * phase));
        out += vec3<f32>(slope, GLITTER_SLOPE * GLITTER_SLOPE * (1.0 - seen * seen) / 4.0);
    }
    return out;
}

// The sum of the river's ripples at the tile point `q` (any real: the pattern repeats across the
// tile): its slope along b and c.
fn water_detail_slope(q: vec2<f32>) -> vec2<f32> {
    let r = fract(q / WATER_TILE_M);
    var slope = vec2<f32>(0.0);
    for (var j = 0u; j < DETAIL_COUNT; j++) {
        let n = DETAIL_CYCLES[j];
        slope += (n / length(n)) * (DETAIL_SLOPE * cos(WATER_TAU * (dot(n, r) + DETAIL_PHASE[j])));
    }
    return slope;
}

// The river's ripple, flow-mapped: two copies of the detail, a half cycle apart, each pushed
// downstream by `flow` (m/s) for the time since its cycle began, blended by a triangle weight that is
// 0 as a copy starts over, so it never stretches and its jump is never seen. The cycle's phase also
// varies over the tile (a slow wave of whole cycles) so that the whole river does not pulse at once.
fn water_flow_slope(p: vec2<f32>, time: f32, flow: vec2<f32>, dist_m: f32) -> vec2<f32> {
    let speed = length(flow);
    if speed < 1e-3 {
        return vec2<f32>(0.0);
    }
    let r = p / WATER_TILE_M;
    let spread = 0.25 * sin(WATER_TAU * (r.x + r.y));
    let phase0 = fract(time / FLOW_CYCLE + spread);
    let phase1 = fract(phase0 + 0.5);
    let w0 = 1.0 - abs(2.0 * phase0 - 1.0);
    let w1 = 1.0 - w0;
    let a = water_detail_slope(p - flow * (phase0 * FLOW_CYCLE));
    let b = water_detail_slope(p - flow * (phase1 * FLOW_CYCLE));
    // The ripple is a metre long: it is gone where it would be under two pixels (100 to 250 m).
    let fade = 1.0 - smoothstep(100.0, 250.0, dist_m);
    return (a * w0 + b * w1) * (clamp(speed / FLOW_FULL, 0.0, 1.0) * fade);
}

// The tilt of the surface (a vector in its plane) in the frame of axis `a`, from the waves and the flow.
fn water_frame_tilt(
    voxel: vec3<i32>, offset: vec3<f32>, up: vec3<f32>, word: u32, time: f32,
    wind: vec3<f32>, layers: u32, dist_m: f32, a: u32,
) -> vec3<f32> {
    let b = (a + 1u) % 3u;
    let c = (a + 2u) % 3u;
    let p = water_tile_point(voxel, offset, a);
    var slope = water_wave_slope(p, time, water_frame_wind(wind, up, a), layers, dist_m, water_calm(word));
    slope += water_flow_slope(p, time, water_flow(word, up, a), dist_m);
    var tilt = vec3<f32>(0.0);
    tilt[b] = -slope.x;
    tilt[c] = -slope.y;
    return tilt - up * dot(tilt, up);
}

// The surface's animated normal at the level-0 Voxel `voxel`, `offset` into it (0 to 1 along each
// axis), for the entry `word` (what a water face reads: `water_read`), the surface's `up` (unit), the
// water `time`, the wind in the Planet's frame (m/s), the tier's `layers` and `dist_m` metres from the
// camera. The still surface is `up`; the waves and the river's flow tilt it. Where the frame's axis
// switches the tilt is the mix of the two frames' (`water_frames`), so there is no seam on the Planet.
fn water_normal_at(
    voxel: vec3<i32>, offset: vec3<f32>, up: vec3<f32>, word: u32, time: f32,
    wind: vec3<f32>, layers: u32, dist_m: f32,
) -> vec3<f32> {
    let frames = water_frames(up);
    var tilt = water_frame_tilt(voxel, offset, up, word, time, wind, layers, dist_m, frames.a);
    if frames.weight < 1.0 {
        let other = water_frame_tilt(voxel, offset, up, word, time, wind, layers, dist_m, frames.a2);
        tilt = mix(other, tilt, frames.weight);
    }
    return normalize(up + tilt);
}

// The glitter's tilt (a vector in the surface's plane) at the hit, mixed across a switch of the frame's
// axis as the waves' is, and in w its left-out spread (`water_glitter_slope`).
fn water_glitter_tilt(voxel: vec3<i32>, offset: vec3<f32>, up: vec3<f32>, time: f32, footprint: f32) -> vec4<f32> {
    let frames = water_frames(up);
    var tilt = water_glitter_frame(voxel, offset, up, time, footprint, frames.a);
    if frames.weight < 1.0 {
        tilt = mix(water_glitter_frame(voxel, offset, up, time, footprint, frames.a2), tilt, frames.weight);
    }
    return tilt;
}

fn water_glitter_frame(voxel: vec3<i32>, offset: vec3<f32>, up: vec3<f32>, time: f32, footprint: f32, a: u32) -> vec4<f32> {
    let slope = water_glitter_slope(water_tile_point(voxel, offset, a), time, footprint);
    var tilt = vec3<f32>(0.0);
    tilt[(a + 1u) % 3u] = -slope.x;
    tilt[(a + 2u) % 3u] = -slope.y;
    return vec4<f32>(tilt - up * dot(tilt, up), slope.z);
}

// The share of the light that a surface of index of refraction `ior` mirrors, for a ray along `view`
// (unit, towards the surface) onto the normal `n`: Schlick's approximation of Fresnel's.
fn water_fresnel(view: vec3<f32>, n: vec3<f32>, ior: f32) -> f32 {
    let f0 = (ior - 1.0) / (ior + 1.0);
    let r0 = f0 * f0;
    let facing = clamp(dot(-view, n), 0.0, 1.0);
    let k = 1.0 - facing;
    let k2 = k * k;
    return r0 + (1.0 - r0) * k2 * k2 * k;
}

// A value between 0 and 1 that varies over the tile and in time, for the foam's broken line: the mean
// of four ripples that drift along their own directions at a few cycles a second.
fn water_foam_noise(p: vec2<f32>, time: f32) -> f32 {
    let r = fract(p / WATER_TILE_M);
    let t_cycles = time / WATER_PERIOD;
    var sum = 0.0;
    for (var j = 0u; j < 4u; j++) {
        let drift = fract(f32(384u * (j + 1u)) * t_cycles);
        sum += sin(WATER_TAU * (dot(DETAIL_CYCLES[j], r) + DETAIL_PHASE[j] + drift));
    }
    return 0.5 + 0.125 * sum;
}

// The falls' look (#370, docs/water.md "Falls"), pure: steep water in a fall brick carries the
// falling water's streaks. Its detail is stretched along the fall (many cycles across it, few along
// its height) and scrolls downward with the water time (whole cycles in the period, and in the tile,
// so the wrap and the tile's edge show no seam). The streak is whiter and brighter than flat water.
// Flat water in a fall brick is the fall's foot: it carries foam broken up by noise drifting with the
// water time. Steep and flat are the *surface's* (the smooth normal against the Planet's up), not the
// Voxel face's: on a sphere the grid's faces lie at any angle to the up. Water that is not in a fall
// brick is unchanged.
// The least the streak whitens a falling face: the dark bands between the streaks are still white
// water, not the dark river under it.
const WATER_FALL_BASE = 0.65;
// Falling water is steep water: all of the streak from a surface this far from level (the cosine
// against the up, about 26 degrees), none above the second (about 14). A chute is white, not only a
// sheer curtain.
const WATER_FALL_STEEP = 0.90;
const WATER_FALL_LEVEL = 0.97;
const WATER_FALL_WHITE = 0.72;
const WATER_FALL_TILT = 0.004;
const WATER_FALL_FOOT = 0.55;
const WATER_FALL_FOOT_END_M = 30.0;
const WATER_FALL_FOOT_FADE_M = 6.0;
// How far the foot foam's noise is warped, in metres.
const WATER_FALL_FOOT_WARP_M = 1.2;

struct WaterFall {
    // 1 on the steep water of a fall brick (its curtain), 0 on flat water or an underside.
    face: f32,
    // The streak's strength, 0 to 1 (0 where there is no falling face).
    streak: f32,
    // Foam at the foot of a fall, 0 to 1.
    foam: f32,
    // The scrolling, stretched detail's tilt of the face's normal, in the Planet's frame.
    tilt: vec3<f32>,
}

// The fall's look at the level-0 Voxel `voxel`, `offset` into it, with the surface's `up` (unit), the
// surface's smooth `normal` (unit), the entry `word`, the water `time` and the distance `dist_m` from
// the camera. Both views take their streaks from this one function through `water_surface`.
fn water_fall_streak(
    voxel: vec3<i32>, offset: vec3<f32>, up: vec3<f32>, normal: vec3<f32>, word: u32,
    time: f32, dist_m: f32,
) -> WaterFall {
    var out: WaterFall;
    out.face = 0.0;
    out.streak = 0.0;
    out.foam = 0.0;
    out.tilt = vec3<f32>(0.0);
    let flags = (word >> 24u) & 255u;
    if (flags & WATER_ENTRY_FALL) == 0u {
        return out;
    }
    let a = water_axis(up);
    let vox = voxel & vec3<i32>(WATER_TILE_VOXELS - 1);
    let local = (vec3<f32>(vox) + offset) / WATER_VOXELS_PER_M;
    let tiles = local / WATER_TILE_M;
    let vertical = dot(normal, up);
    // The falling water: steep water, a chute's as well as a sheer curtain's. Not an underside.
    let side = (1.0 - smoothstep(0.08, 0.35, -vertical))
        * (1.0 - smoothstep(WATER_FALL_STEEP, WATER_FALL_LEVEL, vertical));
    // The water's top at the foot of a fall: the flatter surface.
    let top = smoothstep(0.8, 0.95, vertical);
    let height_sign = select(1.0, -1.0, up[a] < 0.0);
    let height = tiles[a] * height_sign;
    // Across the fall: the level line along the surface, taken on the grid axis nearest to it that
    // is not the up's, so that the pattern wraps with the tile.
    let level_line = cross(up, normal);
    let b = (a + 1u) % 3u;
    let c = (a + 2u) % 3u;
    let across_axis = select(c, b, abs(level_line[b]) > abs(level_line[c]));
    let across_sign = select(1.0, -1.0, level_line[across_axis] < 0.0);
    let across = tiles[across_axis] * across_sign;
    let t = time / WATER_PERIOD;
    // Three stretched bands; every band's vertical cycles over the tile divided by its cycles over
    // the period gives the same downward speed (6.4 m/s, 512 tiles in the period at 2 cycles a
    // tile), so the whole pattern scrolls downward without shearing.
    let p1 = fract(height * 2.0 + across * 19.0 + t * 1024.0);
    let p2 = fract(height * 3.0 - across * 31.0 + t * 1536.0 + 0.37);
    let p3 = fract(height * 5.0 + across * 47.0 + t * 2560.0 + 0.71);
    let s1 = sin(WATER_TAU * p1);
    let s2 = sin(WATER_TAU * p2);
    let s3 = sin(WATER_TAU * p3);
    // The bands fade to their mean where they would be finer than a pixel: a far fall is evenly
    // white, not hatched.
    let fade = 1.0 - smoothstep(100.0, 250.0, dist_m);
    let band = clamp(0.5 + 0.5 * (0.55 * s1 + 0.30 * s2 + 0.15 * s3) * fade, 0.0, 1.0);
    out.face = side;
    out.streak = side * (WATER_FALL_BASE + (1.0 - WATER_FALL_BASE) * band);
    if side > 0.0 {
        // The detail's slope: steep across the face (19, 31 and 47 cycles a tile) and gentle along
        // the fall (2, 3 and 5), the face stretched along the fall; faded out where the detail would
        // be finer than a pixel.
        let c1 = cos(WATER_TAU * p1);
        let c2 = cos(WATER_TAU * p2);
        let c3 = cos(WATER_TAU * p3);
        let slope_across = WATER_TAU * (0.55 * 19.0 * c1 - 0.30 * 31.0 * c2 + 0.15 * 47.0 * c3);
        let slope_along = WATER_TAU * (0.55 * 2.0 * c1 + 0.30 * 3.0 * c2 + 0.15 * 5.0 * c3);
        var across_dir = vec3<f32>(0.0);
        across_dir[across_axis] = across_sign;
        across_dir = across_dir - normal * dot(across_dir, normal);
        let along_dir = up - normal * dot(up, normal);
        out.tilt = (across_dir * (-slope_across * WATER_FALL_TILT) + along_dir * (-slope_along * WATER_FALL_TILT))
            * (side * fade);
    }
    if top > 0.0 {
        let at = fract(vec2<f32>(tiles[b], tiles[c])) * WATER_TILE_M;
        // The foot is a broad patch of water, not a line: the shore's noise over it reads as a
        // regular lattice, so it is warped by itself and mixed with a finer copy (whole multiples,
        // so the tile still wraps) into broken, churned patches.
        let warp = vec2<f32>(
            water_foam_noise(2.0 * at.yx + vec2<f32>(3.1, 9.7), time),
            water_foam_noise(2.0 * at + vec2<f32>(31.9, 1.3), time),
        );
        let bent = at + (warp - 0.5) * WATER_FALL_FOOT_WARP_M;
        let noise = 0.45 * water_foam_noise(bent, time)
            + 0.55 * water_foam_noise(3.0 * bent.yx + vec2<f32>(17.3, 5.1), time);
        let line = smoothstep(0.45, 0.80, noise);
        let near = 1.0 - smoothstep(WATER_FALL_FOOT_END_M - WATER_FALL_FOOT_FADE_M, WATER_FALL_FOOT_END_M, dist_m);
        out.foam = top * WATER_FALL_FOOT * line * near;
    }
    return out;
}

// The kinds of water body whose look leans from the base (variant D) toward the chosen
// secondaries (#386, docs/water.md "The look reference board"): still water is the base D; the
// sea and rivers lean toward A, lakes and falls toward C. Both views call `water_look` from the
// one shared water module, so they agree.
const WATER_BODY_STILL: u32 = 0u;
const WATER_BODY_SEA: u32 = 1u;
const WATER_BODY_LAKE: u32 = 2u;
const WATER_BODY_RIVER: u32 = 3u;
const WATER_BODY_FALL: u32 = 4u;
// The flags of a water entry in the top byte of its word (`WaterEntry::FALL`, `::RIVER` in
// brick-store/src/water.rs).
const WATER_ENTRY_FALL: u32 = 1u;
const WATER_ENTRY_RIVER: u32 = 2u;
// The words of `trace.wgsl`: a face with no entry (`NO_WATER`), and the sea word `water_read`
// gives it (`SEA_WATER`), and its base band in metres.
const WATER_NO_ENTRY: u32 = 0xffffffffu;
const WATER_SEA_WORD: u32 = 0x00ff0000u;
const WATER_SEA_BAND_M = 1.0;

// The sea band at a hit of `level`: one metre, widened by one Voxel of that level, because a far
// sea's coarse staircase face can stand up to a Voxel over the smooth sea (#386).
fn water_sea_band_m(level: u32) -> f32 {
    return WATER_SEA_BAND_M + f32(1u << min(level, 24u)) / WATER_VOXELS_PER_M;
}

// Which body's look a water face has (#386): its entry's flags say whether it is a fall, a river
// or a lake; a face with no entry is the sea within the sea band (one metre, widened by the hit's
// Voxel at its level) and still water otherwise. The look's lean is chosen from this.
fn water_kind_of(entry: u32, word: u32, metres_over_sea: f32, level: u32) -> u32 {
    if entry == WATER_NO_ENTRY {
        return select(
            WATER_BODY_STILL,
            WATER_BODY_SEA,
            word == WATER_SEA_WORD || abs(metres_over_sea) <= water_sea_band_m(level),
        );
    }
    let flags = (word >> 24u) & 255u;
    if (flags & WATER_ENTRY_FALL) != 0u {
        return WATER_BODY_FALL;
    }
    if (flags & WATER_ENTRY_RIVER) != 0u {
        return WATER_BODY_RIVER;
    }
    return WATER_BODY_LAKE;
}

// The chosen look board (#374), in linear light: variant D (the base) and the secondaries A
// (rivers and sea) and C (lakes and falls). The look leans a fifth of the way from D toward the
// body's secondary (#386, calmed by #487 so that noon water is not neon), and D's shallows are calmed
// too: turquoise is the shallow edges'. D's deep is the board's #062f45. The sun's glint is at its real
// strength on every body (#487): where it is too busy, calm the small ripples, not the sun.
const WATER_LEAN: f32 = 0.2;
const WATER_D_SHALLOW = vec3<f32>(0.020289, 0.230740, 0.262251); // #27848c
const WATER_D_DEEP = vec3<f32>(0.001821, 0.028426, 0.059511); // #062f45
const WATER_D_FALLOFF_M: f32 = 3.5;
const WATER_D_FOAM: f32 = 0.5;
const WATER_D_GLINT: f32 = 1.0;
const WATER_D_TRANSPARENCY: f32 = 0.6;
const WATER_A_SHALLOW = vec3<f32>(0.048172, 0.644480, 0.552011); // #3ed2c4
const WATER_A_DEEP = vec3<f32>(0.003677, 0.114435, 0.147027); // #0c5f6b
const WATER_A_FALLOFF_M: f32 = 6.0;
const WATER_A_FOAM: f32 = 0.6;
const WATER_A_GLINT: f32 = 1.0;
const WATER_A_TRANSPARENCY: f32 = 0.8;
const WATER_C_SHALLOW = vec3<f32>(0.006995, 0.768151, 0.630757); // #14e3d0
const WATER_C_DEEP = vec3<f32>(0.0, 0.187821, 0.262251); // #00788c
const WATER_C_FALLOFF_M: f32 = 8.0;
const WATER_C_FOAM: f32 = 0.5;
const WATER_C_GLINT: f32 = 1.0;
const WATER_C_TRANSPARENCY: f32 = 0.9;

// One body's look: the tint's two ends, the see-through falloff (the board's D, kept to the
// tier's D at the walk), the foam's strength, the glint's scale and the transparency at d = 0.
struct WaterLook {
    shallow: vec3<f32>,
    deep: vec3<f32>,
    falloff_m: f32,
    foam: f32,
    glint: f32,
    transparency: f32,
}

fn water_look(kind: u32) -> WaterLook {
    var look: WaterLook;
    look.shallow = WATER_D_SHALLOW;
    look.deep = WATER_D_DEEP;
    look.falloff_m = WATER_D_FALLOFF_M;
    look.foam = WATER_D_FOAM;
    look.glint = WATER_D_GLINT;
    look.transparency = WATER_D_TRANSPARENCY;
    if kind == WATER_BODY_SEA || kind == WATER_BODY_RIVER {
        look.shallow = mix(WATER_D_SHALLOW, WATER_A_SHALLOW, WATER_LEAN);
        look.deep = mix(WATER_D_DEEP, WATER_A_DEEP, WATER_LEAN);
        look.falloff_m = mix(WATER_D_FALLOFF_M, WATER_A_FALLOFF_M, WATER_LEAN);
        look.foam = mix(WATER_D_FOAM, WATER_A_FOAM, WATER_LEAN);
        look.glint = mix(WATER_D_GLINT, WATER_A_GLINT, WATER_LEAN);
        look.transparency = mix(WATER_D_TRANSPARENCY, WATER_A_TRANSPARENCY, WATER_LEAN);
    } else if kind == WATER_BODY_LAKE || kind == WATER_BODY_FALL {
        look.shallow = mix(WATER_D_SHALLOW, WATER_C_SHALLOW, WATER_LEAN);
        look.deep = mix(WATER_D_DEEP, WATER_C_DEEP, WATER_LEAN);
        look.falloff_m = mix(WATER_D_FALLOFF_M, WATER_C_FALLOFF_M, WATER_LEAN);
        look.foam = mix(WATER_D_FOAM, WATER_C_FOAM, WATER_LEAN);
        look.glint = mix(WATER_D_GLINT, WATER_C_GLINT, WATER_LEAN);
        look.transparency = mix(WATER_D_TRANSPARENCY, WATER_C_TRANSPARENCY, WATER_LEAN);
    }
    return look;
}

// The water's see-through colour (#369, docs/water.md "See-through and colour"), pure: how clear the
// water is over `d` metres of it along a straight-on ray when the tier's depth is `depth` metres (D).
// `base` is the transparency at the surface (d = 0); it falls smoothly to nothing at D with no slope
// there (1 - smoothstep), so the bed fades into the deep colour with no step and no edge, and from D
// on the water is opaque.
fn water_transparency(base: f32, d: f32, depth: f32) -> f32 {
    let x = clamp(d / max(depth, 1e-4), 0.0, 1.0);
    return base * (1.0 - smoothstep(0.0, 1.0, x));
}

// The colour of the body of water that is `d` metres deep: the body's shallows, going to its deep
// colour `deep` at the depth (and staying there). `deep` is the hit Voxel's varied colour, so the
// per-Voxel hue and value jitter stay in the body.
fn water_tint(deep: vec3<f32>, look: WaterLook, d: f32, depth: f32) -> vec3<f32> {
    let x = clamp(d / max(depth, 1e-4), 0.0, 1.0);
    return mix(look.shallow, deep, smoothstep(0.0, 1.0, x));
}

// The albedo of the water seen straight on: the bed's `bed` where the water is clear and the body's
// tint where it is not: `T * bed + (1 - T) * tint(d)`. `d` is the distance in water before the bed
// (D, or more, where there is none: then T is 0 and the albedo is the deep colour `deep`).
fn water_see_through_blend(bed: vec3<f32>, deep: vec3<f32>, look: WaterLook, d: f32, depth: f32) -> vec3<f32> {
    let t = water_transparency(look.transparency, d, depth);
    return t * bed + (1.0 - t) * water_tint(deep, look, d, depth);
}
