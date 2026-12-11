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

// How much of the open sea's waves the entry has, 0 to 1 (`WaterEntry::calm`).
fn water_calm(word: u32) -> f32 {
    return f32((word >> 16u) & 255u) / 255.0;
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

// The surface's animated normal at the level-0 Voxel `voxel`, `offset` into it (0 to 1 along each
// axis), for the entry `word` (what a water face reads: `water_read`), the surface's `up` (unit), the
// water `time`, the wind in the Planet's frame (m/s), the tier's `layers` and `dist_m` metres from the
// camera. The still surface is `up`; the waves and the river's flow tilt it.
fn water_normal_at(
    voxel: vec3<i32>, offset: vec3<f32>, up: vec3<f32>, word: u32, time: f32,
    wind: vec3<f32>, layers: u32, dist_m: f32,
) -> vec3<f32> {
    let a = water_axis(up);
    let b = (a + 1u) % 3u;
    let c = (a + 2u) % 3u;
    let p = water_tile_point(voxel, offset, a);
    let wind2 = vec2<f32>(wind[b], wind[c]);
    var slope = water_wave_slope(p, time, wind2, layers, dist_m, water_calm(word));
    slope += water_flow_slope(p, time, water_flow(word, up, a), dist_m);
    var tilt = vec3<f32>(0.0);
    tilt[b] = -slope.x;
    tilt[c] = -slope.y;
    tilt -= up * dot(tilt, up);
    return normalize(up + tilt);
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
