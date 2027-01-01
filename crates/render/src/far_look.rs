//! Throwaway (#791, #792): the far-view looks that are switched while the client runs. The default
//! is today's picture.

use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

/// Which far-view look the next frame is drawn with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FarLook {
    /// Fade the Materials' colour variation where its patches are finer than a pixel.
    pub noise_fade: bool,
    /// The strength of the layered distance haze: 0 (today) to 3.
    pub haze: u8,
    /// The grass texture trial's shader grain near, mean darkening and grain far, in hundredths,
    /// 0 to 63 each; all 0 is today's picture (`grass_grain` of common.wgsl).
    pub grass: [u8; 3],
}

static LOOK: AtomicU8 = AtomicU8::new(0);
/// [`FarLook::grass`] as the shader reads it: near + 64 shade + 4096 far.
static GRASS: AtomicU32 = AtomicU32::new(0);

/// Sets the look of the frames drawn from now on.
pub fn set(look: FarLook) {
    assert!(look.haze <= 3, "haze is {}", look.haze);
    assert!(
        look.grass.iter().all(|&g| g <= 63),
        "grass is {:?}",
        look.grass
    );
    let [near, shade, far] = look.grass.map(u32::from);
    GRASS.store(near | shade << 6 | far << 12, Ordering::Relaxed);
    LOOK.store(
        u8::from(look.noise_fade) | look.haze << 1,
        Ordering::Relaxed,
    );
}

/// The look of the next frame.
pub fn get() -> FarLook {
    let bits = LOOK.load(Ordering::Relaxed);
    FarLook {
        noise_fade: bits & 1 == 1,
        haze: bits >> 1,
        grass: [0, 6, 12].map(|at| (GRASS.load(Ordering::Relaxed) >> at & 63) as u8),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{read_buffer, request_gpu, shared_instance};

    /// `noise_fade` of `common.wgsl`, run on the GPU for Voxels `0..count` in front of a camera at
    /// Voxel 0 with the frame's switch at `on`.
    fn fades(on: bool, patch_voxels: f32, step: u32, count: u32) -> Vec<f32> {
        let common = include_str!("shaders/common.wgsl");
        let start = common
            .find("fn noise_fade(")
            .expect("noise_fade is in common.wgsl");
        let end = start + common[start..].find("\n}\n").expect("its end") + 3;
        let function = &common[start..end];
        // A 70 degree vertical field of view.
        let tan = (35.0f32).to_radians().tan();
        let switch = f32::from(u8::from(on));
        let source = format!(
            "struct Camera {{ cell: vec4<i32>, origin: vec4<f32>, params: vec4<f32> }}
             struct Frame {{ specular: vec4<f32> }}
             var<private> camera: Camera;
             var<private> frame: Frame;
             @group(0) @binding(0) var<storage, read_write> out: array<f32>;
             {function}
             @compute @workgroup_size(64)
             fn probe(@builtin(global_invocation_id) id: vec3<u32>) {{
                 if id.x >= {count}u {{ return; }}
                 camera.origin = vec4<f32>(0.5, 0.5, 0.5, 0.0);
                 camera.params = vec4<f32>({tan:?}, 0.0, 0.0, 0.0);
                 frame.specular = vec4<f32>(0.0, {switch:?}, 0.0, 0.0);
                 out[id.x] = noise_fade({patch_voxels:?}, vec3<i32>(i32(id.x * {step}u), 0, 0));
             }}"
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
        let size = u64::from(count) * 4;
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
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(count.div_ceil(64), 1, 1);
        }
        let bytes = read_buffer(&device, &queue, encoder, &buffer, size);
        bytemuck::cast_slice::<u8, f32>(&bytes).to_vec()
    }

    #[test]
    fn the_default_look_is_todays() {
        assert_eq!(
            FarLook::default(),
            FarLook {
                noise_fade: false,
                haze: 0,
                grass: [0; 3]
            }
        );
        assert!(fades(false, 1.0, 20, 400).iter().all(|&f| f == 1.0));
    }

    #[test]
    fn the_noise_fade_is_one_near_and_only_falls_with_distance() {
        // A patch of one Voxel, as most Materials have; a sample each metre up to 400 m.
        let fade = fades(true, 1.0, 20, 400);
        assert!(fade[..=20].iter().all(|&f| f == 1.0), "{:?}", &fade[..=20]);
        assert!(fade.windows(2).all(|w| w[1] <= w[0]));
        assert!(fade[60] > 0.0 && fade[60] < 1.0, "{}", fade[60]);
        assert!(fade[150..].iter().all(|&f| f == 0.0));
    }
}
