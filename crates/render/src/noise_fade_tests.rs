//! `noise_fade` of `shaders/common.wgsl`, the fade of the Materials' colour variation with
//! distance (#791), run on the GPU through a small kernel.

use crate::{read_buffer, request_gpu, shared_instance};

/// A metre, in Voxels: the probe's step.
const STEP: u32 = 20;
const METRES: u32 = 400;

/// The function `name` of `common.wgsl`, as it is written there.
fn wgsl_function(name: &str) -> &'static str {
    let common = include_str!("shaders/common.wgsl");
    let start = common
        .find(&format!("fn {name}("))
        .expect("the function is in common.wgsl");
    let end = start + common[start..].find("\n}\n").expect("its end") + 3;
    &common[start..end]
}

/// Per metre in front of a camera with a 70 degree vertical field of view, for a picture `lines`
/// pixels high: what `noise_fade` leaves of a patch of `patch_voxels`, and what the look the owner
/// approved, which assumed 1440 lines, left of it.
fn fades(lines: u32, patch_voxels: f32) -> Vec<[f32; 2]> {
    let tan = (35.0f32).to_radians().tan();
    let lines = lines as f32;
    let source = format!(
        "struct Camera {{ cell: vec4<i32>, origin: vec4<f32>, params: vec4<f32> }}
         struct Frame {{ jitter: vec4<f32> }}
         var<private> camera: Camera;
         var<private> frame: Frame;
         @group(0) @binding(0) var<storage, read_write> out: array<vec2<f32>>;
         {pixel_angle}
         {noise_fade}
         @compute @workgroup_size(64)
         fn probe(@builtin(global_invocation_id) id: vec3<u32>) {{
             if id.x >= {METRES}u {{ return; }}
             camera.origin = vec4<f32>(0.5, 0.5, 0.5, 0.0);
             camera.params = vec4<f32>({tan:?}, 0.0, 0.0, 0.0);
             frame.jitter = vec4<f32>(0.5, 0.5, {lines:?}, 0.0);
             let voxel = vec3<i32>(i32(id.x * {STEP}u), 0, 0);
             let footprint = f32(id.x * {STEP}u) * camera.params.x / 720.0;
             out[id.x] = vec2<f32>(
                 noise_fade({patch_voxels:?}, voxel),
                 1.0 - smoothstep(0.5, 2.0, footprint / {patch_voxels:?}),
             );
         }}",
        pixel_angle = wgsl_function("pixel_angle"),
        noise_fade = wgsl_function("noise_fade"),
    );
    let (_adapter, device, queue) = request_gpu(shared_instance(), None, true).unwrap();
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("noise fade probe"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("noise fade probe"),
        layout: None,
        module: &module,
        entry_point: Some("probe"),
        compilation_options: Default::default(),
        cache: None,
    });
    let size = u64::from(METRES) * 8;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("noise fade probe out"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default()); // untimed
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(METRES.div_ceil(64), 1, 1);
    }
    let bytes = read_buffer(&device, &queue, encoder, &buffer, size);
    bytemuck::cast_slice::<u8, [f32; 2]>(&bytes).to_vec()
}

/// The first metre at which some of the variation is gone.
fn start(fades: &[[f32; 2]]) -> usize {
    fades.iter().position(|&[f, _]| f < 1.0).expect("it fades")
}

#[test]
fn the_noise_fade_is_one_near_only_falls_and_starts_later_on_a_taller_picture() {
    // A patch of one Voxel, as most Materials have.
    let approved = fades(1440, 1.0);
    let fade: Vec<f32> = approved.iter().map(|&[f, _]| f).collect();
    assert!(fade[..=20].iter().all(|&f| f == 1.0), "{:?}", &fade[..=20]);
    assert!(fade.windows(2).all(|w| w[1] <= w[0]));
    assert!(fade[60] > 0.0 && fade[60] < 1.0, "{}", fade[60]);
    assert!(fade[150..].iter().all(|&f| f == 0.0));
    // At 1440 lines it is the approved look.
    for (metre, [f, look]) in approved.iter().enumerate() {
        assert!((f - look).abs() < 1e-5, "{metre} m: {f} is not {look}");
    }

    let taller = fades(2160, 1.0);
    assert!(start(&taller) > start(&approved));
    assert!(taller.iter().zip(&approved).all(|(a, b)| a[0] >= b[0]));
    // And wider patches last longer.
    assert!(start(&fades(1440, 4.0)) > start(&approved));
}
