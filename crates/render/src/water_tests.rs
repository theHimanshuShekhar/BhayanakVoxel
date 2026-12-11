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
"#;

/// The normals of `cases`, and the Fresnel term for a view at 45 degrees onto each.
fn run(cases: &[Case]) -> Vec<([f32; 3], f32)> {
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
        entry_point: Some("probe"),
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
    let up = Case::at(10, 10);
    let (_, f) = run(&[up])[0];
    // 45 degrees onto a flat surface: r0 + (1 - r0) (1 - cos)^5 with r0 = ((1.33 - 1)/(2.33))^2.
    let r0 = ((1.33f32 - 1.0) / 2.33).powi(2);
    let want = r0 + (1.0 - r0) * (1.0 - std::f32::consts::FRAC_1_SQRT_2).powi(5);
    // The waves tilt the normal a little, so it is near.
    assert!((f - want).abs() < 0.03, "{f} against {want}");
    assert!(r0 > 0.019 && r0 < 0.021);
}
