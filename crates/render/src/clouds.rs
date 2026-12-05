//! The Primary view's clouds (#335, slice 1a of `docs/clouds.md`; ADR 0013): a compute pass
//! between `shade` and `post` that marches the cloud layers from the camera to the G-buffer's hit
//! distance (or to infinity for the sky), at a fraction of the internal resolution, keeps a
//! temporal history of its own and composites `L = L_cloud + T_cloud * L_surface` over the lit
//! image.
//!
//! - **One timed pass, `clouds`**: the march, the history's resolve and the composite are three
//!   dispatches of one pass, so `passes[clouds]` in the bench's report is what the clouds cost a
//!   frame (the gate of `docs/clouds.md`, "The gates"). The tileable noise is made once, in a pass
//!   of its own (`cloud_noise`).
//! - **The floor tier only** ([`CloudTier::FLOOR`]): quarter resolution, one octave, no density
//!   cache, no shadow map. The shadow map is slice 1b, the cache and the controller 1c.
//! - **The Weather** ([`Weather`]) feeds the pass: a clear sky, or the Weather override (a regime, a
//!   cover, a wind and a held time). The seeded Weather of slice 3a comes in through the same
//!   [`WeatherOverride`] values: the pass does not know where they are from.
//! - **Primary only**: the Reference view draws no clouds until slice 4 (ADR 0005's table), and the
//!   convergence phase runs under [`Weather::Clear`], which draws nothing and runs no pass.
//! - It reads the G-buffer, the lit image and textures, so it is the same on the hardware and the
//!   compute backends.

use bytemuck::{Pod, Zeroable};

use crate::atmosphere::AtmosphereTables;
use crate::camera::Camera;
use crate::profiler::Profiler;
use crate::shaders;
use crate::tracer::{Plane, buffer_binding, buffer_entry, layout_entry, plane_entry};

/// The regimes the Weather picks from (`docs/clouds.md`, "The regimes and their altitudes"). The
/// altitudes are heights above sea level, which is the Planet's radius at the camera
/// ([`Tracer::set_ground_level`](crate::tracer::Tracer::set_ground_level)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Regime {
    /// A. Pastel cumulus, 0.6 to 1.8 km: the fair sky.
    #[default]
    Cumulus,
    /// B. A stratocumulus deck, 0.45 to 1.1 km, under cirrus at about 5 km.
    Deck,
    /// C. Towers with anvils, up to 6.5 km: storms and the tropics.
    Tower,
    /// D. A sea of clouds, below 0.9 km: dawn, valleys, cold coasts.
    Sea,
}

impl Regime {
    pub const ALL: [Regime; 4] = [Regime::Cumulus, Regime::Deck, Regime::Tower, Regime::Sea];

    /// The name the flags and the report use.
    pub fn name(self) -> &'static str {
        match self {
            Regime::Cumulus => "cumulus",
            Regime::Deck => "deck",
            Regime::Tower => "tower",
            Regime::Sea => "sea",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.name() == name)
    }

    /// The cover (0 to 1) the regime has unless an override says another: broken cumulus, a thick
    /// deck, sparse towers, a full sea.
    pub fn default_cover(self) -> f32 {
        match self {
            Regime::Cumulus => 0.42,
            Regime::Deck => 0.72,
            Regime::Tower => 0.28,
            Regime::Sea => 0.85,
        }
    }

    /// The next regime in [`Regime::ALL`], round to the first: the debug key's step.
    pub fn next(self) -> Self {
        let at = Self::ALL.iter().position(|&r| r == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }
}

/// What the Weather says of the sky over the camera, for the cloud pass: the Weather override of
/// `docs/clouds.md` ("Testing"), and the interface slice 3a feeds from the seeded Weather.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherOverride {
    pub regime: Regime,
    /// Cover, 0 (nothing) to 1 (everywhere); [`Regime::default_cover`] is the regime's own.
    pub cover: f32,
    /// The wind's velocity in metres a second, in the Planet's frame: the clouds drift with it.
    pub wind: [f32; 3],
    /// The Weather's time in seconds, which the drift is of. A test or a golden holds it; the
    /// game steps it with the World clock.
    pub time_s: f32,
}

impl WeatherOverride {
    /// The wind the clouds drift with unless another is set: a light breeze (7 and 3.5 m/s).
    pub const BREEZE: [f32; 3] = [7.0, 0.0, 3.5];

    /// `regime` at its own cover, in a light breeze, at time 0.
    pub fn new(regime: Regime) -> Self {
        Self {
            regime,
            cover: regime.default_cover(),
            wind: Self::BREEZE,
            time_s: 0.0,
        }
    }

    /// The same regime with its cover set (clamped to 0..1).
    pub fn with_cover(mut self, cover: f32) -> Self {
        self.cover = cover.clamp(0.0, 1.0);
        self
    }

    pub fn with_wind(mut self, wind: [f32; 3]) -> Self {
        self.wind = wind;
        self
    }

    pub fn at_time(mut self, time_s: f32) -> Self {
        self.time_s = time_s;
        self
    }
}

/// The sky the Primary view draws clouds of.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Weather {
    /// No clouds: the pass does not run and the frame is what it was before the clouds (the
    /// clear-sky switch, and what the convergence phase and the existing goldens run under).
    #[default]
    Clear,
    /// The Weather override's values.
    Override(WeatherOverride),
}

impl Weather {
    pub fn is_clear(&self) -> bool {
        matches!(self, Weather::Clear)
    }
}

/// How much the cloud pass does: the knobs that the controller of slice 1c will turn
/// (`docs/clouds.md`, "Scaling"). This slice has the floor, and the steps of the march scaled
/// from the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloudTier {
    /// The march is of one pixel of each `block` x `block` of the internal image: 4 is quarter
    /// resolution (a sixteenth of the pixels), 2 half.
    pub block: u32,
    /// Octaves of the light's multiple scattering and of the density's erosion.
    pub octaves: u32,
    /// Whether the light's density marches read a cache (slice 1c) and not the function. Off.
    pub density_cache: bool,
    /// Whether the Beer shadow map is filled and read (slice 1b). Off.
    pub shadow_map: bool,
    /// The most steps of the march on a ray's segment of one layer.
    pub near_steps: u32,
    /// Samples of the march toward the key light, at most 8.
    pub light_steps: u32,
}

impl CloudTier {
    /// The floor (`docs/clouds.md`, "Scaling"): quarter resolution, one octave, no density cache, no
    /// shadow map, and the lightest march (the spike's low-end settings). Goldens and tests pin it.
    pub const FLOOR: CloudTier = CloudTier {
        block: 4,
        octaves: 1,
        density_cache: false,
        shadow_map: false,
        near_steps: 40,
        light_steps: 4,
    };

    /// The most that this slice's march does: the steps of the spike's default profile. Resolution,
    /// octaves, the cache and the shadow map stay at the floor until slices 1b and 1c.
    pub const CEILING: CloudTier = CloudTier {
        near_steps: 64,
        light_steps: 6,
        ..Self::FLOOR
    };

    /// The tier for a machine, from `machine::profile()`'s: the floor on the low end (the low-end
    /// profile, or an adapter with no ray queries, which is the compute tracer's class of GPU),
    /// and the ceiling on a machine that has hardware ray queries and more than the low end's
    /// threads. The controller that steps between them by the measured time of the pass is slice
    /// 1c's; this reads what the profile knows today (it has no video memory's figure yet).
    pub fn for_machine(profile: &machine::Profile) -> CloudTier {
        if profile.is_low_end() || !profile.ray_queries {
            Self::FLOOR
        } else {
            Self::CEILING
        }
    }
}

impl Default for CloudTier {
    fn default() -> Self {
        Self::FLOOR
    }
}

/// What a frame needs to know of the view, set by the tracer before it draws.
#[derive(Clone, Copy, Debug)]
pub struct CloudView {
    pub camera: Camera,
    /// The unit vector towards the key light, and its radiance (see `KeyLight`).
    pub key_dir: [f32; 3],
    pub key_radiance: [f32; 3],
    pub key_is_moon: bool,
    /// The Planet's sea level radius in metres.
    pub planet_radius_m: f64,
    pub internal: (u32, u32),
}

/// Counters the pass keeps when asked: indexes into the counters buffer (the shader's `C_*`).
/// They cost atomics in the march, so a frame that counts is not a timed one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counters {
    pub raw: [u32; 16],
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
    pub const CLOUD_PIXELS: usize = 8;
    pub const HIST_NEW: usize = 9;
    /// The greatest marched radiance, as f32 bits (it is positive, so the integer order holds).
    pub const L_MAX: usize = 10;
    /// Marched pixels whose radiance was not finite or sane (dropped).
    pub const BAD: usize = 11;

    /// The mean steps of a ray that met a layer.
    pub fn steps_per_ray(&self) -> Option<f64> {
        (self.raw[Self::RAYS] > 0)
            .then(|| f64::from(self.raw[Self::STEPS]) / f64::from(self.raw[Self::RAYS]))
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct CloudUniform {
    cam: [f32; 4],
    key_dir: [f32; 4],
    key_rad: [f32; 4],
    sizes: [u32; 4],
    cfg: [u32; 4],
    run: [u32; 4],
    march: [f32; 4],
    layer0: [f32; 4],
    layer0b: [f32; 4],
    layer1: [f32; 4],
    layer1b: [f32; 4],
    wind: [f32; 4],
    prev_cam: [f32; 4],
    prev_right: [f32; 4],
    prev_up: [f32; 4],
    prev_fwd: [f32; 4],
}

const NOISE_SIZE: u32 = 64;
/// Extinction per metre where the density is 1.
const EXTINCTION: f32 = 0.02;
/// Words of the counters buffer.
const COUNTER_WORDS: usize = 16;

/// A layer: `(base, top, cover, kind)` and `(scale, cell, 0, 0)`, in metres above sea level.
type LayerRow = ([f32; 4], [f32; 4]);

/// The regime's layers, and how many there are (`docs/clouds.md`, "The regimes and their
/// altitudes"). The second layer of a deck is its cirrus.
fn layers(regime: Regime, cover: f32) -> ([LayerRow; 2], u32) {
    let none = ([0.0; 4], [0.0; 4]);
    match regime {
        Regime::Cumulus => (
            [
                ([600.0, 1800.0, cover, 0.0], [EXTINCTION, 3000.0, 0.0, 0.0]),
                none,
            ],
            1,
        ),
        Regime::Deck => (
            [
                ([450.0, 1100.0, cover, 1.0], [EXTINCTION, 2200.0, 0.0, 0.0]),
                ([5000.0, 5700.0, 0.55, 2.0], [0.004, 6000.0, 0.0, 0.0]),
            ],
            2,
        ),
        Regime::Tower => (
            [
                ([600.0, 6500.0, cover, 3.0], [EXTINCTION, 5000.0, 0.0, 0.0]),
                none,
            ],
            1,
        ),
        Regime::Sea => (
            [
                ([0.0, 900.0, cover, 4.0], [EXTINCTION, 1500.0, 0.0, 0.0]),
                none,
            ],
            1,
        ),
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn f4(v: [f32; 3], w: f32) -> [f32; 4] {
    [v[0], v[1], v[2], w]
}

/// What the Planet-centred frame of the camera is, for the shaders.
#[derive(Clone, Copy)]
struct Basis {
    right: [f32; 4],
    up: [f32; 4],
    fwd: [f32; 4],
    cam: [f32; 4],
}

fn basis(camera: &Camera) -> Basis {
    let u = camera.uniform();
    let metres = brick_store::VOXELS_PER_METRE;
    let p = camera.position;
    debug_assert!(dot(p, p).is_finite());
    Basis {
        right: u.right,
        up: u.up,
        fwd: [u.forward[0], u.forward[1], u.forward[2], u.params[0]],
        cam: [
            (p[0] / metres) as f32,
            (p[1] / metres) as f32,
            (p[2] / metres) as f32,
            0.0,
        ],
    }
}

/// A layout entry for a 2D texture that the kernel reads with `textureLoad`.
fn tex2(binding: u32) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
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

fn store(
    binding: u32,
    format: wgpu::TextureFormat,
    dim: wgpu::TextureViewDimension,
) -> wgpu::BindGroupLayoutEntry {
    layout_entry(
        binding,
        wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format,
            view_dimension: dim,
        },
    )
}

fn store2(binding: u32, format: wgpu::TextureFormat) -> wgpu::BindGroupLayoutEntry {
    store(binding, format, wgpu::TextureViewDimension::D2)
}

fn uni(binding: u32) -> wgpu::BindGroupLayoutEntry {
    layout_entry(binding, buffer_binding(wgpu::BufferBindingType::Uniform))
}

fn view_entry(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}

/// One kernel: its layout and pipeline. Group 0 (the Planet's) is empty: no kernel here walks it.
struct Kernel {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

impl Kernel {
    fn new(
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

/// The images that depend on the sizes: the march's, the history's two and the composite's.
struct Targets {
    low: (u32, u32),
    full: (u32, u32),
    cur: Plane,
    cur_aux: Plane,
    hist: [Plane; 2],
    hist_aux: [Plane; 2],
    out: Plane,
}

/// The cloud pass's GPU state: kernels, the noise, the history and the images.
pub struct Clouds {
    noise_kernel: Kernel,
    march_kernel: Kernel,
    resolve_kernel: Kernel,
    composite_kernel: Kernel,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    counters: wgpu::Buffer,
    noise: wgpu::TextureView,
    noise_made: bool,
    sized: Option<Targets>,
    /// The history image that the last frame wrote.
    which: usize,
    frame: u32,
    prev: Option<Basis>,
    last: Option<(Regime, u32, u32)>,
}

impl Clouds {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("clouds"),
            source: wgpu::ShaderSource::Wgsl(shaders::CLOUDS.into()),
        });
        let rgba16 = wgpu::TextureFormat::Rgba16Float;
        let rg32 = wgpu::TextureFormat::Rg32Float;
        let with_atmosphere = |mut entries: Vec<wgpu::BindGroupLayoutEntry>| {
            entries.extend(AtmosphereTables::layout_entries());
            entries
        };
        let sampler_entry = layout_entry(
            22,
            wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        );
        let counters_entry = layout_entry(
            26,
            buffer_binding(wgpu::BufferBindingType::Storage { read_only: false }),
        );
        let noise_kernel = Kernel::new(
            device,
            &module,
            "noise_init",
            &[store(
                30,
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureViewDimension::D3,
            )],
        );
        let march_kernel = Kernel::new(
            device,
            &module,
            "march_pass",
            &with_atmosphere(vec![
                uni(0),
                uni(2),
                uni(24),
                uint2(5),
                store2(6, rgba16),
                store2(7, rg32),
                tex3(21),
                sampler_entry,
                counters_entry,
            ]),
        );
        let resolve_kernel = Kernel::new(
            device,
            &module,
            "resolve_pass",
            &[
                uni(0),
                uni(24),
                tex2(8),
                tex2(9),
                store2(10, rgba16),
                store2(18, rg32),
                tex2(19),
                tex2(20),
                counters_entry,
            ],
        );
        let composite_kernel = Kernel::new(
            device,
            &module,
            "composite_pass",
            &[
                store2(1, rgba16),
                uni(24),
                uint2(5),
                tex2(25),
                tex2(8),
                tex2(9),
            ],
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
            size: (COUNTER_WORDS * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let noise = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("cloud noise"),
                size: wgpu::Extent3d {
                    width: NOISE_SIZE,
                    height: NOISE_SIZE,
                    depth_or_array_layers: NOISE_SIZE,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            noise_kernel,
            march_kernel,
            resolve_kernel,
            composite_kernel,
            uniform,
            sampler,
            counters,
            noise,
            noise_made: false,
            sized: None,
            which: 0,
            frame: 0,
            prev: None,
            last: None,
        }
    }

    /// Starts the cloud's own history over (a new regime, a jump of the camera).
    pub fn reset_history(&mut self) {
        self.prev = None;
    }

    /// Records the pass over `lit_hdr` (which gets the result) for a frame of `view` under `weather`
    /// at `tier`: the noise once (`cloud_noise`), then the one timed pass `clouds`. The uniform is
    /// written now, so the frame must be submitted before the next is encoded. `frame_buffer` and
    /// `camera_buffer` are the tracer's.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        view: &CloudView,
        weather: &WeatherOverride,
        tier: &CloudTier,
        count: bool,
        atmosphere: &AtmosphereTables,
        camera_buffer: &wgpu::Buffer,
        frame_buffer: &wgpu::Buffer,
        gbuffer: &Plane,
        lit_hdr: &Plane,
    ) {
        let full = view.internal;
        let block = tier.block.clamp(2, 4);
        let low = (full.0.div_ceil(block), full.1.div_ceil(block));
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
        // A regime or a size of the march that changes is another sky: the history of the old one
        // is not carried into it.
        let key = (weather.regime, block, tier.octaves);
        if self.last != Some(key) {
            self.last = Some(key);
            self.prev = None;
        }
        let (lay, count_layers) = layers(weather.regime, weather.cover);
        let had_prev = self.prev.is_some();
        let now = basis(&view.camera);
        let prev = self.prev.unwrap_or(now);
        let flags = u32::from(count) | (u32::from(had_prev) << 1);
        let uniform = CloudUniform {
            cam: [now.cam[0], now.cam[1], now.cam[2], weather.time_s],
            key_dir: f4(view.key_dir, view.planet_radius_m as f32),
            key_rad: f4(view.key_radiance, f32::from(view.key_is_moon)),
            sizes: [low.0, low.1, full.0, full.1],
            cfg: [tier.octaves.clamp(1, 4), count_layers, flags, 0],
            run: [
                self.frame,
                block,
                tier.light_steps.clamp(1, 8),
                tier.near_steps.max(6),
            ],
            march: [0.016, 1500.0, 0.0, 0.0],
            layer0: lay[0].0,
            layer0b: lay[0].1,
            layer1: lay[1].0,
            layer1b: lay[1].1,
            wind: f4(weather.wind, 0.0),
            prev_cam: prev.cam,
            prev_right: prev.right,
            prev_up: prev.up,
            prev_fwd: prev.fwd,
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        self.prev = Some(now);
        if count {
            encoder.clear_buffer(&self.counters, 0, None);
        }
        let sampler = wgpu::BindGroupEntry {
            binding: 22,
            resource: wgpu::BindingResource::Sampler(&self.sampler),
        };
        // The noise, once.
        if !self.noise_made {
            self.noise_made = true;
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cloud noise"),
                layout: &self.noise_kernel.layout,
                entries: &[view_entry(30, &self.noise)],
            });
            let mut pass = profiler.compute_pass(encoder, "cloud_noise");
            pass.set_pipeline(&self.noise_kernel.pipeline);
            pass.set_bind_group(1, &group, &[]);
            let g = NOISE_SIZE.div_ceil(4);
            pass.dispatch_workgroups(g, g, g);
        }
        let z = self.sized.as_ref().expect("sized above");
        // The history: read the one the last frame wrote, write the other.
        let (hist_in, hist_out) = (self.which, 1 - self.which);
        let march = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clouds march"),
            layout: &self.march_kernel.layout,
            entries: &[
                buffer_entry(0, camera_buffer),
                buffer_entry(2, frame_buffer),
                buffer_entry(24, &self.uniform),
                plane_entry(5, gbuffer),
                plane_entry(6, &z.cur),
                plane_entry(7, &z.cur_aux),
                view_entry(21, &self.noise),
                sampler,
                buffer_entry(26, &self.counters),
            ]
            .into_iter()
            .chain(atmosphere.entries())
            .collect::<Vec<_>>(),
        });
        let resolve = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clouds temporal"),
            layout: &self.resolve_kernel.layout,
            entries: &[
                buffer_entry(0, camera_buffer),
                buffer_entry(24, &self.uniform),
                plane_entry(8, &z.hist[hist_in]),
                plane_entry(9, &z.hist_aux[hist_in]),
                plane_entry(10, &z.hist[hist_out]),
                plane_entry(18, &z.hist_aux[hist_out]),
                plane_entry(19, &z.cur),
                plane_entry(20, &z.cur_aux),
                buffer_entry(26, &self.counters),
            ],
        });
        let composite = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clouds composite"),
            layout: &self.composite_kernel.layout,
            entries: &[
                plane_entry(1, &z.out),
                buffer_entry(24, &self.uniform),
                plane_entry(5, gbuffer),
                plane_entry(25, lit_hdr),
                plane_entry(8, &z.hist[hist_out]),
                plane_entry(9, &z.hist_aux[hist_out]),
            ],
        });
        {
            let mut pass = profiler.compute_pass(encoder, "clouds");
            pass.set_pipeline(&self.march_kernel.pipeline);
            pass.set_bind_group(1, &march, &[]);
            pass.dispatch_workgroups(low.0.div_ceil(8), low.1.div_ceil(8), 1);
            pass.set_pipeline(&self.resolve_kernel.pipeline);
            pass.set_bind_group(1, &resolve, &[]);
            pass.dispatch_workgroups(low.0.div_ceil(8), low.1.div_ceil(8), 1);
            pass.set_pipeline(&self.composite_kernel.pipeline);
            pass.set_bind_group(1, &composite, &[]);
            pass.dispatch_workgroups(full.0.div_ceil(8), full.1.div_ceil(8), 1);
        }
        // The result goes back over the lit image, which `post` reads.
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

    /// The counters of the last frame drawn with counting on.
    pub fn read_counters(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Counters {
        let encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let bytes = crate::read_buffer(
            device,
            queue,
            encoder,
            &self.counters,
            (COUNTER_WORDS * 4) as u64,
        );
        let words: &[u32] = bytemuck::cast_slice(&bytes);
        let mut raw = [0u32; COUNTER_WORDS];
        raw.copy_from_slice(&words[..COUNTER_WORDS]);
        Counters { raw }
    }

    /// Bytes of GPU memory the clouds hold: the noise and the images.
    pub fn bytes(&self) -> u64 {
        let noise = u64::from(NOISE_SIZE).pow(3) * 4;
        let sized = self.sized.as_ref().map_or(0, |z| {
            let low = u64::from(z.low.0) * u64::from(z.low.1);
            let full = u64::from(z.full.0) * u64::from(z.full.1);
            low * (8 + 8) * 2 + low * 8 * 2 + full * 8
        });
        noise + sized
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_floor_is_quarter_resolution_one_octave_no_cache_and_no_shadow_map() {
        let floor = CloudTier::FLOOR;
        assert_eq!(floor.block, 4);
        assert_eq!(floor.octaves, 1);
        assert!(!floor.density_cache && !floor.shadow_map);
    }

    #[test]
    fn the_march_scales_with_the_machine_between_a_floor_and_a_ceiling() {
        let big = machine::Profile {
            threads: 16,
            memory: 32 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        };
        // The low-end profile, and a big machine pinned to it, run the floor; a machine without ray
        // queries, whatever its threads, does too.
        assert_eq!(
            CloudTier::for_machine(&machine::Profile::LOW_END),
            CloudTier::FLOOR
        );
        assert_eq!(
            CloudTier::for_machine(&big.limited_to(machine::Profile::LOW_END)),
            CloudTier::FLOOR
        );
        assert_eq!(
            CloudTier::for_machine(&machine::Profile {
                ray_queries: false,
                ..big
            }),
            CloudTier::FLOOR
        );
        // A big one with ray queries runs the ceiling, which does more of the same march and no
        // more of the other knobs (slices 1b and 1c).
        let ceiling = CloudTier::for_machine(&big);
        assert_eq!(ceiling, CloudTier::CEILING);
        assert!(ceiling.near_steps > CloudTier::FLOOR.near_steps);
        assert!(ceiling.light_steps > CloudTier::FLOOR.light_steps);
        assert!(ceiling.light_steps <= 8);
        assert_eq!((ceiling.block, ceiling.octaves), (4, 1));
    }

    #[test]
    fn each_regime_has_layers_over_the_altitudes_of_the_spec() {
        for regime in Regime::ALL {
            let (lay, count) = layers(regime, regime.default_cover());
            assert!((1..=2).contains(&count));
            for (row, _) in &lay[..count as usize] {
                assert!(row[0] >= 0.0 && row[1] > row[0], "{regime:?}: {row:?}");
            }
        }
        let (cumulus, _) = layers(Regime::Cumulus, 0.4);
        assert_eq!((cumulus[0].0[0], cumulus[0].0[1]), (600.0, 1800.0));
        let (deck, count) = layers(Regime::Deck, 0.7);
        assert_eq!(
            (count, deck[0].0[0], deck[0].0[1], deck[1].0[0]),
            (2, 450.0, 1100.0, 5000.0)
        );
        let (tower, _) = layers(Regime::Tower, 0.3);
        assert_eq!(tower[0].0[1], 6500.0);
        let (sea, _) = layers(Regime::Sea, 0.8);
        assert_eq!(sea[0].0[1], 900.0);
    }

    #[test]
    fn the_regimes_have_names_that_round_trip() {
        for regime in Regime::ALL {
            assert_eq!(Regime::from_name(regime.name()), Some(regime));
        }
        assert_eq!(Regime::from_name("fog"), None);
        assert_eq!(Regime::Sea.next(), Regime::Cumulus);
    }

    #[test]
    fn the_shader_converts_voxels_to_metres_as_the_store_does() {
        let line = format!(
            "const AIR_VOXELS_PER_METRE = {:.1};",
            brick_store::VOXELS_PER_METRE
        );
        assert!(
            include_str!("shaders/atmosphere_model.wgsl").contains(&line)
                || include_str!("shaders/sky.wgsl").contains(&line)
        );
    }
}
