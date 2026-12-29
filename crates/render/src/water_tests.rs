//! Checks of the water's animated normal (`shaders/water_waves.wgsl`, #368, `docs/water.md` "How the
//! water moves" and "Wave time and coordinates"), run on the GPU through a small kernel: the pure
//! function the hit-level code calls, with no scene. Needs a Vulkan device (lavapipe in CI).

use brick_store::WaterEntry;

use crate::water::{WAVE_BANK, WAVE_TILE_M};
use crate::{WATER_PERIOD, read_buffer, request_gpu, shaders, shared_instance};

/// One call of `water_normal_at`.
#[derive(Clone, Copy)]
struct Case {
    voxel: [i32; 3],
    offset: [f32; 3],
    up: [f32; 3],
    word: u32,
    time: f32,
    wind: [f32; 3],
    layers: u32,
    dist_m: f32,
}

impl Case {
    /// A point on the top of the Planet (up along +y) at the Voxel `(x, 0, z)`.
    fn at(x: i32, z: i32) -> Case {
        Case {
            voxel: [x, 0, z],
            offset: [0.3, 0.0, 0.6],
            up: [0.0, 1.0, 0.0],
            word: WaterEntry::SEA.pack(),
            time: 0.0,
            wind: [7.0, 0.0, 3.5],
            layers: 8,
            dist_m: 5.0,
        }
    }

    fn words(&self) -> [u32; 16] {
        let f = f32::to_bits;
        [
            self.voxel[0] as u32,
            self.voxel[1] as u32,
            self.voxel[2] as u32,
            f(self.offset[0]),
            f(self.offset[1]),
            f(self.offset[2]),
            f(self.up[0]),
            f(self.up[1]),
            f(self.up[2]),
            self.word,
            f(self.time),
            f(self.wind[0]),
            f(self.wind[1]),
            f(self.wind[2]),
            self.layers,
            f(self.dist_m),
        ]
    }
}

const KERNEL: &str = r#"
@group(0) @binding(0) var<storage, read> inp: array<u32>;
@group(0) @binding(1) var<storage, read_write> out: array<u32>;

@compute @workgroup_size(64)
fn probe(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = arrayLength(&inp) / 16u;
    if id.x >= count {
        return;
    }
    let w = id.x * 16u;
    let voxel = vec3<i32>(bitcast<i32>(inp[w]), bitcast<i32>(inp[w + 1u]), bitcast<i32>(inp[w + 2u]));
    let offset = vec3<f32>(bitcast<f32>(inp[w + 3u]), bitcast<f32>(inp[w + 4u]), bitcast<f32>(inp[w + 5u]));
    let up = vec3<f32>(bitcast<f32>(inp[w + 6u]), bitcast<f32>(inp[w + 7u]), bitcast<f32>(inp[w + 8u]));
    let wind = vec3<f32>(bitcast<f32>(inp[w + 11u]), bitcast<f32>(inp[w + 12u]), bitcast<f32>(inp[w + 13u]));
    let n = water_normal_at(voxel, offset, up, inp[w + 9u], bitcast<f32>(inp[w + 10u]), wind, inp[w + 14u], bitcast<f32>(inp[w + 15u]));
    out[id.x * 4u] = bitcast<u32>(n.x);
    out[id.x * 4u + 1u] = bitcast<u32>(n.y);
    out[id.x * 4u + 2u] = bitcast<u32>(n.z);
    out[id.x * 4u + 3u] = bitcast<u32>(water_fresnel(vec3<f32>(0.0, -0.7071, 0.7071), n, 1.33));
}

// The wind the waves see in the frame of the up's axis: out.xy, and its speed in out.z.
@compute @workgroup_size(64)
fn wind(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = arrayLength(&inp) / 16u;
    if id.x >= count {
        return;
    }
    let w = id.x * 16u;
    let up = vec3<f32>(bitcast<f32>(inp[w + 6u]), bitcast<f32>(inp[w + 7u]), bitcast<f32>(inp[w + 8u]));
    let wind = vec3<f32>(bitcast<f32>(inp[w + 11u]), bitcast<f32>(inp[w + 12u]), bitcast<f32>(inp[w + 13u]));
    let seen = water_frame_wind(wind, up, water_axis(up));
    out[id.x * 4u] = bitcast<u32>(seen.x);
    out[id.x * 4u + 1u] = bitcast<u32>(seen.y);
    out[id.x * 4u + 2u] = bitcast<u32>(length(seen));
}

// Schlick's term for a view along the case's `offset` (a direction, towards the surface) onto its `up`.
@compute @workgroup_size(64)
fn fresnel(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = arrayLength(&inp) / 16u;
    if id.x >= count {
        return;
    }
    let w = id.x * 16u;
    let view = normalize(vec3<f32>(bitcast<f32>(inp[w + 3u]), bitcast<f32>(inp[w + 4u]), bitcast<f32>(inp[w + 5u])));
    let up = vec3<f32>(bitcast<f32>(inp[w + 6u]), bitcast<f32>(inp[w + 7u]), bitcast<f32>(inp[w + 8u]));
    out[id.x * 4u] = bitcast<u32>(water_fresnel(view, up, 1.33));
}

// The see-through blend of a bed that is red (1, 0, 0) over the base D look: the case's `offset.x`
// is the distance d in metres, `offset.y` the tier's depth D; out.xyz is the albedo and out.w the
// transparency T(d). The look's own falloff caps the tier's depth as the renderer's walk does.
@compute @workgroup_size(64)
fn see_through(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = arrayLength(&inp) / 16u;
    if id.x >= count {
        return;
    }
    let w = id.x * 16u;
    let d = bitcast<f32>(inp[w + 3u]);
    let depth = min(bitcast<f32>(inp[w + 4u]), WATER_D_FALLOFF_M);
    let look = water_look(WATER_BODY_STILL);
    let deep = look.deep * bitcast<f32>(inp[w + 5u]);
    let albedo = water_see_through_blend(vec3<f32>(1.0, 0.0, 0.0), deep, look, d, depth);
    out[id.x * 4u] = bitcast<u32>(albedo.x);
    out[id.x * 4u + 1u] = bitcast<u32>(albedo.y);
    out[id.x * 4u + 2u] = bitcast<u32>(albedo.z);
    out[id.x * 4u + 3u] = bitcast<u32>(water_transparency(look.transparency, d, depth));
}

// One body look's values (#386): the case's `word` is the body kind and `layers` the selector:
// 0 gives the deep colour and the glint, 1 the shallow colour and the transparency, and 2 the
// falloff, the foam's strength, the glint and the transparency.
@compute @workgroup_size(64)
fn look(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = arrayLength(&inp) / 16u;
    if id.x >= count {
        return;
    }
    let w = id.x * 16u;
    let look = water_look(inp[w + 9u]);
    let which = inp[w + 14u];
    var v = vec4<f32>(0.0);
    if which == 0u {
        v = vec4<f32>(look.deep, look.glint);
    } else if which == 1u {
        v = vec4<f32>(look.shallow, look.transparency);
    } else {
        v = vec4<f32>(look.falloff_m, look.foam, look.glint, look.transparency);
    }
    out[id.x * 4u] = bitcast<u32>(v.x);
    out[id.x * 4u + 1u] = bitcast<u32>(v.y);
    out[id.x * 4u + 2u] = bitcast<u32>(v.z);
    out[id.x * 4u + 3u] = bitcast<u32>(v.w);
}

// The body kind of a water face (#386): `voxel.x` is its entry (`Hit.water`), `voxel.y` the word,
// `layers` the hit's level and `dist_m` its metres over the sea; out.x is the kind.
@compute @workgroup_size(64)
fn kind(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = arrayLength(&inp) / 16u;
    if id.x >= count {
        return;
    }
    let w = id.x * 16u;
    let entry = bitcast<u32>(inp[w]);
    let word = bitcast<u32>(inp[w + 1u]);
    let over = bitcast<f32>(inp[w + 15u]);
    let level = inp[w + 14u];
    out[id.x * 4u] = bitcast<u32>(f32(water_kind_of(entry, word, over, level)));
    out[id.x * 4u + 1u] = bitcast<u32>(0.0);
    out[id.x * 4u + 2u] = bitcast<u32>(0.0);
    out[id.x * 4u + 3u] = bitcast<u32>(0.0);
}

// What the foam's reach is multiplied by: out.x, for the case's wind speed, entry and time.
@compute @workgroup_size(64)
fn foam(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = arrayLength(&inp) / 16u;
    if id.x >= count {
        return;
    }
    let w = id.x * 16u;
    let voxel = vec3<i32>(bitcast<i32>(inp[w]), bitcast<i32>(inp[w + 1u]), bitcast<i32>(inp[w + 2u]));
    let offset = vec3<f32>(bitcast<f32>(inp[w + 3u]), bitcast<f32>(inp[w + 4u]), bitcast<f32>(inp[w + 5u]));
    let wind = vec3<f32>(bitcast<f32>(inp[w + 11u]), bitcast<f32>(inp[w + 12u]), bitcast<f32>(inp[w + 13u]));
    let size = water_wave_size(length(wind), water_calm(inp[w + 9u]));
    let p = water_tile_point(voxel, offset, 1u);
    out[id.x * 4u] = bitcast<u32>(water_foam_scale(size, p, bitcast<f32>(inp[w + 10u])));
}

// The fall's look (#370): voxel/offset/up/word/time from the case, the face's normal in the case's
// wind, the distance in `dist_m`. out is (face, streak, foam, 0).
@compute @workgroup_size(64)
fn fall(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = arrayLength(&inp) / 16u;
    if id.x >= count {
        return;
    }
    let w = id.x * 16u;
    let voxel = vec3<i32>(bitcast<i32>(inp[w]), bitcast<i32>(inp[w + 1u]), bitcast<i32>(inp[w + 2u]));
    let offset = vec3<f32>(bitcast<f32>(inp[w + 3u]), bitcast<f32>(inp[w + 4u]), bitcast<f32>(inp[w + 5u]));
    let up = vec3<f32>(bitcast<f32>(inp[w + 6u]), bitcast<f32>(inp[w + 7u]), bitcast<f32>(inp[w + 8u]));
    let normal = vec3<f32>(bitcast<f32>(inp[w + 11u]), bitcast<f32>(inp[w + 12u]), bitcast<f32>(inp[w + 13u]));
    let f = water_fall_streak(voxel, offset, up, normal, inp[w + 9u], bitcast<f32>(inp[w + 10u]), bitcast<f32>(inp[w + 15u]));
    out[id.x * 4u] = bitcast<u32>(f.face);
    out[id.x * 4u + 1u] = bitcast<u32>(f.streak);
    out[id.x * 4u + 2u] = bitcast<u32>(f.foam);
    out[id.x * 4u + 3u] = bitcast<u32>(0.0);
}

// The fall's detail tilt (#370): the same inputs as `fall`; out is (tilt.x, tilt.y, tilt.z,
// dot(tilt, normal)).
@compute @workgroup_size(64)
fn fall_tilt(@builtin(global_invocation_id) id: vec3<u32>) {
    let count = arrayLength(&inp) / 16u;
    if id.x >= count {
        return;
    }
    let w = id.x * 16u;
    let voxel = vec3<i32>(bitcast<i32>(inp[w]), bitcast<i32>(inp[w + 1u]), bitcast<i32>(inp[w + 2u]));
    let offset = vec3<f32>(bitcast<f32>(inp[w + 3u]), bitcast<f32>(inp[w + 4u]), bitcast<f32>(inp[w + 5u]));
    let up = vec3<f32>(bitcast<f32>(inp[w + 6u]), bitcast<f32>(inp[w + 7u]), bitcast<f32>(inp[w + 8u]));
    let normal = vec3<f32>(bitcast<f32>(inp[w + 11u]), bitcast<f32>(inp[w + 12u]), bitcast<f32>(inp[w + 13u]));
    let f = water_fall_streak(voxel, offset, up, normal, inp[w + 9u], bitcast<f32>(inp[w + 10u]), bitcast<f32>(inp[w + 15u]));
    out[id.x * 4u] = bitcast<u32>(f.tilt.x);
    out[id.x * 4u + 1u] = bitcast<u32>(f.tilt.y);
    out[id.x * 4u + 2u] = bitcast<u32>(f.tilt.z);
    out[id.x * 4u + 3u] = bitcast<u32>(dot(f.tilt, normal));
}
"#;

/// The normals of `cases`, and the Fresnel term for a view at 45 degrees onto each.
fn run(cases: &[Case]) -> Vec<([f32; 3], f32)> {
    run_entry(cases, "probe")
}

/// The four words that the kernel's entry point `entry` gives for each of `cases`.
fn run_entry(cases: &[Case], entry: &str) -> Vec<([f32; 3], f32)> {
    let (_adapter, device, queue) = request_gpu(shared_instance(), None, true).unwrap();
    let source = format!("{}\n{KERNEL}", shaders::WATER_WAVES);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("water probe"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("water probe"),
        layout: None,
        module: &module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    });
    let words: Vec<u32> = cases.iter().flat_map(|c| c.words()).collect();
    let buffer = |label, size: u64, usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let input = buffer(
        "water in",
        (words.len() * 4) as u64,
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
    );
    queue.write_buffer(&input, 0, bytemuck::cast_slice(&words));
    let size = (cases.len() * 16) as u64;
    let output = buffer(
        "water out",
        size,
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    );
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: input.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: output.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default()); // untimed: a shader unit test with its own submit
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups((cases.len() as u32).div_ceil(64), 1, 1);
    }
    let bytes = read_buffer(&device, &queue, encoder, &output, size);
    bytemuck::cast_slice::<u8, f32>(&bytes)
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| ([w[0], w[1], w[2]], w[3]))
        .collect()
}

/// The wind that the waves see (along the frame's b and c) for each case, and its speed.
fn seen_winds(cases: &[Case]) -> Vec<([f32; 2], f32)> {
    run_entry(cases, "wind")
        .into_iter()
        .map(|(w, _)| ([w[0], w[1]], w[2]))
        .collect()
}

fn normals(cases: &[Case]) -> Vec<[f32; 3]> {
    run(cases).into_iter().map(|(n, _)| n).collect()
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

/// A grid of points over a few tiles' worth of the open sea.
fn grid() -> Vec<Case> {
    (0..16)
        .flat_map(|i| (0..16).map(move |j| Case::at(i * 61 + 7, j * 67 + 3)))
        .collect()
}

/// How far the normals of `cases` are from straight up, on average (radians, about).
fn roughness(cases: &[Case]) -> f32 {
    let normals = normals(cases);
    normals
        .iter()
        .map(|n| distance(*n, [0.0, 1.0, 0.0]))
        .sum::<f32>()
        / normals.len() as f32
}

#[test]
fn the_shaders_bank_is_the_banks_in_water_rs() {
    // `WAVE_BANK` and the WGSL's tables are one set of numbers: read them from the shader's text.
    let source = shaders::WATER_WAVES;
    let list = |name: &str| -> Vec<f32> {
        let from = source.find(name).unwrap_or_else(|| panic!("no {name}"));
        let rest = &source[from..];
        let line = rest.lines().next().unwrap();
        line.split(['(', ')', ',', ';', '='])
            .filter_map(|t| t.trim().parse::<f32>().ok())
            .collect()
    };
    let cycles = list("const WAVE_CYCLES");
    let per_period = list("const WAVE_PER_PERIOD");
    assert_eq!(cycles.len(), 2 * WAVE_BANK.len());
    assert_eq!(per_period.len(), WAVE_BANK.len());
    for (i, layer) in WAVE_BANK.iter().enumerate() {
        assert_eq!(cycles[2 * i] as i32, layer.cycles[0], "layer {i}");
        assert_eq!(cycles[2 * i + 1] as i32, layer.cycles[1], "layer {i}");
        assert_eq!(per_period[i] as u32, layer.per_period, "layer {i}");
    }
    // The tile and the period are the ones the CPU wraps to.
    assert!(source.contains(&format!("const WATER_TILE_M = {WAVE_TILE_M:.1};")));
    assert!(source.contains(&format!("const WATER_PERIOD = {WATER_PERIOD:.1};")));
    assert!(source.contains("const WATER_TILE_VOXELS = 1024;"));
}

#[test]
fn the_water_at_a_held_time_is_the_same_every_time_and_is_the_same_a_tile_over() {
    let cases = grid();
    let a = normals(&cases);
    assert_eq!(a, normals(&cases));
    // The coordinates are the Voxel modulo the tile: a tile over (1024 Voxels) in either direction is
    // the same point, bit for bit, with no f32 position in it.
    let over: Vec<Case> = cases
        .iter()
        .map(|c| Case {
            voxel: [c.voxel[0] + 1024 * 3, c.voxel[1], c.voxel[2] - 1024 * 5],
            ..*c
        })
        .collect();
    assert_eq!(a, normals(&over));
}

#[test]
fn the_normal_is_a_unit_vector_near_up() {
    for n in normals(&grid()) {
        let len = n.iter().map(|c| c * c).sum::<f32>().sqrt();
        assert!((len - 1.0).abs() < 1e-4, "{n:?}");
        assert!(n[1] > 0.7, "{n:?}");
    }
}

#[test]
fn a_change_of_wind_changes_no_layers_phase_so_the_normal_is_continuous_across_it() {
    // The wind only weights the layers' amplitudes. Sweep the speed and the direction in small steps
    // at a fixed time: the normal never jumps (a phase that followed the wind would).
    let points: Vec<Case> = grid().into_iter().step_by(7).collect();
    let at = |wind: [f32; 3]| -> Vec<[f32; 3]> {
        let cases: Vec<Case> = points.iter().map(|c| Case { wind, ..*c }).collect();
        normals(&cases)
    };
    let mut worst = 0.0f32;
    let mut last = at([0.0, 0.0, 0.0]);
    for step in 1..=200 {
        let speed = step as f32 * 0.1;
        let turn = step as f32 * 0.05;
        let now = at([speed * turn.cos(), 0.0, speed * turn.sin()]);
        for (a, b) in last.iter().zip(&now) {
            worst = worst.max(distance(*a, *b));
        }
        last = now;
    }
    // A step of 0.1 m/s and 3 degrees moves a layer's weight by a few thousandths of its slope.
    assert!(worst < 0.01, "the normal moved {worst} in a step of wind");
    // And the wind does something: a gale is rougher than the breeze.
    let rough = |speed: f32| {
        roughness(
            &points
                .iter()
                .map(|c| Case {
                    wind: [speed, 0.0, 0.0],
                    ..*c
                })
                .collect::<Vec<_>>(),
        )
    };
    assert!(rough(18.0) > 1.5 * rough(6.0));
}

#[test]
fn the_wrap_at_the_period_shows_no_seam() {
    // The CPU hands the shader the time wrapped to P (`wrapped_water_time`), so a frame before the
    // wrap is at P minus a frame and the next is at 0 plus a frame. Every layer has a whole number
    // of cycles in P, so the normal at P minus a frame is as far from the normal at 0 as the one a
    // frame after it: a frame's motion only.
    let frame = 1.0 / 60.0;
    let mut worst_ratio = 0.0f32;
    let points: Vec<Case> = grid().into_iter().step_by(5).collect();
    let at = |time: f32| -> Vec<[f32; 3]> {
        let cases: Vec<Case> = points.iter().map(|c| Case { time, ..*c }).collect();
        normals(&cases)
    };
    let (before, zero, after) = (at(WATER_PERIOD as f32 - frame), at(0.0), at(frame));
    let mut moved = 0.0f32;
    for i in 0..points.len() {
        let (b, a) = (distance(before[i], zero[i]), distance(after[i], zero[i]));
        moved = moved.max(a);
        worst_ratio = worst_ratio.max((b - a).abs());
    }
    assert!(moved > 1e-4, "nothing moves in a frame ({moved})");
    // P minus a frame in f32 is rounded to a few microseconds; the two sides of 0 are the same
    // motion to well within a tenth of it.
    assert!(
        worst_ratio < 0.1 * moved + 2e-4,
        "the seam jumps {worst_ratio} against a frame's {moved}"
    );
    // And the whole period is a cycle: the normal at P (as the shader would be given it, 0) is the
    // normal at 0, and time P apart at a time that is not 0 is the same too.
    let late: Vec<Case> = points.iter().map(|c| Case { time: 1234.5, ..*c }).collect();
    let later: Vec<Case> = points
        .iter()
        .map(|c| Case {
            time: 1234.5 + WATER_PERIOD as f32,
            ..*c
        })
        .collect();
    for (a, b) in normals(&late).iter().zip(normals(&later)) {
        assert!(distance(*a, b) < 3e-3, "{a:?} {b:?}");
    }
}

#[test]
fn a_lake_is_calmer_than_the_sea_and_no_wind_is_nearly_still() {
    let rough_of = |word: u32, wind: [f32; 3]| {
        roughness(
            &grid()
                .into_iter()
                .map(|c| Case { word, wind, ..c })
                .collect::<Vec<_>>(),
        )
    };
    let breeze = [7.0, 0.0, 3.5];
    let lake = |calm: u8| WaterEntry::new([0.0, 1.0, 0.0], [0, 0], calm, 0).pack();
    let sea = rough_of(WaterEntry::SEA.pack(), breeze);
    let big_lake = rough_of(lake(150), breeze);
    let pond = rough_of(lake(8), breeze);
    assert!(pond < 0.1 * sea, "pond {pond}, sea {sea}");
    assert!(pond < big_lake && big_lake < sea, "{pond} {big_lake} {sea}");
    // Still water (no entry, away from the sea) has no waves at all.
    assert!(rough_of(WaterEntry::STILL.pack(), breeze) < 1e-6);
    // No wind: nearly still (a few thousandths of a radian against the breeze's), not a mirror.
    let calm_sea = rough_of(WaterEntry::SEA.pack(), [0.0; 3]);
    assert!(calm_sea < 0.05 * sea, "no wind {calm_sea}, breeze {sea}");
    assert!(calm_sea > 0.0);
}

#[test]
fn river_detail_moves_along_its_entrys_flow() {
    // A river brick with a flow of 2 m/s along the frame's b axis (x, for up along y) and the wind
    // off: the ripple's pattern at a time a little later is the pattern at the point upstream.
    let flow = [32, 0];
    let word = WaterEntry::new([0.0, 1.0, 0.0], flow, 8, WaterEntry::RIVER).pack();
    let base = Case {
        word,
        wind: [0.0; 3],
        ..Case::at(400, 400)
    };
    // The frame for up along y is a = 1, b = 2 (z), c = 0 (x): the flow's two bytes are along z and x.
    // So a flow of [32, 0] is 2 m/s along +z: 40 Voxels in a second.
    let dt = 0.2f32;
    let shift_voxels = 40.0 * dt; // 8 Voxels along z
    let sample = |dz: f32, time: f32| -> Vec<[f32; 3]> {
        let cases: Vec<Case> = (0..64)
            .map(|i| {
                let whole = (dz + base.offset[2]).floor();
                Case {
                    voxel: [
                        base.voxel[0] + 5 * (i % 8),
                        0,
                        base.voxel[2] + 7 * (i / 8) + whole as i32,
                    ],
                    offset: [0.3, 0.0, dz + base.offset[2] - whole],
                    time,
                    ..base
                }
            })
            .collect();
        normals(&cases)
    };
    let (t0, t1) = (50.3, 50.3 + dt);
    let now = sample(0.0, t1);
    let upstream = sample(-shift_voxels, t0);
    let downstream = sample(shift_voxels, t0);
    let unmoved = sample(0.0, t0);
    let err = |a: &[[f32; 3]], b: &[[f32; 3]]| -> f32 {
        a.iter().zip(b).map(|(x, y)| distance(*x, *y)).sum::<f32>() / a.len() as f32
    };
    let (with_flow, against, still) = (
        err(&now, &upstream),
        err(&now, &downstream),
        err(&now, &unmoved),
    );
    assert!(still > 1e-3, "the ripple moves ({still})");
    assert!(
        with_flow < 0.35 * against && with_flow < 0.35 * still,
        "with the flow {with_flow}, against it {against}, unmoved {still}"
    );
}

#[test]
fn the_floors_layers_are_fewer_than_the_ceilings_and_the_nearer_the_more_detail() {
    let at = |layers: u32, dist_m: f32| {
        roughness(
            &grid()
                .into_iter()
                .map(|c| Case {
                    layers,
                    dist_m,
                    ..c
                })
                .collect::<Vec<_>>(),
        )
    };
    // More layers, more slope; the short layers are gone at a few hundred metres and the long
    // ones at kilometres (the fade is of the wavelength, 100 to 250 of it), all of them by 6 km.
    assert!(at(8, 5.0) > at(4, 5.0));
    assert!(at(8, 5.0) > 0.0 && at(0, 5.0) == 0.0);
    assert!(at(8, 2000.0) < 0.8 * at(8, 5.0));
    assert!(at(8, 8000.0) < 1e-4);
}

#[test]
fn the_fresnel_term_is_schlicks_for_water() {
    // Schlick's r0 + (1 - r0) (1 - cos)^5 with r0 = ((1.33 - 1) / 2.33)^2 = 0.02006, at the angles
    // of incidence 0, 45, 60 and 80 degrees from the normal, as worked out by hand, and a ray
    // grazing the surface mirrors nearly everything.
    let at = |degrees: f32| -> f32 {
        let a = degrees.to_radians();
        // The view runs towards the surface (down along -y), tilted by `a` from the normal.
        let case = Case {
            offset: [a.sin(), -a.cos(), 0.0],
            ..Case::at(0, 0)
        };
        run_entry(&[case], "fresnel")[0].0[0]
    };
    for (degrees, want) in [
        (0.0, 0.02006),
        (45.0, 0.02217),
        (60.0, 0.05068),
        (80.0, 0.39766),
    ] {
        let got = at(degrees);
        assert!(
            (got - want).abs() < 1e-3,
            "{degrees} degrees: {got}, want {want}"
        );
    }
    assert!(at(89.5) > 0.9);
    // Looking from under the surface or along it is no more than 1.
    assert!(at(90.0) <= 1.0);
}

/// The unit vector along `v`.
fn unit(v: [f32; 3]) -> [f32; 3] {
    let len = v.iter().map(|c| c * c).sum::<f32>().sqrt();
    [v[0] / len, v[1] / len, v[2] / len]
}

#[test]
fn the_waves_see_the_wind_on_the_surfaces_plane_at_its_own_speed_in_every_frame() {
    // A breeze (7 m/s along +x and a little along z) on the Planet's up at different places: the
    // waves' wind is the part of it that is along the surface, whichever axis the frame is on. (The
    // frame's b and c alone gave 3.5 m/s on one and 7.8 on another.)
    let wind = [7.0f32, 1.0, 3.5];
    for up in [
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        unit([0.6, 0.8, 0.0]),
        unit([0.3, 0.9, 0.6]),
        unit([-0.5, 0.2, -0.9]),
        unit([0.7, 0.7, 0.2]),
    ] {
        let case = Case {
            up,
            wind,
            ..Case::at(10, 10)
        };
        let dot = (0..3).map(|i| wind[i] * up[i]).sum::<f32>();
        let tangent: Vec<f32> = (0..3).map(|i| wind[i] - up[i] * dot).collect();
        let want = tangent.iter().map(|c| c * c).sum::<f32>().sqrt();
        let (_, speed) = seen_winds(&[case])[0];
        assert!(
            (speed - want).abs() < 1e-3 * want.max(1.0),
            "up {up:?}: the waves see {speed} m/s, the wind along the surface is {want}"
        );
    }
}

#[test]
fn the_normal_has_no_seam_where_the_frames_axis_switches() {
    // Along an arc of the Planet from y-longest to x-longest, at one Voxel and one time: the up turns
    // by a hair either side of the switch (|x| = |y|) and the normal must not jump, where each frame
    // alone has a different pattern. The three switches the sea's arcs have: x/y, y/z and z/x, and
    // one off the plane of an axis pair.
    let points: Vec<Case> = grid().into_iter().step_by(5).collect();
    let arcs: [fn(f32) -> [f32; 3]; 4] = [
        |t| [t.sin(), t.cos(), 0.0],
        |t| [0.0, t.cos(), t.sin()],
        |t| [t.cos(), 0.0, t.sin()],
        |t| unit([t.sin(), t.cos(), 0.4]),
    ];
    // Each switch is where the two angles are equal: pi / 4.
    let at = std::f32::consts::FRAC_PI_4;
    for (n, arc) in arcs.iter().enumerate() {
        let normals_at = |t: f32| -> Vec<[f32; 3]> {
            let cases: Vec<Case> = points
                .iter()
                .map(|c| Case {
                    up: arc(t),
                    wind: [7.0, 2.0, 3.5],
                    ..*c
                })
                .collect();
            normals(&cases)
        };
        let (before, after) = (normals_at(at - 2e-4), normals_at(at + 2e-4));
        let worst = before
            .iter()
            .zip(&after)
            .map(|(a, b)| distance(*a, *b))
            .fold(0.0f32, f32::max);
        // The turn itself moves the normal by 4e-4; the waves' slope is of the order of 0.1.
        assert!(
            worst < 0.01,
            "arc {n}: the normal jumps by {worst} at the switch"
        );
    }
}

#[test]
fn the_foam_widens_with_the_waves_and_swells_and_recedes_with_the_time() {
    let at = |wind: f32, calm: u8, time: f32| -> Vec<f32> {
        let word = WaterEntry::new([0.0, 1.0, 0.0], [0, 0], calm, 0).pack();
        let cases: Vec<Case> = (0..32)
            .map(|i| Case {
                word,
                time,
                wind: [wind, 0.0, 0.0],
                ..Case::at(i * 37, i * 91)
            })
            .collect();
        run_entry(&cases, "foam")
            .into_iter()
            .map(|(f, _)| f[0])
            .collect()
    };
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    // Over the swash's cycle (6.4 s), the span of the mean across the shore and of one point.
    let times: Vec<f32> = (0..16).map(|k| 0.4 * k as f32).collect();
    let span_in_time = |wind: f32, calm: u8| -> f32 {
        let one: Vec<f32> = times.iter().map(|t| at(wind, calm, *t)[3]).collect();
        one.iter().cloned().fold(f32::MIN, f32::max) - one.iter().cloned().fold(f32::MAX, f32::min)
    };
    let (flat, breeze, gale) = (at(0.0, 255, 1.0), at(7.0, 255, 1.0), at(18.0, 255, 1.0));
    assert!(mean(&flat) < mean(&breeze) && mean(&breeze) < mean(&gale));
    // A lake with no waves is narrower than the sea in the same wind.
    assert!(mean(&at(7.0, 0, 1.0)) < mean(&breeze));
    // It swells and recedes with the size of the waves: much in a gale, hardly when flat.
    assert!(span_in_time(18.0, 255) > 0.2, "{}", span_in_time(18.0, 255));
    assert!(span_in_time(18.0, 255) > 4.0 * span_in_time(0.0, 255));
    assert!(span_in_time(0.0, 0) < 1e-6);
}

#[test]
fn the_shaders_water_numbers_are_the_rust_ones() {
    // The id of the water Material and the Voxels to the metre are written in the WGSL (it has no
    // access to the crates): a number changed on one side only is a sea that is not water, or waves
    // of the wrong size.
    let water = include_str!("shaders/water.wgsl");
    let waves = shaders::WATER_WAVES;
    assert!(
        water.contains(&format!(
            "const WATER_MATERIAL = {}u;",
            brick_store::WATER_MATERIAL.0
        )),
        "water.wgsl's WATER_MATERIAL is not brick_store's"
    );
    assert!(
        include_str!("shaders/sky_probe.wgsl").contains(&format!(
            "const PROBE_WATER = {}u;",
            brick_store::WATER_MATERIAL.0
        )),
        "sky_probe.wgsl's PROBE_WATER is not brick_store's"
    );
    assert!(
        waves.contains(&format!(
            "const WATER_VOXELS_PER_M = {:.1};",
            brick_store::VOXELS_PER_METRE
        )),
        "water_waves.wgsl's WATER_VOXELS_PER_M is not brick_store's"
    );
    // And the Material of that id is the one named water in the table the renderer is given.
    let table = materials::MaterialTable::built_in();
    assert_eq!(
        table.by_name("water").unwrap().id,
        brick_store::WATER_MATERIAL.0
    );
    // The tile is a whole number of Voxels of that many to the metre.
    let tile_voxels = 1024.0;
    assert!((WAVE_TILE_M * brick_store::VOXELS_PER_METRE - tile_voxels).abs() < 1e-6);
    // The water entry's flag bits in the shared shader are `WaterEntry`'s.
    assert!(waves.contains(&format!(
        "const WATER_ENTRY_FALL: u32 = {}u;",
        WaterEntry::FALL
    )));
    assert!(waves.contains(&format!(
        "const WATER_ENTRY_RIVER: u32 = {}u;",
        WaterEntry::RIVER
    )));
    // The sea word and band in the pure shader are trace.wgsl's, so `water_read` and `water_kind_of`
    // agree on a face with no entry.
    let trace = include_str!("shaders/trace.wgsl");
    assert!(trace.contains("const SEA_BAND_M = 1.0;"));
    assert!(waves.contains("const WATER_SEA_BAND_M = 1.0;"));
    assert!(trace.contains("const NO_WATER = 0xffffffffu;"));
    assert!(waves.contains("const WATER_NO_ENTRY: u32 = 0xffffffffu;"));
    assert!(trace.contains("const SEA_WATER = 0x00ff0000u;"));
    assert!(waves.contains("const WATER_SEA_WORD: u32 = 0x00ff0000u;"));
}

/// The see-through blend (`water_see_through_blend`) of a red bed over the base D look, at `d`
/// metres of water with the tier's `depth`: the albedo and T(d).
fn see_through(d: f32, depth: f32) -> ([f32; 3], f32) {
    see_through_scaled(d, depth, 1.0)
}

/// The see-through blend for a hit whose varied deep colour is `look.deep * scale`.
fn see_through_scaled(d: f32, depth: f32, scale: f32) -> ([f32; 3], f32) {
    let case = Case {
        offset: [d, depth, scale],
        ..Case::at(0, 0)
    };
    run_entry(&[case], "see_through")[0]
}

/// The body kind of a water face whose entry is `entry` and whose word is `word`, at `over` metres
/// over sea and `level`.
fn kind_of(entry: u32, word: u32, over: f32, level: u32) -> u32 {
    let case = Case {
        voxel: [entry as i32, word as i32, 0],
        layers: level,
        dist_m: over,
        ..Case::at(0, 0)
    };
    run_entry(&[case], "kind")[0].0[0].round() as u32
}

/// One body look's values: `which` 0 is deep and glint, 1 shallow and transparency, 2 falloff, foam,
/// glint and transparency. The `word` field carries the body kind.
fn look_of(kind: u32, which: u32) -> ([f32; 3], f32) {
    let case = Case {
        word: kind,
        layers: which,
        ..Case::at(0, 0)
    };
    run_entry(&[case], "look")[0]
}

/// The shader's `WATER_BODY_*` numbers (water_waves.wgsl).
const STILL: u32 = 0;
const SEA: u32 = 1;
const LAKE: u32 = 2;
const RIVER: u32 = 3;
const FALL: u32 = 4;
/// The words of `trace.wgsl` for a face with no entry and for the sea's word.
const NO_ENTRY: u32 = 0xffff_ffff;
const STILL_WORD: u32 = 0;
const SEA_WORD: u32 = 0x00ff_0000;

#[test]
fn the_water_is_as_clear_as_its_material_at_the_surface_and_opaque_from_the_depth_on() {
    let (deep, _) = look_of(STILL, 0);
    for depth in [2.0, 8.0] {
        let (albedo, t) = see_through(0.0, depth);
        assert!((t - 0.6).abs() < 1e-5, "T(0) = {t}");
        // 0.6 of the bed's red and 0.4 of the shallows, which is not the deep colour.
        let (shallow, transparency) = look_of(STILL, 1);
        assert!((transparency - 0.6).abs() < 1e-5, "{transparency}");
        assert!(
            (albedo[0] - (0.6 + 0.4 * shallow[0])).abs() < 1e-4,
            "{albedo:?} {shallow:?}"
        );
        for d in [depth, depth * 1.5, depth * 40.0] {
            let (albedo, t) = see_through(d, depth);
            assert_eq!(t, 0.0, "T({d}) with D {depth}");
            // The body's deep colour, whatever the bed: from the look's depth on nothing of it shows.
            for (got, want) in albedo.iter().zip(deep) {
                assert!((got - want).abs() < 1e-5, "{albedo:?} at {d} m of {depth}");
            }
        }
    }
}

#[test]
fn the_see_through_falls_off_smoothly_with_no_slope_at_the_depth_and_no_step_anywhere() {
    for depth in [2.0f32, 8.0] {
        let steps = 400;
        let mut last = see_through(0.0, depth);
        let mut biggest = 0.0f32;
        for i in 1..=steps {
            let now = see_through(depth * 1.1 * i as f32 / steps as f32, depth);
            // The transparency only falls, and the colour changes by a little at a time.
            assert!(now.1 <= last.1 + 1e-6, "T rose at step {i}");
            for c in 0..3 {
                biggest = biggest.max((now.0[c] - last.0[c]).abs());
            }
            last = now;
        }
        assert!(
            biggest < 0.03,
            "the albedo stepped by {biggest} (D {depth})"
        );
        // Zero slope at D: a hundredth of D short of it is a few ten-thousandths of the base.
        let (_, near) = see_through(depth * 0.99, depth);
        assert!(near < 1e-3, "T just short of D is {near}");
    }
}

#[test]
fn a_deeper_tier_sees_further_through_the_same_water() {
    let (shallow_tier, deep_tier) = (see_through(1.5, 2.0), see_through(1.5, 8.0));
    assert!(
        deep_tier.1 > shallow_tier.1 + 0.2,
        "{shallow_tier:?} {deep_tier:?}"
    );
}

#[test]
fn the_bodies_lean_from_d_toward_the_chosen_secondaries_and_d_stays_the_base() {
    // D is the base (still water and an Edit's water): its deep is #062f45 again, the deep cool
    // teal (#487), and is the Material's deep colour and transparency.
    let (d_deep, d_glint) = look_of(STILL, 0);
    let (d_shallow, d_transparency) = look_of(STILL, 1);
    let table = materials::MaterialTable::built_in();
    let material = table.by_name("water").unwrap();
    for (got, want) in d_deep.iter().zip(material.colour) {
        assert!(
            (got - want).abs() < 1e-4,
            "D deep {d_deep:?} vs {:?}",
            material.colour
        );
    }
    assert!((d_transparency - material.transparency).abs() < 1e-5);
    for (got, want) in d_deep.iter().zip([0.001821, 0.028426, 0.059511]) {
        assert!(
            (got - want).abs() < 1e-4,
            "D deep is not #062f45: {d_deep:?}"
        );
    }
    assert!((d_shallow[0] - 0.020289).abs() < 1e-4);
    assert!((d_glint - 1.0).abs() < 1e-5);

    // Rivers and the sea lean toward A; lakes and falls toward C; the parts of a body's look move
    // together, and every body's glint is at the sun's real strength (#487).
    for (a, b) in [(SEA, RIVER), (LAKE, FALL)] {
        for which in 0..3 {
            let (p, q) = (look_of(a, which), look_of(b, which));
            assert!(
                (p.0[0] - q.0[0]).abs() < 1e-5 && (p.1 - q.1).abs() < 1e-5,
                "{which}: {p:?} {q:?}"
            );
        }
    }
    for (kind, name, want_deep, want_falloff, want_foam, want_glint, want_transparency) in [
        (
            SEA,
            "sea",
            [0.002192, 0.045628, 0.077014],
            4.0,
            0.52,
            1.0,
            0.64,
        ),
        (
            LAKE,
            "lake",
            [0.001457, 0.060305, 0.100059],
            4.4,
            0.5,
            1.0,
            0.66,
        ),
    ] {
        let (deep, glint) = look_of(kind, 0);
        let (shallow, transparency) = look_of(kind, 1);
        let (shape, _) = look_of(kind, 2);
        for (got, want) in deep.iter().zip(want_deep) {
            assert!((got - want).abs() < 2e-4, "{name}: deep {deep:?}");
        }
        assert!(
            shallow[1] > d_shallow[1],
            "{name}: shallow {shallow:?} vs D {d_shallow:?}"
        );
        assert!(
            (shape[0] - want_falloff).abs() < 1e-4,
            "{name}: falloff {shape:?}"
        );
        assert!(
            (shape[1] - want_foam).abs() < 2e-4,
            "{name}: foam {shape:?}"
        );
        assert!(
            (glint - want_glint).abs() < 2e-4,
            "{name}: glint {glint} vs shape {shape:?}"
        );
        assert!(
            (transparency - want_transparency).abs() < 2e-4,
            "{name}: transparency {transparency}"
        );
        assert!(
            (glint - 1.0).abs() < 1e-5,
            "{name}: glint is not the sun's: {glint}"
        );
        assert!(deep.iter().zip(d_deep).any(|(a, b)| (a - b).abs() > 1e-3));
    }
    // A river's and a lake's deep colours differ, and the lake's is the more turquoise.
    let (river_deep, _) = look_of(RIVER, 0);
    let (lake_deep, _) = look_of(LAKE, 0);
    assert!(lake_deep[1] > river_deep[1] + 0.01);
}

#[test]
fn the_deep_body_keeps_the_hits_varied_colour() {
    // `water_see_through` passes the hit's varied deep colour to the blend (#386): at D the body is
    // that colour, scaled by the hit's hue/value variation, not the look table's flat deep.
    let (deep, _) = look_of(STILL, 0);
    for scale in [0.5f32, 1.0, 1.25] {
        let (albedo, t) = see_through_scaled(8.0, 8.0, scale);
        assert_eq!(t, 0.0);
        for (got, want) in albedo.iter().zip(deep.iter().map(|d| d * scale)) {
            assert!((got - want).abs() < 1e-5, "{scale}: {albedo:?}");
        }
    }
}

#[test]
fn a_coarse_seas_faces_read_as_sea_at_their_voxel_level() {
    // A face with no entry within the sea band is the sea (#386). The band widens by one Voxel of the
    // hit's level: 1.6 m at level 5 and 12.8 m at level 8, over the 1 m base.
    assert_eq!(kind_of(NO_ENTRY, STILL_WORD, 1.2, 0), STILL);
    assert_eq!(kind_of(NO_ENTRY, SEA_WORD, 10.0, 0), SEA);
    assert_eq!(kind_of(NO_ENTRY, STILL_WORD, 2.0, 5), SEA);
    assert_eq!(kind_of(NO_ENTRY, STILL_WORD, 10.0, 8), SEA);
    assert_eq!(kind_of(NO_ENTRY, STILL_WORD, 10.0, 5), STILL);
    // Entries keep their own body kind at any level.
    let fall = WaterEntry::new([0.0, 1.0, 0.0], [0, 0], 255, WaterEntry::FALL).pack();
    let river = WaterEntry::new([0.0, 1.0, 0.0], [0, 0], 255, WaterEntry::RIVER).pack();
    let lake = WaterEntry::new([0.0, 1.0, 0.0], [0, 0], 255, 0).pack();
    for level in [0, 5, 8] {
        assert_eq!(kind_of(fall, fall, 10.0, level), FALL);
        assert_eq!(kind_of(river, river, 10.0, level), RIVER);
        assert_eq!(kind_of(lake, lake, 10.0, level), LAKE);
    }
}

/// A case on a vertical fall face at `voxel` (up +y, normal +x): the entry word, time and distance.
fn fall_case(voxel: [i32; 3], word: u32, time: f32) -> Case {
    Case {
        voxel,
        offset: [0.3, 0.4, 0.2],
        up: [0.0, 1.0, 0.0],
        word,
        time,
        wind: [1.0, 0.0, 0.0],
        layers: 0,
        dist_m: 5.0,
    }
}

fn run_fall(cases: &[Case]) -> Vec<(f32, f32, f32)> {
    run_entry(cases, "fall")
        .into_iter()
        .map(|(v, _)| (v[0], v[1], v[2]))
        .collect()
}

fn run_fall_tilt(cases: &[Case]) -> Vec<([f32; 3], f32)> {
    run_entry(cases, "fall_tilt")
}

#[test]
fn a_fall_streaks_a_horizontal_normal_face_and_leaves_flat_water_unchanged() {
    let fall = WaterEntry::new(
        [0.0, 1.0, 0.0],
        [0, 0],
        128,
        WaterEntry::FALL | WaterEntry::RIVER,
    )
    .pack();
    let river = WaterEntry::new([0.0, 1.0, 0.0], [0, 0], 128, WaterEntry::RIVER).pack();
    let at = |normal: [f32; 3], word: u32, time: f32| {
        let case = Case {
            wind: normal,
            word,
            time,
            ..fall_case([300, 200, 400], word, time)
        };
        run_fall(&[case])[0]
    };
    // The side of a fall curtain has the streak; flat and other water have none, exactly.
    let side = at([1.0, 0.0, 0.0], fall, 3.25);
    assert!((side.0 - 1.0).abs() < 1e-4, "{side:?}");
    assert!(side.1 > 0.2 && side.1 <= 1.0, "{side:?}");
    assert_eq!(side.2, 0.0);
    for (normal, word, why) in [
        ([1.0, 0.0, 0.0], river, "not a fall"),
        ([1.0, 0.0, 0.0], WaterEntry::SEA.pack(), "the sea"),
        ([0.0, -1.0, 0.0], fall, "the underside"),
    ] {
        let got = at(normal, word, 3.25);
        assert_eq!(got.0, 0.0, "{why}: {got:?}");
        assert_eq!(got.1, 0.0, "{why}: {got:?}");
        assert_eq!(got.2, 0.0, "{why}: {got:?}");
    }
    // A chute is falling water too: a slope of 37 degrees has all of the streak, not only a sheer
    // curtain (the sunset fall was a dark ladder of bare steps). One of 12 degrees has none.
    let chute = at([0.53, 0.8, 0.27], fall, 3.25);
    assert!((chute.0 - 1.0).abs() < 1e-4 && chute.1 > 0.6, "{chute:?}");
    let gentle = at([0.2, 0.975, 0.05], fall, 3.25);
    assert_eq!((gentle.0, gentle.1), (0.0, 0.0), "{gentle:?}");
    // Far off, where a band is finer than a pixel, the streak is the same everywhere: no hatching.
    let far = |voxel: [i32; 3]| {
        let case = Case {
            dist_m: 300.0,
            ..fall_case(voxel, fall, 3.25)
        };
        run_fall(&[case])[0].1
    };
    assert_eq!(far([300, 200, 400]), far([337, 211, 463]));
    assert!(far([300, 200, 400]) > 0.8);
    // The top face in a fall brick is the foot: no streak, but foam.
    let foot = at([0.0, 1.0, 0.0], fall, 3.25);
    assert_eq!((foot.0, foot.1), (0.0, 0.0), "{foot:?}");
    // The streak pattern is the same at the same place and time, and varies across the face.
    assert_eq!(side, at([1.0, 0.0, 0.0], fall, 3.25));
    let mut min = f32::MAX;
    let mut max = f32::MIN;
    for i in 0..32 {
        let case = fall_case([300 + i * 7, 200 + i * 11, 400], fall, 3.25);
        let streak = run_fall(&[case])[0].1;
        min = min.min(streak);
        max = max.max(streak);
    }
    assert!(max - min > 0.1, "the streak is flat: {min} to {max}");
    // The detail is a tilt about the face's normal, not along it, and the curve is 0 off a fall.
    let case = fall_case([300, 200, 400], fall, 3.25);
    let (tilt, normal_dot) = run_fall_tilt(&[case])[0];
    assert!(
        tilt.iter().map(|v| v * v).sum::<f32>().sqrt() > 1e-3,
        "{tilt:?}"
    );
    assert!(
        normal_dot.abs() < 1e-5,
        "tilt along the normal: {normal_dot}"
    );
    let flat = Case {
        word: river,
        ..case
    };
    let (zero_tilt, _) = run_fall_tilt(&[flat])[0];
    assert_eq!(zero_tilt, [0.0; 3]);
}

#[test]
fn a_fall_streaks_wherever_it_is_on_the_planet() {
    // The up at 21 degrees north, 51 east: no grid axis is near level there, so a test of the Voxel
    // face found no curtain. The surface's smooth normal does.
    let up = [0.59f32, 0.73, 0.35];
    let length = up.iter().map(|v| v * v).sum::<f32>().sqrt();
    let up = up.map(|v| v / length);
    // A level direction: +x with its part along the up taken out, which is a sheer curtain's normal.
    let level = [1.0 - up[0] * up[0], -up[0] * up[1], -up[0] * up[2]];
    let length = level.iter().map(|v| v * v).sum::<f32>().sqrt();
    let level = level.map(|v| v / length);
    let word = WaterEntry::new(up.map(f64::from), [0, 0], 128, WaterEntry::FALL).pack();
    let at = |voxel: [i32; 3], normal: [f32; 3]| {
        let case = Case {
            up,
            wind: normal,
            ..fall_case(voxel, word, 3.25)
        };
        run_fall(&[case])[0]
    };
    let (face, streak, foam) = at([300, 200, 400], level);
    assert!((face - 1.0).abs() < 1e-4 && streak > 0.2, "{face} {streak}");
    assert_eq!(foam, 0.0);
    // Flat water there is the foot, with no streak.
    let (face, streak, _) = at([300, 200, 400], up);
    assert_eq!((face, streak), (0.0, 0.0));
    // Stretched along the fall: the curtain's level line is nearest the z axis here.
    let mut across_change = 0.0f32;
    let mut along_change = 0.0f32;
    for i in 0..32 {
        let base = [100 + i * 13, 300 + i * 17, 200 + i * 5];
        let here = at(base, level).1;
        across_change += (here - at([base[0], base[1], base[2] + 5], level).1).abs();
        along_change += (here - at([base[0], base[1] + 5, base[2]], level).1).abs();
    }
    assert!(
        across_change > 4.0 * along_change,
        "across {across_change}, along {along_change}"
    );
}

#[test]
fn the_fall_streak_scrolls_downward_stretched_along_the_fall_and_foams_at_the_foot() {
    let fall = WaterEntry::new(
        [0.0, 1.0, 0.0],
        [0, 0],
        128,
        WaterEntry::FALL | WaterEntry::RIVER,
    )
    .pack();
    // Downward 6.4 m/s is 128 Voxels a second: a quarter of a second is 32 Voxels of fall. The
    // streak at t + dt at a height is the streak at t 32 Voxels higher (the pattern moved down).
    let dt = 0.25f32;
    let mut worst = 0.0f32;
    let mut moved = 0.0f32;
    for i in 0..16 {
        let x = 30 + i * 41;
        let z = 70 + i * 29;
        let y = 100 + i * 3;
        let now = fall_case([x, y, z], fall, 10.0 + dt);
        let shifted = fall_case([x, y + 32, z], fall, 10.0);
        let still = fall_case([x, y, z], fall, 10.0);
        let (a, b, c) = (
            run_fall(&[now])[0].1,
            run_fall(&[shifted])[0].1,
            run_fall(&[still])[0].1,
        );
        worst = worst.max((a - b).abs());
        moved = moved.max((a - c).abs());
    }
    assert!(moved > 0.05, "the streak does not move ({moved})");
    assert!(
        worst < 1e-4,
        "the streak does not scroll downward ({worst} vs moved {moved})"
    );
    // Stretched along the fall: a shift across the face changes the streak far more than the same
    // shift along its height.
    let mut across_change = 0.0f32;
    let mut along_change = 0.0f32;
    for i in 0..32 {
        let base = [100 + i * 13, 300 + i * 17, 200];
        let across = [base[0], base[1], base[2] + 5]; // 0.25 m across the x-facing surface
        let along = [base[0], base[1] + 5, base[2]]; // 0.25 m along
        let s = |v: [i32; 3]| run_fall(&[fall_case(v, fall, 20.0)])[0].1;
        across_change += (s(base) - s(across)).abs();
        along_change += (s(base) - s(along)).abs();
    }
    assert!(
        across_change > 4.0 * along_change,
        "not stretched along the fall: across {across_change}, along {along_change}"
    );
    // Foam at the foot: the top of water in a fall brick (normal up) is foamy near the camera, and
    // gone beyond its reach; the same water without the fall flag is not.
    let foot_cases: Vec<Case> = (0..64)
        .map(|i| {
            let mut c = fall_case([i * 23, 0, i * 37], fall, 1.5 + 0.1 * i as f32);
            c.wind = [0.0, 1.0, 0.0];
            c
        })
        .collect();
    let foam = run_fall(&foot_cases);
    let max = foam.iter().map(|f| f.2).fold(0.0f32, f32::max);
    assert!(max > 0.2 && max <= 0.55 + 1e-5, "foot foam {max}");
    let far: Vec<Case> = foot_cases
        .iter()
        .map(|c| Case { dist_m: 45.0, ..*c })
        .collect();
    assert!(run_fall(&far).iter().all(|f| f.2 == 0.0), "far foam");
    let river: Vec<Case> = foot_cases
        .iter()
        .map(|c| Case {
            word: WaterEntry::new([0.0, 1.0, 0.0], [0, 0], 128, WaterEntry::RIVER).pack(),
            ..*c
        })
        .collect();
    assert!(run_fall(&river).iter().all(|f| f.2 == 0.0), "river foam");
}
