//! SPIKE (#323), throwaway: the cloud passes of the cost spike, and nothing that ships. It measures
//! the rendering approach of #322 on the 4090 and on the low-end profile; it is not a design.
//!
//! The Primary view's passes, in the order they are recorded:
//! - `cloud_noise` (once): the tileable 3D noise;
//! - `cloud_grid` (when the camera has moved or the grid is old): the camera-following density
//!   grid, one level, which the light and shadow marches read instead of the function;
//! - `cloud_shadow` (when the camera or the key light has moved): the Beer shadow map;
//! - `cloud_shadow_apply` (after `shadows`): the cloud shadow on the sun's weight at each hit;
//! - `clouds` (after `shade`): the march, at a quarter or a half of the internal size;
//! - `clouds_temporal`: the cloud's own history, reprojected at the front depth;
//! - `clouds_composite`: `L = L_cloud + T_cloud * L_surface` at the internal size.
//!
//! The Reference's are in [`crate::clouds_ref`].

use bytemuck::{Pod, Zeroable};

use crate::atmosphere::AtmosphereTables;
use crate::camera::Camera;
use crate::profiler::Profiler;
use crate::shaders;
use crate::tracer::{Plane, buffer_binding, layout_entry};

/// The regime that the Weather picks (#319); the spike has two. A: pastel cumulus (0.6 to 1.8 km,
/// cover 0.42). B: layered decks, a stratocumulus deck (0.45 to 1.1 km) under cirrus (5 km).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Regime {
    #[default]
    Off,
    A,
    B,
}

/// How big the cloud march is against the internal image: a quarter or a half of each side's pixels
/// in a block (so 1/16 or 1/4 of the pixels).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudRes {
    Quarter,
    Half,
}

impl CloudRes {
    pub fn block(self) -> u32 {
        match self {
            CloudRes::Quarter => 4,
            CloudRes::Half => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudSettings {
    pub regime: Regime,
    pub res: CloudRes,
    /// Wrenninge octaves in the light (1 at the floor, 2 at the ceiling, up to 4 for look-dev).
    pub octaves: u32,
    /// The density grid cache (one level) for the light and shadow marches.
    pub grid: bool,
    /// The Beer shadow map, read by the terrain's shading, and the crude dimming of the sky's light.
    pub shadows: bool,
    /// The cloud's own temporal history.
    pub temporal: bool,
    /// Count steps, history rejections and so on (atomics in the march): not for timing.
    pub counters: bool,
    /// Steps on the longest segment of a ray.
    pub near_steps: u32,
    /// How fast the march's step grows with the distance to the layer (0 is a fixed 12 m step: the
    /// dense reference march of the impostor sweep).
    pub step_growth: f32,
    /// Samples of the march toward the key light (at most 8).
    pub light_steps: u32,
    /// Within this distance the march adds the detail erosion, in metres.
    pub detail_range_m: f32,
    /// Beyond this distance the column-integrated impostor takes over, in metres; 0 is off.
    pub impostor_m: f32,
    /// The weather's time in seconds (the wind's drift).
    pub time_s: f32,
    /// Overrides the layers' cover (0 to 1), for the overcast case.
    pub cover: Option<f32>,
    /// Metres added to every layer's base and top: the spike's cases put the layers over the
    /// ground of the place (the Weather will have its own heights).
    pub base_offset_m: f32,
    /// The grid is rebuilt every this many frames at most, and the shadow map too.
    pub grid_every: u32,
    pub shadow_every: u32,
    /// Octaves of the Reference's estimate; the look-dev truth (no octave approximation).
    pub truth: bool,
}

impl CloudSettings {
    pub const OFF: Self = Self {
        regime: Regime::Off,
        res: CloudRes::Quarter,
        octaves: 1,
        grid: false,
        shadows: false,
        temporal: true,
        counters: false,
        near_steps: 64,
        step_growth: 0.016,
        light_steps: 6,
        detail_range_m: 1500.0,
        impostor_m: 0.0,
        time_s: 0.0,
        cover: None,
        base_offset_m: 0.0,
        grid_every: 240,
        shadow_every: 30,
        truth: false,
    };

    pub fn on(&self) -> bool {
        self.regime != Regime::Off
    }
}

impl Default for CloudSettings {
    fn default() -> Self {
        Self::OFF
    }
}

/// What a frame needs to know of the view, set by the tracer before it draws.
#[derive(Clone, Copy, Debug)]
pub struct CloudView {
    pub camera: Camera,
    pub key_dir: [f32; 3],
    pub key_radiance: [f32; 3],
    pub key_is_moon: bool,
    /// The Planet's sea level radius in metres.
    pub planet_radius_m: f64,
    pub internal: (u32, u32),
}

/// Counters the passes keep: indexes into the counters buffer (the shader's `C_*`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counters {
    pub raw: [u32; 32],
}

impl Counters {
    pub const RAYS: usize = 0;
    pub const STEPS: usize = 1;
    pub const STEPS_MAX: usize = 2;
    pub const PIXELS: usize = 3;
    pub const HIST_VALID: usize = 4;
    pub const HIST_CLAMPED: usize = 5;
    pub const HIST_DEPTH_REJECT: usize = 6;
    pub const INSIDE: usize = 7;
    pub const LIGHT_SAMPLES: usize = 8;
    pub const DENSITY_EVALS: usize = 9;
    pub const GRID_HITS: usize = 10;
    pub const IMPOSTOR_RAYS: usize = 11;
    pub const CLOUD_PIXELS: usize = 12;
    pub const HIST_NEW: usize = 13;
    /// Marched pixels whose radiance was not finite or sane (dropped).
    pub const BAD: usize = 15;
    /// The greatest marched radiance, as f32 bits (it is positive, so the integer order holds).
    pub const L_MAX: usize = 14;
    // The Reference's (clouds_ref.wgsl).
    pub const R_RAYS: usize = 16;
    pub const R_NULL: usize = 17;
    pub const R_REAL: usize = 18;
    pub const R_RATIO_STEPS: usize = 19;
    pub const R_COLLISIONS_MAX: usize = 20;
    pub const R_BOUNCE_RAYS: usize = 21;
    pub const R_BOUNCE_STEPS: usize = 22;
    pub const R_MAJORANT_CELLS: usize = 23;
    pub const R_BOUNCE_LIVE: usize = 24;
    pub const R_SHADOW_RAYS: usize = 25;
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct CloudUniform {
    pub cam: [f32; 4],
    pub key_dir: [f32; 4],
    pub key_rad: [f32; 4],
    pub sizes: [u32; 4],
    pub cfg: [u32; 4],
    pub run: [u32; 4],
    pub march: [f32; 4],
    pub layer0: [f32; 4],
    pub layer0b: [f32; 4],
    pub layer1: [f32; 4],
    pub layer1b: [f32; 4],
    pub wind: [f32; 4],
    pub grid_o: [f32; 4],
    pub grid_e: [f32; 4],
    pub grid_n: [f32; 4],
    pub grid_u: [f32; 4],
    pub grid_dim: [f32; 4],
    pub sm_o: [f32; 4],
    pub sm_r: [f32; 4],
    pub sm_u: [f32; 4],
    pub sm_d: [f32; 4],
    pub prev_cam: [f32; 4],
    pub prev_right: [f32; 4],
    pub prev_up: [f32; 4],
    pub prev_fwd: [f32; 4],
    pub extra: [f32; 4],
}

const NOISE_SIZE: u32 = 64;
/// The grid: 192 x 192 horizontal at 16 m, 64 vertical at 24 m.
const GRID_DIM: [u32; 3] = [192, 192, 64];
const GRID_CELL: f64 = 16.0;
const GRID_VCELL: f64 = 24.0;
/// The shadow map's size and the half extent it covers, in metres.
const SHADOW_SIZE: u32 = 1024;
const SHADOW_HALF: f64 = 6000.0;
/// The plane of the shadow map is this far towards the light from the camera's point, in metres.
const SHADOW_LIFT: f64 = 12_000.0;

/// The wind's drift, metres a second (towards a fixed direction in the Planet's frame).
const WIND: [f32; 3] = [7.0, 0.0, 3.5];
/// Extinction per metre where the density is 1.
const EXTINCTION: f32 = 0.02;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt().max(1e-300);
    a.map(|c| c / l)
}

fn f4(v: [f64; 3], w: f64) -> [f32; 4] {
    [v[0] as f32, v[1] as f32, v[2] as f32, w as f32]
}

/// Two axes across `up`.
fn across(up: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let axis = if up[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let e = unit(cross(up, axis));
    let n = cross(up, e);
    (e, n)
}

/// The regime's two layers: `(base, top, cover, kind)` and `(scale, cell, 0, 0)` each; the second
/// layer has no cover (off) in regime A.
fn layers(regime: Regime, cover: Option<f32>, offset: f32) -> [[f32; 4]; 4] {
    let mut l = match regime {
        Regime::A => [
            [600.0, 1800.0, cover.unwrap_or(0.42), 0.0],
            [EXTINCTION, 3000.0, 0.0, 0.0],
            [0.0; 4],
            [0.0; 4],
        ],
        _ => [
            [450.0, 1100.0, cover.unwrap_or(0.72), 1.0],
            [EXTINCTION, 2200.0, 0.0, 0.0],
            [5000.0, 5700.0, 0.55, 2.0],
            [0.004, 6000.0, 0.0, 0.0],
        ],
    };
    for i in [0, 2] {
        if l[i][1] > 0.0 {
            l[i][0] += offset;
            l[i][1] += offset;
        }
    }
    l
}

/// What the planet-centred frame of the camera is, for the shaders.
struct Basis {
    right: [f32; 4],
    up: [f32; 4],
    fwd: [f32; 4],
    cam: [f32; 4],
}

fn basis(camera: &Camera, scale: f64) -> Basis {
    let u = camera.uniform();
    Basis {
        right: u.right,
        up: u.up,
        fwd: [u.forward[0], u.forward[1], u.forward[2], u.params[0]],
        cam: f4(camera.position.map(|c| c / scale), 0.0),
    }
}

/// A layout entry for a 2D texture that the kernel reads.
fn tex2(binding: u32, filterable: bool) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
    )
}

fn tex3(binding: u32) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D3,
            multisampled: false,
        },
    )
}

fn uint2(binding: u32) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Uint,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
    )
}

fn store(
    binding: u32,
    format: wgpu::TextureFormat,
    dim: wgpu::TextureViewDimension,
    access: wgpu::StorageTextureAccess,
) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        wgpu::BindingType::StorageTexture {
            access,
            format,
            view_dimension: dim,
        },
    )
}

fn store2(binding: u32, format: wgpu::TextureFormat) -> wgpu::BindGroupLayoutEntry {
    store(
        binding,
        format,
        wgpu::TextureViewDimension::D2,
        wgpu::StorageTextureAccess::WriteOnly,
    )
}

fn store3(binding: u32, format: wgpu::TextureFormat) -> wgpu::BindGroupLayoutEntry {
    store(
        binding,
        format,
        wgpu::TextureViewDimension::D3,
        wgpu::StorageTextureAccess::WriteOnly,
    )
}

fn uni(binding: u32) -> wgpu::BindGroupLayoutEntry {
    layout_entry(binding, buffer_binding(wgpu::BufferBindingType::Uniform))
}

fn buf(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        buffer_binding(wgpu::BufferBindingType::Storage { read_only }),
    )
}

fn samp(binding: u32) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
    )
}

fn view_entry(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}

fn buffer_entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}

/// One kernel: its layout and pipeline.
pub(crate) struct Kernel {
    pub layout: wgpu::BindGroupLayout,
    pub pipeline: wgpu::ComputePipeline,
}

impl Kernel {
    pub(crate) fn new(
        device: &wgpu::Device,
        module: &wgpu::ShaderModule,
        entry: &str,
        entries: &[wgpu::BindGroupLayoutEntry],
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(entry),
            entries,
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(entry),
            bind_group_layouts: &[None, Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: Some(&pl),
            module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { layout, pipeline }
    }
}

/// The resources that depend on the sizes.
struct RefTargets {
    size: (u32, u32),
    acc: wgpu::Buffer,
    out: Plane,
}

struct Targets {
    low: (u32, u32),
    full: (u32, u32),
    cur: Plane,
    cur_aux: Plane,
    hist: [Plane; 2],
    hist_aux: [Plane; 2],
    out: Plane,
}

struct Volume {
    view: wgpu::TextureView,
}

fn volume(
    device: &wgpu::Device,
    label: &str,
    size: [u32; 3],
    format: wgpu::TextureFormat,
) -> Volume {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: size[2],
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Volume { view }
}

pub struct Clouds {
    noise_kernel: Kernel,
    grid_kernel: Kernel,
    shadow_kernel: Kernel,
    apply_kernel: Kernel,
    march_kernel: Kernel,
    resolve_kernel: Kernel,
    composite_kernel: Kernel,
    probe_kernel: Kernel,
    ref_kernel: Kernel,
    ref_comp_kernel: Kernel,
    bounce_kernel: Kernel,
    reference: Option<RefTargets>,
    ref_ready: bool,
    ref_extra: [u32; 3],
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    counters: wgpu::Buffer,
    noise: Volume,
    noise_made: bool,
    grid: Volume,
    grid_centre: Option<[f64; 3]>,
    grid_age: u32,
    grid_valid: bool,
    shadow: Plane,
    shadow_centre: Option<([f64; 3], [f32; 3])>,
    shadow_age: u32,
    sized: Option<Targets>,
    which: usize,
    frame: u32,
    prev: Option<Basis>,
    last_settings: Option<CloudSettings>,
    /// The grid and shadow geometry of the frame, for the uniform.
    geometry: Geometry,
}

#[derive(Clone, Copy, Default)]
struct Geometry {
    grid_o: [f32; 4],
    grid_e: [f32; 4],
    grid_n: [f32; 4],
    grid_u: [f32; 4],
    sm_o: [f32; 4],
    sm_r: [f32; 4],
    sm_u: [f32; 4],
    sm_d: [f32; 4],
}

impl Clouds {
    pub fn new(device: &wgpu::Device) -> Self {
        let source = shaders::CLOUDS;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("clouds"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let rgba16 = wgpu::TextureFormat::Rgba16Float;
        let rg32 = wgpu::TextureFormat::Rg32Float;
        let atmo = AtmosphereTables::layout_entries();
        let with_atmo = |mut entries: Vec<wgpu::BindGroupLayoutEntry>| {
            entries.extend(atmo);
            entries
        };
        let noise_kernel = Kernel::new(
            device,
            &module,
            "noise_init",
            &[store3(30, wgpu::TextureFormat::Rgba8Unorm)],
        );
        let grid_kernel = Kernel::new(
            device,
            &module,
            "grid_fill",
            &[uni(2), tex3(21), samp(22), store3(24, rgba16)],
        );
        let shadow_kernel = Kernel::new(
            device,
            &module,
            "shadow_fill",
            &[uni(2), tex3(21), samp(22), store2(26, rgba16)],
        );
        let apply_kernel = Kernel::new(
            device,
            &module,
            "shadow_apply",
            &[
                uni(0),
                uni(2),
                uint2(3),
                tex2(27, true),
                samp(22),
                store(
                    28,
                    wgpu::TextureFormat::R32Float,
                    wgpu::TextureViewDimension::D2,
                    wgpu::StorageTextureAccess::ReadWrite,
                ),
            ],
        );
        let march_kernel = Kernel::new(
            device,
            &module,
            "march_pass",
            &with_atmo(vec![
                uni(0),
                uni(2),
                uint2(3),
                store2(6, rgba16),
                store2(7, rg32),
                tex3(21),
                samp(22),
                buf(23, false),
                tex3(25),
            ]),
        );
        let resolve_kernel = Kernel::new(
            device,
            &module,
            "resolve_pass",
            &[
                uni(0),
                uni(2),
                tex2(8, false),
                tex2(9, false),
                store2(10, rgba16),
                store2(18, rg32),
                tex2(19, false),
                tex2(20, false),
                buf(23, false),
            ],
        );
        let composite_kernel = Kernel::new(
            device,
            &module,
            "composite_pass",
            &[
                uni(0),
                uni(2),
                uint2(3),
                tex2(4, false),
                store2(5, rgba16),
                tex2(8, false),
                tex2(9, false),
                tex2(27, true),
                samp(22),
            ],
        );
        let probe_kernel = Kernel::new(
            device,
            &module,
            "probe",
            &[
                uni(2),
                tex3(21),
                samp(22),
                buf(23, false),
                tex3(25),
                buf(29, true),
                buf(31, false),
            ],
        );
        let ref_kernel = Kernel::new(
            device,
            &module,
            "ref_cloud",
            &with_atmo(vec![
                uni(0),
                uni(2),
                uint2(3),
                tex3(21),
                samp(22),
                buf(23, false),
                buf(32, false),
            ]),
        );
        let ref_comp_kernel = Kernel::new(
            device,
            &module,
            "ref_composite",
            &[uni(2), buf(33, true), tex2(34, false), store2(35, rgba16)],
        );
        let bounce_kernel = Kernel::new(
            device,
            &module,
            "ref_bounce",
            &[uni(0), uni(2), uint2(3), tex3(21), samp(22), buf(23, false)],
        );
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("clouds"),
            size: size_of::<CloudUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("clouds"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let counters = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cloud counters"),
            size: 32 * 4,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            noise_kernel,
            grid_kernel,
            shadow_kernel,
            apply_kernel,
            march_kernel,
            resolve_kernel,
            composite_kernel,
            probe_kernel,
            ref_kernel,
            ref_comp_kernel,
            bounce_kernel,
            reference: None,
            ref_ready: false,
            ref_extra: [0; 3],
            uniform,
            sampler,
            counters,
            noise: volume(
                device,
                "cloud noise",
                [NOISE_SIZE; 3],
                wgpu::TextureFormat::Rgba8Unorm,
            ),
            noise_made: false,
            grid: volume(device, "cloud grid", GRID_DIM, rgba16),
            grid_centre: None,
            grid_age: 0,
            grid_valid: false,
            shadow: Plane::new(
                device,
                "cloud shadow map",
                (SHADOW_SIZE, SHADOW_SIZE),
                rgba16,
            ),
            shadow_centre: None,
            shadow_age: 0,
            sized: None,
            which: 0,
            frame: 0,
            prev: None,
            last_settings: None,
            geometry: Geometry::default(),
        }
    }

    /// The pass of the cloud's noise, grid and shadow map; and the uniform for the frame. The
    /// `camera_buffer` is the tracer's.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        view: &CloudView,
        s: &CloudSettings,
        camera_buffer: &wgpu::Buffer,
    ) {
        let scale = brick_store::VOXELS_PER_METRE;
        let full = view.internal;
        let block = s.res.block();
        let low = (full.0.div_ceil(block), full.1.div_ceil(block));
        let restart = self.last_settings.as_ref().is_none_or(|l| {
            l.regime != s.regime
                || l.res != s.res
                || l.cover != s.cover
                || l.base_offset_m != s.base_offset_m
                || l.octaves != s.octaves
                || l.impostor_m != s.impostor_m
        });
        if self
            .sized
            .as_ref()
            .is_none_or(|z| z.low != low || z.full != full)
        {
            let plane = |label: &str, size, format| Plane::new(device, label, size, format);
            let rgba16 = wgpu::TextureFormat::Rgba16Float;
            let rg32 = wgpu::TextureFormat::Rg32Float;
            self.sized = Some(Targets {
                low,
                full,
                cur: plane("cloud march", low, rgba16),
                cur_aux: plane("cloud march depth", low, rg32),
                hist: [0, 1].map(|i| plane(&format!("cloud history {i}"), low, rgba16)),
                hist_aux: [0, 1].map(|i| plane(&format!("cloud history depth {i}"), low, rg32)),
                out: plane("cloud composite", full, rgba16),
            });
            self.prev = None;
        }
        if restart {
            self.prev = None;
            self.grid_valid = false;
            self.shadow_centre = None;
        }
        self.last_settings = Some(*s);
        let ground = view.planet_radius_m;
        let cam = view.camera.position.map(|c| c / scale);
        let lay = layers(s.regime, s.cover, s.base_offset_m);
        // Grid: rebuilt when the camera has left the middle third of it, or it is old.
        let mut rebuild_grid = false;
        if s.grid {
            self.grid_age += 1;
            let moved = self.grid_centre.is_none_or(|c| {
                let d = [cam[0] - c[0], cam[1] - c[1], cam[2] - c[2]];
                dot(d, d).sqrt() > f64::from(GRID_DIM[0]) * GRID_CELL / 6.0
            });
            if !self.grid_valid || moved || self.grid_age >= s.grid_every {
                rebuild_grid = true;
                self.grid_centre = Some(cam);
                self.grid_age = 0;
            }
        }
        if rebuild_grid {
            let c = unit(cam);
            let (ge, gn) = across(c);
            let half = f64::from(GRID_DIM[0]) * GRID_CELL / 2.0;
            let base_h = f64::from(lay[0][0]) - GRID_VCELL;
            let origin = [0, 1, 2].map(|i| c[i] * ground + base_h * c[i] - (ge[i] + gn[i]) * half);
            self.geometry.grid_o = f4(origin, GRID_CELL);
            self.geometry.grid_e = f4(ge, GRID_VCELL);
            self.geometry.grid_n = f4(gn, base_h);
            self.geometry.grid_u = f4(c, 0.0);
        }
        // Shadow map: for the key light, over the camera's neighbourhood.
        let key = unit([
            f64::from(view.key_dir[0]),
            f64::from(view.key_dir[1]),
            f64::from(view.key_dir[2]),
        ]);
        let mut rebuild_shadow = false;
        if s.shadows {
            self.shadow_age += 1;
            let moved = self.shadow_centre.is_none_or(|(c, k)| {
                let d = [cam[0] - c[0], cam[1] - c[1], cam[2] - c[2]];
                let dk: f64 = (0..3).map(|i| (f64::from(k[i]) - key[i]).abs()).sum();
                dot(d, d).sqrt() > 400.0 || dk > 2e-3
            });
            if moved || self.shadow_age >= s.shadow_every {
                rebuild_shadow = true;
                self.shadow_centre = Some((cam, key.map(|c| c as f32)));
                self.shadow_age = 0;
            }
        }
        if rebuild_shadow {
            let (r, u) = across(key);
            let along = dot(cam, key);
            let centre = [0, 1, 2].map(|i| cam[i] - key[i] * along);
            // The map's plane passes through `centre`, across the light; a point's depth is how far
            // along the light's travel it is from the plane `lift` towards the light.
            self.geometry.sm_o = f4(centre, SHADOW_HALF);
            self.geometry.sm_r = f4(r, 0.0);
            self.geometry.sm_u = f4(u, 0.0);
            self.geometry.sm_d = f4(key.map(|c| -c), SHADOW_LIFT);
        }
        let had_prev = self.prev.is_some();
        let prev = self
            .prev
            .take()
            .unwrap_or_else(|| basis(&view.camera, scale));
        let now = basis(&view.camera, scale);
        let wind = [WIND[0], WIND[1], WIND[2], 0.0];
        let flags = u32::from(s.counters)
            | (u32::from(s.temporal && had_prev) << 1)
            | (u32::from(s.shadows) << 2)
            | (u32::from(s.truth) << 3);
        let uniform = CloudUniform {
            cam: [now.cam[0], now.cam[1], now.cam[2], s.time_s],
            key_dir: [
                view.key_dir[0],
                view.key_dir[1],
                view.key_dir[2],
                ground as f32,
            ],
            key_rad: [
                view.key_radiance[0],
                view.key_radiance[1],
                view.key_radiance[2],
                f32::from(view.key_is_moon),
            ],
            sizes: [low.0, low.1, full.0, full.1],
            cfg: [
                match s.regime {
                    Regime::A => 1,
                    _ => 2,
                },
                s.octaves.clamp(1, 4),
                u32::from(s.grid),
                flags,
            ],
            run: [
                self.frame,
                block,
                u32::from(s.grid && self.grid_valid || rebuild_grid),
                s.light_steps.clamp(1, 8),
            ],
            march: [
                s.near_steps as f32,
                s.step_growth,
                s.detail_range_m,
                s.impostor_m,
            ],
            layer0: lay[0],
            layer0b: lay[1],
            layer1: lay[2],
            layer1b: lay[3],
            wind,
            grid_o: self.geometry.grid_o,
            grid_e: self.geometry.grid_e,
            grid_n: self.geometry.grid_n,
            grid_u: self.geometry.grid_u,
            grid_dim: [
                GRID_DIM[0] as f32,
                GRID_DIM[1] as f32,
                GRID_DIM[2] as f32,
                0.0,
            ],
            sm_o: self.geometry.sm_o,
            sm_r: self.geometry.sm_r,
            sm_u: self.geometry.sm_u,
            sm_d: self.geometry.sm_d,
            prev_cam: prev.cam,
            prev_right: prev.right,
            prev_up: prev.up,
            prev_fwd: prev.fwd,
            extra: [
                f32::from_bits(self.ref_extra[0]),
                f32::from_bits(self.ref_extra[1]),
                f32::from_bits(self.ref_extra[2]),
                0.0,
            ],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        self.prev = Some(now);
        if s.counters {
            encoder.clear_buffer(&self.counters, 0, None);
        }
        // The noise, once.
        if !self.noise_made {
            self.noise_made = true;
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cloud noise"),
                layout: &self.noise_kernel.layout,
                entries: &[view_entry(30, &self.noise.view)],
            });
            let mut pass = profiler.compute_pass(encoder, "cloud_noise");
            pass.set_pipeline(&self.noise_kernel.pipeline);
            pass.set_bind_group(1, &group, &[]);
            let g = NOISE_SIZE.div_ceil(4);
            pass.dispatch_workgroups(g, g, g);
        }
        if rebuild_grid {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cloud grid"),
                layout: &self.grid_kernel.layout,
                entries: &[
                    buffer_entry(2, &self.uniform),
                    view_entry(21, &self.noise.view),
                    wgpu::BindGroupEntry {
                        binding: 22,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    view_entry(24, &self.grid.view),
                ],
            });
            let mut pass = profiler.compute_pass(encoder, "cloud_grid");
            pass.set_pipeline(&self.grid_kernel.pipeline);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups(
                GRID_DIM[0].div_ceil(4),
                GRID_DIM[1].div_ceil(4),
                GRID_DIM[2].div_ceil(4),
            );
            self.grid_valid = true;
        }
        if rebuild_shadow {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cloud shadow"),
                layout: &self.shadow_kernel.layout,
                entries: &[
                    buffer_entry(2, &self.uniform),
                    view_entry(21, &self.noise.view),
                    wgpu::BindGroupEntry {
                        binding: 22,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    view_entry(26, &self.shadow.view),
                ],
            });
            let mut pass = profiler.compute_pass(encoder, "cloud_shadow");
            pass.set_pipeline(&self.shadow_kernel.pipeline);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups(SHADOW_SIZE.div_ceil(8), SHADOW_SIZE.div_ceil(8), 1);
        }
        let _ = camera_buffer;
    }

    /// The cloud shadow on the sun's weight at each hit, after `shadows`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_shadows(
        &self,
        device: &wgpu::Device,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        camera_buffer: &wgpu::Buffer,
        gbuffer: &Plane,
        sun_weights: &Plane,
        size: (u32, u32),
    ) {
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud shadow apply"),
            layout: &self.apply_kernel.layout,
            entries: &[
                buffer_entry(0, camera_buffer),
                buffer_entry(2, &self.uniform),
                view_entry(3, &gbuffer.view),
                view_entry(27, &self.shadow.view),
                wgpu::BindGroupEntry {
                    binding: 22,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                view_entry(28, &sun_weights.view),
            ],
        });
        let mut pass = profiler.compute_pass(encoder, "cloud_shadow_apply");
        pass.set_pipeline(&self.apply_kernel.pipeline);
        pass.set_bind_group(1, &group, &[]);
        pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
    }

    /// The march, its history and the composite over `lit_hdr` (which gets the result).
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        atmosphere: &AtmosphereTables,
        camera_buffer: &wgpu::Buffer,
        gbuffer: &Plane,
        lit_hdr: &Plane,
    ) {
        let Some(z) = &self.sized else { return };
        let (low, full) = (z.low, z.full);
        let (cur_i, hist_i) = (self.which, 1 - self.which);
        // History: read the one the last frame wrote, write the other.
        let hist_in = cur_i;
        let hist_out = hist_i;
        let sampler = wgpu::BindGroupEntry {
            binding: 22,
            resource: wgpu::BindingResource::Sampler(&self.sampler),
        };
        {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("clouds march"),
                layout: &self.march_kernel.layout,
                entries: &[
                    buffer_entry(0, camera_buffer),
                    buffer_entry(2, &self.uniform),
                    view_entry(3, &gbuffer.view),
                    view_entry(6, &z.cur.view),
                    view_entry(7, &z.cur_aux.view),
                    view_entry(21, &self.noise.view),
                    sampler.clone(),
                    buffer_entry(23, &self.counters),
                    view_entry(25, &self.grid.view),
                ]
                .into_iter()
                .chain(atmosphere.entries())
                .collect::<Vec<_>>(),
            });
            let mut pass = profiler.compute_pass(encoder, "clouds");
            pass.set_pipeline(&self.march_kernel.pipeline);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups(low.0.div_ceil(8), low.1.div_ceil(8), 1);
        }
        {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("clouds temporal"),
                layout: &self.resolve_kernel.layout,
                entries: &[
                    buffer_entry(0, camera_buffer),
                    buffer_entry(2, &self.uniform),
                    view_entry(8, &z.hist[hist_in].view),
                    view_entry(9, &z.hist_aux[hist_in].view),
                    view_entry(10, &z.hist[hist_out].view),
                    view_entry(18, &z.hist_aux[hist_out].view),
                    view_entry(19, &z.cur.view),
                    view_entry(20, &z.cur_aux.view),
                    buffer_entry(23, &self.counters),
                ],
            });
            let mut pass = profiler.compute_pass(encoder, "clouds_temporal");
            pass.set_pipeline(&self.resolve_kernel.pipeline);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups(low.0.div_ceil(8), low.1.div_ceil(8), 1);
        }
        {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("clouds composite"),
                layout: &self.composite_kernel.layout,
                entries: &[
                    buffer_entry(0, camera_buffer),
                    buffer_entry(2, &self.uniform),
                    view_entry(3, &gbuffer.view),
                    view_entry(4, &lit_hdr.view),
                    view_entry(5, &z.out.view),
                    view_entry(8, &z.hist[hist_out].view),
                    view_entry(9, &z.hist_aux[hist_out].view),
                    view_entry(27, &self.shadow.view),
                    sampler,
                ],
            });
            let mut pass = profiler.compute_pass(encoder, "clouds_composite");
            pass.set_pipeline(&self.composite_kernel.pipeline);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups(full.0.div_ceil(8), full.1.div_ceil(8), 1);
        }
        // The result goes back over the lit image, which post reads.
        encoder.copy_texture_to_texture(
            z.out.texture.as_image_copy(),
            lit_hdr.texture.as_image_copy(),
            wgpu::Extent3d {
                width: full.0,
                height: full.1,
                depth_or_array_layers: 1,
            },
        );
        self.which = hist_out;
        self.frame = self.frame.wrapping_add(1);
    }

    /// What the Reference's next batch is: the index of its first sample, how many it takes, and
    /// the total after it. Set before [`Clouds::prepare`] writes the uniform.
    pub fn set_reference_batch(&mut self, first: u32, samples: u32, total: u32) {
        self.ref_extra = [first, samples, total];
    }

    /// The Reference's clouds: `samples` more per pixel into the accumulator (reset when the batch
    /// is the first), then the composite over `surface` (the Reference's own mean) into an image of
    /// its own, which the display transform reads in place of `surface`.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_reference(
        &mut self,
        device: &wgpu::Device,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        atmosphere: &AtmosphereTables,
        camera_buffer: &wgpu::Buffer,
        gbuffer: &Plane,
        surface: &Plane,
        size: (u32, u32),
    ) {
        if self.reference.as_ref().is_none_or(|r| r.size != size) {
            self.reference = Some(RefTargets {
                size,
                acc: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("cloud reference accumulation"),
                    size: u64::from(size.0) * u64::from(size.1) * 16,
                    usage: wgpu::BufferUsages::STORAGE,
                    mapped_at_creation: false,
                }),
                out: Plane::new(
                    device,
                    "cloud reference image",
                    size,
                    wgpu::TextureFormat::Rgba16Float,
                ),
            });
        }
        let r = self.reference.as_ref().unwrap();
        {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cloud reference"),
                layout: &self.ref_kernel.layout,
                entries: &[
                    buffer_entry(0, camera_buffer),
                    buffer_entry(2, &self.uniform),
                    view_entry(3, &gbuffer.view),
                    view_entry(21, &self.noise.view),
                    wgpu::BindGroupEntry {
                        binding: 22,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    buffer_entry(23, &self.counters),
                    buffer_entry(32, &r.acc),
                ]
                .into_iter()
                .chain(atmosphere.entries())
                .collect::<Vec<_>>(),
            });
            let mut pass = profiler.compute_pass(encoder, "ref_clouds");
            pass.set_pipeline(&self.ref_kernel.pipeline);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
        }
        {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cloud reference composite"),
                layout: &self.ref_comp_kernel.layout,
                entries: &[
                    buffer_entry(2, &self.uniform),
                    buffer_entry(33, &r.acc),
                    view_entry(34, &surface.view),
                    view_entry(35, &r.out.view),
                ],
            });
            let mut pass = profiler.compute_pass(encoder, "ref_clouds_composite");
            pass.set_pipeline(&self.ref_comp_kernel.pipeline);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
        }
        self.ref_ready = true;
    }

    /// The Reference's image with the clouds in it, once a batch has made one.
    pub fn reference_image(&self) -> Option<&Plane> {
        self.reference
            .as_ref()
            .filter(|_| self.ref_ready)
            .map(|r| &r.out)
    }

    /// Forgets the Reference's image (the clouds went off, or the view started over).
    pub fn forget_reference(&mut self) {
        self.ref_ready = false;
    }

    /// The bounce probe: `rays` cosine-weighted rays from each terrain hit of the G-buffer,
    /// ratio-tracked through the layers (see `ref_bounce`). Set the rays with
    /// [`Clouds::set_reference_batch`] (the second) before [`Clouds::prepare`].
    pub fn encode_bounce(
        &self,
        device: &wgpu::Device,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        camera_buffer: &wgpu::Buffer,
        gbuffer: &Plane,
        size: (u32, u32),
    ) {
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud bounce probe"),
            layout: &self.bounce_kernel.layout,
            entries: &[
                buffer_entry(0, camera_buffer),
                buffer_entry(2, &self.uniform),
                view_entry(3, &gbuffer.view),
                view_entry(21, &self.noise.view),
                wgpu::BindGroupEntry {
                    binding: 22,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                buffer_entry(23, &self.counters),
            ],
        });
        let mut pass = profiler.compute_pass(encoder, "ref_bounce");
        pass.set_pipeline(&self.bounce_kernel.pipeline);
        pass.set_bind_group(1, &group, &[]);
        pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
    }

    /// The counters of the last frame drawn with counting on.
    pub fn read_counters(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Counters {
        let encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let bytes = crate::read_buffer(device, queue, encoder, &self.counters, 32 * 4);
        let words: &[u32] = bytemuck::cast_slice(&bytes);
        let mut raw = [0u32; 32];
        raw.copy_from_slice(&words[..32]);
        Counters { raw }
    }

    /// The density and the optical depth to the key light at points (planet-centred metres):
    /// `[extinction with detail, optical depth towards the key, extinction without detail, 0]`.
    /// The uniform must have been written by a frame.
    pub fn probe(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        points: &[[f32; 4]],
    ) -> Vec<[f32; 4]> {
        if points.is_empty() {
            return Vec::new();
        }
        let input = wgpu::util::DeviceExt::create_buffer_init(
            device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("cloud probe in"),
                contents: bytemuck::cast_slice(points),
                usage: wgpu::BufferUsages::STORAGE,
            },
        );
        let size = (points.len() * 16) as u64;
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cloud probe out"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud probe"),
            layout: &self.probe_kernel.layout,
            entries: &[
                buffer_entry(2, &self.uniform),
                view_entry(21, &self.noise.view),
                wgpu::BindGroupEntry {
                    binding: 22,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                buffer_entry(23, &self.counters),
                view_entry(25, &self.grid.view),
                buffer_entry(29, &input),
                buffer_entry(31, &output),
            ],
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default()); // untimed
            pass.set_pipeline(&self.probe_kernel.pipeline);
            pass.set_bind_group(1, &group, &[]);
            pass.dispatch_workgroups((points.len() as u32).div_ceil(64), 1, 1);
        }
        let bytes = crate::read_buffer(device, queue, encoder, &output, size);
        bytemuck::cast_slice::<u8, [f32; 4]>(&bytes).to_vec()
    }

    /// Bytes of GPU memory the clouds hold: the noise, the grid, the shadow map and the images.
    pub fn bytes(&self) -> u64 {
        let noise = u64::from(NOISE_SIZE).pow(3) * 4;
        let grid = u64::from(GRID_DIM[0]) * u64::from(GRID_DIM[1]) * u64::from(GRID_DIM[2]) * 8;
        let shadow = u64::from(SHADOW_SIZE) * u64::from(SHADOW_SIZE) * 8;
        let sized = self.sized.as_ref().map_or(0, |z| {
            let low = u64::from(z.low.0) * u64::from(z.low.1);
            let full = u64::from(z.full.0) * u64::from(z.full.1);
            low * (8 + 8) * 2 + low * 8 * 2 + full * 8
        });
        noise + grid + shadow + sized
    }
}
