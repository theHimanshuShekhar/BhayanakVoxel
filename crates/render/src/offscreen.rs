//! Rendering without a window, into a texture that is read back: for tests and tools.

use crate::camera::Camera;
use crate::capture::{Capture, Capturer};
use crate::composite::Composite;
use crate::daylight::{DaySky, LocalFrame, Night};
use crate::debug_view::DebugView;
use crate::paging::ScenePaging;
use crate::profiler::Profiler;
use crate::reference::{Hit, Ray};
use crate::scene::{Scene, SceneUpdate};
use crate::still::Plan;
use crate::sun::Sun;
use crate::timing::Timings;
use crate::tracer::{Plane, ReferenceOptions, Target, Tracer};
use crate::upscale::Resolution;
use crate::{
    MEAN_TEXEL_BYTES, ReferenceExposure, ReferenceMean, Result, RtBackend, RtChoice,
    finish_and_read, request_gpu_for, shared_instance, staging_buffer,
};

/// A half-precision float's value.
pub(crate) fn half_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let (exponent, fraction) = (i32::from((bits >> 10) & 0x1f), f32::from(bits & 0x3ff));
    match exponent {
        0 => sign * fraction * 2f32.powi(-24),
        31 if fraction == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        _ => sign * (1.0 + fraction / 1024.0) * 2f32.powi(exponent - 15),
    }
}

/// Copies a `width` x `height` texture of `bytes` per texel to the CPU after the work in
/// `encoder`, tightly packed, rows from the top.
pub(crate) fn read_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mut encoder: wgpu::CommandEncoder,
    texture: &wgpu::Texture,
    (width, height): (u32, u32),
    bytes: u32,
) -> Vec<u8> {
    // All the slices of a 3D texture, one after another; a 2D texture has one.
    let layers = texture.depth_or_array_layers();
    // Rows in a texture-to-buffer copy start at multiples of 256 bytes.
    let row = (width * bytes).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let size = u64::from(row) * u64::from(height) * u64::from(layers);
    let staging = staging_buffer(device, size);
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: layers,
        },
    );
    let padded = finish_and_read(device, queue, encoder, &staging, size);
    let tight = (width * bytes) as usize;
    if tight == row as usize {
        return padded;
    }
    let mut rows = Vec::with_capacity(tight * height as usize * layers as usize);
    for r in padded.chunks(row as usize) {
        rows.extend_from_slice(&r[..tight]);
    }
    rows
}

/// A finished frame: tightly packed RGBA8, rows from the top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// What primary visibility wrote beside the image, at the traced resolution, rows from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct GBuffer {
    pub width: u32,
    pub height: u32,
    /// Distance along the ray to the first hit, in Voxels; negative where it hit nothing.
    pub depth: Vec<f32>,
    /// The first hit's face normal, a unit vector along an axis; zero where nothing was hit.
    pub normal: Vec<[f32; 3]>,
    /// The first hit's surface colour before it is lit, as RGBA8 like an [`Image`]; black where
    /// nothing was hit.
    pub albedo: Vec<u8>,
}

/// Which GPU and driver a device is on, for tools that report where they ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuInfo {
    pub name: String,
    /// `Discrete`, `Integrated`, `Virtual`, `Cpu` (software, such as lavapipe) or `Other`.
    pub device_type: String,
    pub driver: String,
    pub driver_info: String,
    pub backend: String,
}

/// What the CPU spent on the last [`Offscreen::update_scene`], by part: for finding out where a slow
/// frame's time went.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UpdateTimes {
    /// Queuing the writes to the scene's buffers (a copy into a staging belt's chunk each, recorded
    /// in an encoder), the new buffers of one that grew and the copies into them (`grow` in the
    /// bench's report), or for a rebuild making the new buffers and filling them.
    pub write: std::time::Duration,
    /// Sending them: the submit with no commands that follows (not made if flushing is off).
    pub flush: std::time::Duration,
    /// Of `write`, the host's time in the emitter index (what the update does to the list of lights).
    pub emitters: std::time::Duration,
    /// Of `write`, the host's time in the `Queue::submit` of the copies (a ring update's own
    /// command buffer), which is where a submit that the driver holds up behind earlier GPU work
    /// shows.
    pub submit: std::time::Duration,
    /// Of `submit`, the `Queue::submit` alone: the belt's finish and recall are the rest.
    pub queue_submit: std::time::Duration,
    /// Copies written to the staging belt: each is a copy on the GPU with a barrier of its own. 0
    /// for a rebuild.
    pub writes: u32,
}

/// The GPU's own time for the passes of one frame, from the timestamps the passes wrote (the
/// device's clock, not wall time).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuPasses {
    /// The primary pass and the upscale pass, in milliseconds each: None if the frame has no such
    /// time.
    pub primary_ms: Option<f64>,
    pub upscale_ms: Option<f64>,
    /// From the start of the frame's first pass to the end of its last, gaps between them included.
    pub total_ms: Option<f64>,
}

/// What the last [`Offscreen::draw_upscaled_timed`] spent, by part. The frame is over when the GPU
/// is done, which is `wait`; the CPU's share is `encode` and `submit`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DrawTimes {
    /// Making the commands: the passes' encoding, the timer queries' resolving, and finishing the
    /// command buffer.
    pub encode: std::time::Duration,
    /// How much of `encode` the hardware backend's acceleration structures took: the groups it
    /// builds as the draw follows the camera (the box pass, the BLAS builds, the TLAS's build and
    /// its submit), which the benchmark counts with the update of the scene, whichever call it
    /// is made in. Zero on the compute backend.
    pub hardware: std::time::Duration,
    /// `Queue::submit` of them.
    pub submit: std::time::Duration,
    /// Waiting for the GPU: the passes' times being read back, and then the device having nothing
    /// left to do. This is the GPU's time (the writes of the update before it, and the frame), and
    /// whatever else the GPU was doing.
    pub wait: std::time::Duration,
    /// What the GPU says its passes of **this frame** took (see [`Profiler::times_of_this_frame`]):
    /// None if the device has no timers, or this frame's own times did not come in; never an
    /// earlier frame's.
    pub gpu: Option<GpuPasses>,
}

/// What [`Offscreen::draw_frame`] drew.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameDrawn {
    /// What the still-frame policy said: Primary, or a batch of the Reference view and how far its
    /// fade is.
    pub plan: Plan,
    /// Samples in the reference image after the frame (0 after a Primary frame).
    pub samples: u32,
    /// The GPU's time for the Reference pass of this frame, in milliseconds: the whole batch.
    /// None for a Primary frame, or where the time did not come in or the device has no timers.
    pub reference_ms: Option<f64>,
    /// How long the frame took from the start of its encoding until the GPU was done, wall clock.
    pub wall: std::time::Duration,
}

/// The copy that a window does, to a texture that can be read back: see [`Offscreen::shown`].
struct Presenter {
    composite: Composite,
    texture: wgpu::Texture,
    group: wgpu::BindGroup,
}

/// The renderer with an image of its own instead of a window.
pub struct Offscreen {
    info: GpuInfo,
    rt: RtChoice,
    /// The adapter of `device`, for a second device on it ([`Offscreen::side_device`]).
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    tracer: Tracer,
    profiler: Profiler,
    target: Target,
    sun: Sun,
    /// The sun's azimuth, elevation and radius in the camera's local frame, if it follows the
    /// camera's up ([`Offscreen::set_local_sun`]); it replaces `sun` then.
    local_sun: Option<(f32, f32, f32)>,
    /// The sky of the world clock's time of day ([`Offscreen::set_day_sky`]), which replaces the sun
    /// above while there is one, and the frame that it is in (the camera's own if none is set).
    day_sky: Option<DaySky>,
    sky_frame: Option<LocalFrame>,
    /// The Moon body that drives the Moon's direction, size and phase, in place of the stand-in
    /// sky's moon (#405), when #398's Moon body is wired in.
    moon_body: Option<crate::daylight::MoonBody>,
    /// Whether `update_scene` sends its writes at once; see `set_flush_scene_updates`.
    flush_scene_updates: bool,
    last_update: UpdateTimes,
    last_draw: DrawTimes,
    last_passes: Vec<(String, f64)>,
    presenter: Option<Presenter>,
    /// How much of the Reference image the last present showed, for [`Offscreen::capture`].
    shown_fade: f32,
    capturer: Capturer,
}

impl Offscreen {
    /// Traces and presents at the same size. Needs a Vulkan device; CI and local tests use
    /// lavapipe.
    pub fn new(width: u32, height: u32, scene: &Scene) -> Result<Self> {
        Self::with_resolution(Resolution::native(width, height), scene)
    }

    /// Traces at `resolution.internal` and presents at `resolution.output`.
    pub fn with_resolution(resolution: Resolution, scene: &Scene) -> Result<Self> {
        Self::create(resolution, scene, true)
    }

    /// Like [`Offscreen::with_resolution`], with the ray backend `backend` (#50): the hardware one
    /// if the adapter can do ray queries, else the compute one, with no error ([`Offscreen::rt`]
    /// says which and why).
    pub fn with_backend(resolution: Resolution, scene: &Scene, backend: RtBackend) -> Result<Self> {
        Self::build_with(resolution, scene, true, None, false, backend, false)
    }

    /// [`Offscreen::with_backend`] with a forced brick page layout, for tests that force a tiny
    /// page size to make a small scene span several pages (#438). The scene must be laid out for
    /// the same or a smaller page (see [`Scene::new_with_page_words`]).
    #[doc(hidden)]
    pub fn with_paging(
        resolution: Resolution,
        scene: &Scene,
        backend: RtBackend,
        paging: ScenePaging,
    ) -> Result<Self> {
        Self::build_with_paging(
            resolution,
            scene,
            true,
            None,
            false,
            backend,
            false,
            Some(paging),
        )
    }

    /// [`Offscreen::with_backend`] on a device made as if the adapter had no ray queries, as on one
    /// that lacks them: a hardware `backend` falls back to compute. For testing that path, through
    /// the real device request, wherever the driver has them.
    pub fn without_ray_queries(
        resolution: Resolution,
        scene: &Scene,
        backend: RtBackend,
    ) -> Result<Self> {
        Self::build_with(resolution, scene, true, None, false, backend, true)
    }

    /// The device and queue that draw, for work that shares them (the tile height service, #562).
    pub fn device_and_queue(&self) -> (&wgpu::Device, &wgpu::Queue) {
        (&self.device, &self.queue)
    }

    /// [`crate::Renderer::side_device_maker`], for a run with no window: the bench takes the same
    /// path to the fill of ground as the game (#562).
    pub fn side_device_maker(
        &self,
    ) -> impl FnOnce() -> std::result::Result<crate::SideDevice, String> + Send + 'static {
        crate::side_device_maker(self.adapter.clone())
    }

    /// A new device and queue on the same adapter as the ones that draw, for work beside the frames
    /// (the fill service, #562): it takes none of the renderer's locks.
    pub fn side_device(&self) -> Result<(wgpu::Device, wgpu::Queue)> {
        crate::side_device(&self.adapter)
    }

    /// Which ray backend runs, and why not the one asked for if it is not.
    pub fn rt(&self) -> &RtChoice {
        &self.rt
    }

    /// The ray backend that the tracer itself was built for: what [`Offscreen::rt`] says, unless
    /// something rebuilt the tracer on another (a test that this is still the hardware backend after
    /// [`Offscreen::set_scene`] holds the window to it, #50).
    pub fn backend(&self) -> RtBackend {
        self.tracer.backend()
    }

    /// Every update of the hardware backend's acceleration structures since the last call, the
    /// first build included: what each rebuilt and cost. Empty on the compute backend.
    pub fn take_hardware_updates(&mut self) -> Vec<crate::hw::HwUpdate> {
        self.tracer.take_hardware_updates()
    }

    /// What the last update of the hardware backend's acceleration structures did and cost (a scene
    /// update, or the camera leaving the TLAS's frame): `None` on the compute backend.
    pub fn hardware_update(&self) -> Option<&crate::hw::HwUpdate> {
        self.tracer.hardware_update()
    }

    /// How many groups of the hardware backend's acceleration structures are stale and wait for
    /// a later update's budget (0 on the compute backend).
    pub fn hardware_pending(&self) -> usize {
        self.tracer.hardware_pending()
    }

    /// Whether the hardware backend times its builds apart when it waits (see
    /// [`crate::hw::HwScene::times_builds`]).
    pub fn hardware_times_builds(&self) -> bool {
        self.tracer.hardware_times_builds()
    }

    /// Builds every stale group of the hardware backend's acceleration structures at once,
    /// whatever the budget (a no-op on the compute backend).
    pub fn settle_hardware(&mut self) {
        self.tracer.settle_hardware(&self.device, &self.queue);
    }

    /// Follows the camera at `position` as a draw of frame `frame` does (see
    /// [`crate::hw::HwScene::follow`]): for tests that stand for the draws of a frame.
    pub fn follow_hardware(&mut self, frame: Option<u64>, position: [f64; 3]) {
        self.tracer
            .follow_hardware(&self.device, &self.queue, frame, position);
    }

    /// Sets the frames a group of the hardware backend that only lost may wait for its build.
    pub fn set_hardware_max_wait(&mut self, frames: u32) {
        self.tracer.set_hardware_max_wait(frames);
    }

    /// Changes how the hardware backend's BLASes are made of the scene's cells (`scene` is the one
    /// this was made for or updated to), and builds them all again (a no-op on compute).
    pub fn set_hardware_grouping(&mut self, scene: &Scene, grouping: crate::hw::Grouping) {
        self.tracer
            .set_hardware_grouping(&self.device, &self.queue, scene, grouping);
    }

    /// How the hardware backend's cells go into BLASes.
    pub fn hardware_grouping(&self) -> crate::hw::Grouping {
        self.tracer.hardware_grouping()
    }

    /// The instances of the hardware backend's TLAS (0 on the compute backend).
    pub fn hardware_instances(&self) -> u32 {
        self.tracer.hardware_instances()
    }

    /// Sets the most BLASes a frame of the hardware backend builds of the groups that may wait.
    pub fn set_hardware_blas_budget(&mut self, blas: u32) {
        self.tracer.set_hardware_blas_budget(blas);
    }

    /// Sets the most boxes an update of the hardware backend builds.
    pub fn set_hardware_budget(&mut self, boxes: u64) {
        self.tracer.set_hardware_budget(boxes);
    }

    /// Whether the hardware backend's updates wait for the GPU (so that their time is the
    /// builds' own; see [`crate::hw::HwScene::set_wait`]).
    pub fn set_hardware_wait(&mut self, wait: bool) {
        self.tracer.set_hardware_wait(wait);
    }

    /// The groups of the hardware backend that are built, and the boxes each was built from.
    pub fn hardware_groups(&self) -> std::collections::BTreeMap<crate::hw::GroupKey, u32> {
        self.tracer.hardware_groups()
    }

    /// The boxes of every built group of the hardware backend as the GPU has them (waits).
    pub fn hardware_boxes(&self) -> std::collections::BTreeMap<crate::hw::GroupKey, Vec<[u32; 8]>> {
        self.tracer.hardware_boxes(&self.device, &self.queue)
    }

    /// The boxes that the GPU makes for `jobs` (level, group, box count) from the scene it has,
    /// read back, on any backend: for the test that holds the box pass to
    /// [`crate::hw::group_prims`].
    pub fn box_pass_boxes(&self, jobs: &[(u8, [i32; 3], u32)]) -> Vec<Vec<[u32; 8]>> {
        self.tracer.box_pass_boxes(&self.device, &self.queue, jobs)
    }

    /// [`Offscreen::box_pass_boxes`] with `chunk` jobs to a dispatch.
    pub fn box_pass_boxes_chunked(
        &self,
        jobs: &[(u8, [i32; 3], u32)],
        chunk: usize,
    ) -> Vec<Vec<[u32; 8]>> {
        self.tracer
            .box_pass_boxes_chunked(&self.device, &self.queue, jobs, chunk)
    }

    /// Like [`Offscreen::with_resolution`], with the Reference view traced at the **output**
    /// resolution whatever Primary's scale is, as a window does (ADR 0005). The other
    /// constructors trace it at the traced resolution, which is what the bench's flight times.
    pub fn with_full_reference(resolution: Resolution, scene: &Scene) -> Result<Self> {
        Self::build(resolution, scene, true, None, true)
    }

    /// Like [`Offscreen::new`], on a device without timestamp queries, as on a GPU that lacks
    /// them: passes are not timed. For testing that path wherever the driver has them.
    pub fn without_timers(width: u32, height: u32, scene: &Scene) -> Result<Self> {
        Self::create(Resolution::native(width, height), scene, false)
    }

    /// Like [`Offscreen::new`], with the Material table `table` in place of the shipped one: for
    /// tests of lighting that need Materials of an albedo or an emission it does not have.
    pub fn with_materials(
        resolution: Resolution,
        scene: &Scene,
        table: &materials::MaterialTable,
    ) -> Result<Self> {
        Self::build(resolution, scene, true, Some(table), false)
    }

    fn create(resolution: Resolution, scene: &Scene, timers: bool) -> Result<Self> {
        Self::build(resolution, scene, timers, None, false)
    }

    fn build(
        resolution: Resolution,
        scene: &Scene,
        timers: bool,
        table: Option<&materials::MaterialTable>,
        full_reference: bool,
    ) -> Result<Self> {
        Self::build_with(
            resolution,
            scene,
            timers,
            table,
            full_reference,
            default_backend(),
            false,
        )
    }

    fn build_with(
        resolution: Resolution,
        scene: &Scene,
        timers: bool,
        table: Option<&materials::MaterialTable>,
        full_reference: bool,
        backend: RtBackend,
        hide_ray_queries: bool,
    ) -> Result<Self> {
        Self::build_with_paging(
            resolution,
            scene,
            timers,
            table,
            full_reference,
            backend,
            hide_ray_queries,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_with_paging(
        resolution: Resolution,
        scene: &Scene,
        timers: bool,
        table: Option<&materials::MaterialTable>,
        full_reference: bool,
        backend: RtBackend,
        hide_ray_queries: bool,
        paging: Option<ScenePaging>,
    ) -> Result<Self> {
        let (adapter, device, queue, rt, rt_device) =
            request_gpu_for(shared_instance(), None, timers, backend, hide_ray_queries)?;
        // A device that was made with fewer demands (the ray queries dropped, or the fewest, #271)
        // is not the one that was asked for: say so, with the reason, so that a bench run that
        // exits with no data on a machine like that explains itself.
        if let Some(note) = rt_device.note(backend) {
            eprintln!("bench device: {note}");
        }
        let info = adapter.get_info();
        let info = GpuInfo {
            name: info.name,
            device_type: format!("{:?}", info.device_type),
            driver: info.driver,
            driver_info: info.driver_info,
            backend: format!("{:?}", info.backend),
        };
        let mut tracer = match (rt.active, table, paging) {
            (backend, _table, Some(paging)) if backend.is_hardware() => Tracer::on_backend_paged(
                &device,
                &queue,
                scene,
                scene_centre(scene),
                backend,
                paging,
            )?,
            (_, Some(table), Some(paging)) => {
                Tracer::with_materials_paged(&device, &queue, scene, table, paging)?
            }
            (_, None, Some(paging)) => Tracer::with_materials_paged(
                &device,
                &queue,
                scene,
                materials::MaterialTable::built_in(),
                paging,
            )?,
            (backend, table, None) if backend.is_hardware() => Tracer::hardware(
                &device,
                &queue,
                scene,
                table,
                scene_centre(scene),
                backend == RtBackend::Hardware,
            )?,
            (_, Some(table), None) => {
                Tracer::with_materials_on_queue(&device, &queue, scene, table)?
            }
            (_, None, None) => Tracer::with_materials_on_queue(
                &device,
                &queue,
                scene,
                materials::MaterialTable::built_in(),
            )?,
        };
        // The flat ambient, not Primary's GI (#54), until a caller asks for GI: most of what
        // renders here is a test of geometry, colours or the sun, whose frames must be a function of
        // the scene alone (GI is a noisy sample that depends on the cache's history), and goldens
        // of them stay as they were. The bench and the look-dev sheet turn GI on.
        tracer.set_adapter_ray_queries(rt_device.unavailable.is_none());
        // A golden must not depend on the machine's foliage shadow-ray depth: Offscreen starts at
        // the floor, and a caller that wants another pins it with `set_leaf_transmission_depth`.
        tracer.set_leaf_transmission_depth(Some(crate::tracer::LEAF_TRANSMISSION_DEPTH_FLOOR));
        // Nor on the machine's bounce rays or this run's clock: one a block, until a caller pins
        // others (`pin_gi_rays`).
        tracer.pin_gi_rays(Some(crate::GiRays::FLOOR));
        // Nor may it depend on when a thread finishes: the light tree is built where it is asked
        // for, unless a test turns [`Offscreen::set_background_emitters`] on.
        tracer.set_background_emitters(false);
        tracer.set_flat_ambient(true);
        // And no denoiser (#55), for the same reason: a frame that is a function of the scene alone
        // is the frame's samples as they are. The bench and the look-dev sheet draw Primary as the
        // game does and turn it on (`set_denoise`).
        tracer.set_denoise(crate::denoise::Denoise::Off);
        // Nor sharpening (#489): the image is the upscaler's own, until a caller asks for the
        // game's (`set_sharpening`).
        tracer.set_sharpening(0.0);
        let profiler = Profiler::new(&device, &queue);
        let target = if full_reference {
            Target::with_full_reference(&device, resolution)
        } else {
            Target::new(&device, resolution)
        };
        let capturer = Capturer::new(&device);
        Ok(Self {
            info,
            rt,
            adapter,
            device,
            queue,
            tracer,
            profiler,
            target,
            sun: Sun::default(),
            local_sun: None,
            day_sky: None,
            sky_frame: None,
            moon_body: None,
            flush_scene_updates: true,
            last_update: UpdateTimes::default(),
            last_draw: DrawTimes::default(),
            last_passes: Vec::new(),
            presenter: None,
            shown_fade: 0.0,
            capturer,
        })
    }

    /// Replaces the Planet being drawn, as the window's `Renderer::set_scene` does when the Planet
    /// it was loading is ready: the same call, so that a test of the window's sky setup (a ground
    /// level and a day sky set on the empty scene the window starts with, then the Planet) is of
    /// the window's code. **The ray backend stays what it is** (#50): a context on the hardware
    /// backend is on it after the new Planet, as the window's is.
    pub fn set_scene(&mut self, scene: &Scene) -> Result<()> {
        self.tracer
            .replace_scene(&self.device, &self.queue, scene, scene_centre(scene))
    }

    /// Changes the ray backend to `requested` for `scene`, which is the Planet being drawn: what the
    /// window does when the player changes the setting (#50). Hardware needs a device that was made
    /// with ray queries ([`Offscreen::with_backend`] with a hardware backend, on an adapter that has
    /// them): without them the compute backend runs, with no error, and [`Offscreen::rt`] says why.
    pub fn set_backend(&mut self, scene: &Scene, requested: RtBackend) -> Result<()> {
        let rt = crate::choose_backend(requested, self.device.features(), &self.device.limits());
        self.tracer.switch_backend(
            &self.device,
            &self.queue,
            scene,
            scene_centre(scene),
            rt.active,
        )?;
        self.rt = rt;
        Ok(())
    }

    /// Brings the GPU copy of the Planet up to date with `scene`, after `update` (the result of
    /// [`Scene::update`]) changed it. This starts the reference image over.
    pub fn update_scene(&mut self, scene: &Scene, update: &SceneUpdate) -> Result<()> {
        let began = std::time::Instant::now();
        self.tracer
            .update_scene(&self.device, &self.queue, scene, update)?;
        let written = began.elapsed();
        // The writes are queued until the next submit: send them now, so that their cost is the
        // update's and not that of the frame drawn next.
        if self.flush_scene_updates {
            self.queue.submit(std::iter::empty());
        }
        self.last_update = UpdateTimes {
            write: written,
            flush: began.elapsed() - written,
            submit: self.tracer.last_upload_submit(),
            queue_submit: self.tracer.last_queue_submit(),
            emitters: self.tracer.last_emitters(),
            writes: self.tracer.last_writes(),
        };
        Ok(())
    }

    /// What the device's allocator keeps: its memory blocks, what they reserve and what is
    /// allocated in them, or `None` where it does not count (see [`crate::hw::DeviceMemory`]).
    pub fn device_memory(&self) -> Option<crate::hw::DeviceMemory> {
        crate::hw::DeviceMemory::of(&self.device)
    }

    /// The sizes in bytes of the device's live allocations, as the Vulkan allocator counts them
    /// (sorted), or `None` where it does not count: what a test compares to see what an Edit
    /// allocated.
    pub fn device_allocation_sizes(&self) -> Option<Vec<u64>> {
        let report = self.device.generate_allocator_report()?;
        let mut sizes: Vec<u64> = report.allocations.iter().map(|a| a.size).collect();
        sizes.sort_unstable();
        Some(sizes)
    }

    /// Says that an Edit changed `bricks`, so that the radiance cache follows the light round them
    /// faster (see [`Tracer::edit_made`]).
    pub fn edit_made(&mut self, bricks: &[brick_store::BrickCoord]) {
        self.tracer.edit_made(bricks);
    }

    /// The parts of the CPU's time in the last [`Offscreen::update_scene`].
    pub fn last_update_times(&self) -> UpdateTimes {
        self.last_update
    }

    /// The parts of the last [`Offscreen::draw_upscaled_timed`].
    pub fn last_draw_times(&self) -> DrawTimes {
        self.last_draw
    }

    /// The GPU's time of each pass of the last [`Offscreen::draw_upscaled_timed`], by the pass's
    /// name (`primary`, `normals`, `shadows`, `gi`, `shade`, `upscale`, ...), in milliseconds:
    /// empty where the device has no timers or this frame's own times did not come in.
    pub fn last_draw_pass_times(&self) -> &[(String, f64)] {
        &self.last_passes
    }

    /// Whether [`Offscreen::update_scene`] sends the writes to the GPU at once (the default), or
    /// leaves them to go with the next frame's commands. For finding out what the first costs.
    pub fn set_flush_scene_updates(&mut self, flush: bool) {
        self.flush_scene_updates = flush;
    }

    /// Changes the sun that both ways of rendering light the Planet with.
    pub fn set_sun(&mut self, sun: Sun) {
        if self.local_sun.is_some() || self.day_sky.is_some() || sun != self.sun {
            self.tracer.sun_changed();
        }
        self.sun = sun;
        self.local_sun = None;
        self.day_sky = None;
    }

    /// Puts the sun at `azimuth` and `elevation` radians in the camera's local frame, `radius`
    /// radians wide, as the game's window does ([`Sun::local`]): it follows the local up, so a
    /// camera that is carried over a Planet has a sun whose direction moves a little on every
    /// frame. That is not a change of the sun, and keeps the upscaler's history.
    pub fn set_local_sun(&mut self, azimuth: f32, elevation: f32, radius: f32) {
        if self.day_sky.is_some() || self.local_sun != Some((azimuth, elevation, radius)) {
            self.tracer.sun_changed();
        }
        self.local_sun = Some((azimuth, elevation, radius));
        self.day_sky = None;
    }

    /// Puts the sky at the world clock's time of day (#203): the sun, the moon, the night's floor
    /// and the stars, in the camera's local frame ([`LocalFrame::of`], or the one of
    /// [`Offscreen::set_sky_frame`]). It replaces [`Offscreen::set_sun`] and
    /// [`Offscreen::set_local_sun`]. Call it every frame with what [`Daylight::step`] said:
    /// **`jumped` is the signal that the sun was put somewhere** (the clock was set, or the step was
    /// big): the radiance cache forgets at once and the upscaler's history starts over. A sky that
    /// only drifted on from the last frame's is followed by the caches' normal updates. The
    /// Reference view starts over whenever the sky changes at all.
    ///
    /// [`Daylight::step`]: crate::Daylight::step
    pub fn set_day_sky(&mut self, sky: DaySky, jumped: bool) {
        if jumped || self.day_sky.is_none() {
            self.tracer.sun_changed();
        }
        if jumped {
            self.tracer.clock_jumped();
        }
        self.day_sky = Some(sky);
        self.local_sun = None;
    }

    /// Sets the water time, in seconds of the shown World clock (docs/water.md, "The water time"):
    /// both views read it from the frame uniform. 0 until it is set, so an offscreen render and a
    /// golden that never set it draw the water at time 0.
    pub fn set_water_time(&mut self, seconds: f64) {
        self.tracer.set_water_time(seconds);
    }

    /// Pins what the water does (`docs/water.md`, "Scaling"): the wave layers and the reflection.
    /// The default is the machine's; goldens and tests pin one.
    pub fn set_water_tier(&mut self, tier: crate::WaterTier) {
        self.tracer.set_water_tier(tier);
    }

    /// Pins the water's tier, or gives it back to the machine with `None` (what a flag that may be
    /// absent hands over).
    pub fn pin_water_tier(&mut self, tier: Option<crate::WaterTier>) {
        self.tracer.pin_water_tier(tier);
    }

    /// Pins how far Primary's bounce rays look (#406): the default is the machine's; goldens and
    /// tests pin one.
    pub fn set_gi_reach(&mut self, reach: crate::GiReach) {
        self.tracer.set_gi_reach(reach);
    }

    /// Pins the bounce reach, or gives it back to the machine with `None`.
    pub fn pin_gi_reach(&mut self, reach: Option<crate::GiReach>) {
        self.tracer.pin_gi_reach(reach);
    }

    /// See [`Tracer::pin_gi_rays`]; an `Offscreen` starts at the floor.
    pub fn pin_gi_rays(&mut self, rays: Option<crate::GiRays>) {
        self.tracer.pin_gi_rays(rays);
    }

    /// See [`Tracer::pin_gi_rays_to_machine`].
    pub fn pin_gi_rays_to_machine(&mut self) {
        self.tracer.pin_gi_rays_to_machine();
    }

    /// The bounce reach in use: the pinned one, the `--gi-reach` override, or the machine's for
    /// the active backend.
    pub fn gi_reach(&self) -> crate::GiReach {
        self.tracer.gi_reach()
    }

    /// Sets the wind the water's waves are weighted by (metres a second in the Planet's frame), or
    /// `None` for the Weather's. For look-dev.
    pub fn set_water_wind(&mut self, wind: Option<[f32; 3]>) {
        self.tracer.set_water_wind(wind);
    }

    /// Sets what the specular lobe traces ([`crate::SpecularTier`]): goldens and tests pin it.
    pub fn set_specular_tier(&mut self, tier: crate::SpecularTier) {
        self.tracer.set_specular_tier(tier);
    }

    /// Lifts the pin of [`Offscreen::set_specular_tier`]: the machine's tier again.
    pub fn pin_specular_tier(&mut self, tier: Option<crate::SpecularTier>) {
        self.tracer.pin_specular_tier(tier);
    }

    /// The specular tier this renderer draws at.
    pub fn specular_tier(&self) -> crate::SpecularTier {
        self.tracer.specular_tier()
    }

    /// The frame that the day's sky is in, in place of each camera's own: for a view whose sun is
    /// put relative to where it looks (the look-dev sheet's), not to the Planet's zero-yaw heading.
    pub fn set_sky_frame(&mut self, frame: Option<LocalFrame>) {
        self.sky_frame = frame;
    }

    /// Sets the Moon body that drives the Moon's direction, its size and its phase (#405), or
    /// `None` for the stand-in sky's moon. #398's Moon body will call this with its body.
    pub fn set_moon_body(&mut self, body: Option<crate::daylight::MoonBody>) {
        self.moon_body = body;
    }

    /// The emitters of the scene as the shaders have them: the boxes and their light tree.
    pub fn emitters(&self) -> &crate::emitters::Emitters {
        self.tracer.emitters()
    }

    /// Builds a big light tree beside the thread that draws, as the game does (off by default).
    pub fn set_background_emitters(&mut self, background: bool) {
        self.tracer.set_background_emitters(background);
    }

    /// Waits until the light tree is that of the emitters as they are now.
    pub fn wait_for_emitters(&mut self) {
        self.tracer.wait_for_emitters(&self.device);
    }

    /// The host's time in the emitter index and light tree of the last scene update.
    pub fn last_emitters(&self) -> std::time::Duration {
        self.tracer.last_emitters()
    }

    /// The light that casts the shadows of a frame of `camera` now: the sun or the moon, with the
    /// radiance it is given (see [`KeyLight`](crate::tracer::KeyLight)).
    pub fn key_light(&mut self, camera: &Camera) -> crate::tracer::KeyLight {
        let sun = self.lit_sun(camera);
        self.tracer.key_light(camera, &sun)
    }

    /// How many times the sun has jumped: see [`Tracer::sun_epoch`].
    pub fn sun_epoch(&self) -> u64 {
        self.tracer.sun_epoch()
    }

    /// [`Tracer::set_jump_drop`].
    pub fn set_jump_drop(&mut self, on: bool) {
        self.tracer.set_jump_drop(on);
    }

    /// [`Tracer::light_drops`].
    pub fn light_drops(&self) -> u64 {
        self.tracer.light_drops()
    }

    /// The sun for a frame seen from `camera`, and (as a side effect) the night's sky given to the
    /// tracer: what every frame of this renderer is lit by.
    fn lit_sun(&mut self, camera: &Camera) -> Sun {
        let (sun, night, dawn) = if let Some(sky) = &self.day_sky {
            let frame = self.sky_frame.unwrap_or_else(|| LocalFrame::of(camera));
            let night = match self.moon_body {
                Some(body) => sky.night_in(&frame).with_moon_body(body),
                None => sky.night_in(&frame),
            };
            (sky.sun_in(&frame), night, sky.dawn_haze())
        } else {
            let sun = match self.local_sun {
                Some((azimuth, elevation, radius)) => {
                    Sun::local(camera, azimuth, elevation, radius)
                }
                None => self.sun,
            };
            // A legacy-lit scene has no night: a Moon body does not add one to `Night::NONE`.
            (sun, Night::NONE, 1.0)
        };
        self.tracer.set_night(night);
        self.tracer.set_dawn_haze(dawn);
        sun
    }

    /// Starts the upscaler's history over, the Reference's image and the cloud pass's frame-to-frame state
    /// ([`crate::clouds::Clouds::reset`]): the next frame is the first
    /// of a view, whatever came before it.
    pub fn reset_accumulation(&mut self) {
        self.tracer.reset_accumulation();
    }

    /// Sets how much the Weather's humidity thickens the haze (see [`Tracer::set_humid_haze`]).
    pub fn set_humid_haze(&mut self, thickening: f32) {
        self.tracer.set_humid_haze(thickening);
    }

    /// Sets the light (see [`Look`](crate::Look)): [`Look::PHYSICAL`](crate::Look) by default.
    /// See [`Tracer::set_night_look`].
    pub fn set_night_look(&mut self, night_look: crate::night::NightLook) {
        self.tracer.set_night_look(night_look);
    }

    pub fn set_look(&mut self, look: crate::look::Look) {
        self.tracer.set_look(look);
    }

    /// Sets the height of the Planet's ground along the up, in Voxels, which the atmosphere
    /// measures the camera's height from (see [`Tracer::set_ground_level`]): 0 by default, for a
    /// world that is not a Planet.
    pub fn set_ground_level(&mut self, voxels: f64) {
        self.tracer.set_ground_level(voxels);
    }

    /// Sets the Planet's sea radius to `voxels` Voxels and scales the atmosphere's air with it
    /// (#397): the ground level and the air's top, scale heights and scattering all follow the
    /// Planet's radius.
    pub fn set_planet_radius(&mut self, voxels: f64) {
        self.tracer.set_planet_radius(voxels);
    }

    /// Sets the Weather that the Primary view's clouds draw (#335; [`Weather::Clear`] is the default:
    /// no clouds, no pass). A Planet is needed ([`Offscreen::set_ground_level`]).
    pub fn set_weather(&mut self, weather: crate::clouds::Weather) {
        self.tracer.set_weather(weather);
    }

    pub fn weather(&self) -> crate::clouds::Weather {
        self.tracer.weather()
    }

    /// Sets the feet of the falls near the camera (#371, `docs/water.md` "Falls"), picked from the
    /// generator's list ([`brick_store::nearest_fall_feet`]): the cloud pass draws a light
    /// mist at each foot and runs for them even under a clear sky. An empty list under a clear sky
    /// lets the pass release its memory and not run.
    pub fn set_falls(&mut self, feet: &[brick_store::FallFoot]) {
        self.tracer.set_falls(feet);
    }

    /// Sets what the cloud pass does; goldens and tests pin [`CloudTier::FLOOR`](crate::CloudTier::FLOOR).
    pub fn set_cloud_tier(&mut self, tier: crate::clouds::CloudTier) {
        self.tracer.set_cloud_tier(tier);
    }

    /// Lifts the pin of [`Offscreen::set_cloud_tier`]: the clouds are the controller's again.
    pub fn unpin_cloud_tier(&mut self) {
        self.tracer.unpin_cloud_tier();
    }

    /// The machine's ceiling tier for this view ([`crate::CloudTier::for_machine_at`]): the most the
    /// controller would climb to, whatever it has done so far (the player's cap and the load do not
    /// move it).
    pub fn cloud_ceiling(&mut self) -> crate::clouds::CloudTier {
        self.tracer
            .set_cloud_internal(self.target.resolution().internal);
        self.tracer.cloud_ceiling()
    }

    /// Pins the clouds to the machine's ceiling tier ([`Offscreen::cloud_ceiling`]) if no tier is
    /// pinned: for tools whose pictures are kept (look-dev, the showcase's capture), which the
    /// controller's adaptation to this run's timings must not change. A tier that was pinned stays.
    /// The ceiling is the machine's own and not where the controller is: frames drawn unpinned under a
    /// heavy load do not lower the pin.
    pub fn pin_cloud_tier_to_machine(&mut self) {
        if !self.tracer.cloud_is_pinned() {
            let tier = self.cloud_ceiling();
            self.tracer.set_cloud_tier(tier);
        }
    }

    /// The tier the clouds draw at: the pinned one, or the controller's ([`crate::cloud_control`]).
    pub fn cloud_tier(&self) -> crate::clouds::CloudTier {
        self.tracer.cloud_tier()
    }

    /// Pins the foliage shadow-ray depth (#402). An `Offscreen` starts pinned to the floor (the
    /// goldens and tests do not depend on the machine); `None` lets the active backend's machine
    /// choose it (`leaf_transmission_depth`).
    pub fn set_leaf_transmission_depth(&mut self, depth: Option<u32>) {
        self.tracer.set_leaf_transmission_depth(depth);
    }

    /// Sets the player's cap on the clouds' quality (Auto has none).
    pub fn set_cloud_quality(&mut self, quality: crate::cloud_control::CloudQuality) {
        self.tracer.set_cloud_quality(quality);
    }

    pub fn cloud_quality(&self) -> crate::cloud_control::CloudQuality {
        self.tracer.cloud_quality()
    }

    /// Sets the rate the machine is aimed at, in frames a second: the clouds' budget is 8% of it.
    pub fn set_cloud_target_hz(&mut self, hz: f64) {
        self.tracer.set_cloud_target_hz(hz);
    }

    /// Has the clouds' ladder be that of `profile` (`None`: the machine's), for tests and tools.
    pub fn set_cloud_profile(&mut self, profile: Option<machine::Profile>) {
        self.tracer.set_cloud_profile(profile);
    }

    /// Tells the controller `load_ms` as the time of the cloud passes and `frame_s` as each frame's
    /// time in place of the measured ones (a synthetic load, for tests); a pinned tier ignores them.
    pub fn set_cloud_synthetic(&mut self, load_ms: Option<f64>, frame_s: Option<f64>) {
        self.tracer.set_cloud_synthetic(load_ms, frame_s);
    }

    /// Where the controller is on its ladder.
    pub fn cloud_status(&self) -> crate::cloud_control::Status {
        self.tracer.cloud_status()
    }

    /// The density cache of the last frame: its plan, slabs and memory (#337).
    pub fn cloud_cache_stats(&self) -> Option<crate::clouds::CacheStats> {
        self.tracer.cloud_cache_stats()
    }

    /// The generation of the density cache that the marches read: each level's cells as the
    /// extinction a metre, coarse level first, then layers, rows and columns (for tests).
    pub fn read_cloud_cache(&self) -> Option<Vec<f32>> {
        self.tracer.read_cloud_cache(&self.device, &self.queue)
    }

    /// Turns the cloud pass's counters on (atomics in the march: not for a timed frame).
    pub fn set_cloud_counters(&mut self, on: bool) {
        self.tracer.set_cloud_counters(on);
    }

    /// The counters of the last frame drawn with them on.
    pub fn read_cloud_counters(&self) -> Option<crate::clouds::Counters> {
        self.tracer.cloud_counters(&self.device, &self.queue)
    }

    /// Bytes of GPU memory the clouds hold.
    pub fn cloud_bytes(&self) -> u64 {
        self.tracer.cloud_bytes()
    }

    /// The cloud shadow map of the last frame: its plan, the rows it filled and its memory (#336).
    pub fn cloud_shadow_stats(&self) -> Option<crate::clouds::ShadowStats> {
        self.tracer.cloud_shadow_stats()
    }

    /// The cloud shadow map that the lit image reads, each cascade's texels as (front, mean
    /// extinction, maximum optical depth, 1 under a cloud): for tests.
    pub fn read_cloud_shadow_map(&self) -> Option<Vec<Vec<[f32; 4]>>> {
        self.tracer.read_cloud_shadow_map(&self.device, &self.queue)
    }

    /// Has the cloud shadow map's fill draw a hard edge `edge` metres along the plane's right axis
    /// from the camera in place of the clouds (thick cloud beyond it), in a map that covers `half`
    /// metres either side of it, for tests of the denoiser's edge. `None` is the clouds.
    pub fn set_cloud_test_edge(&mut self, edge: Option<(f32, f32)>) {
        self.tracer.set_cloud_test_edge(edge);
    }

    /// Switches the stages of the art direction (see [`Stages`](crate::Stages)); all on by default.
    pub fn set_stages(&mut self, stages: crate::post::Stages) {
        self.tracer.set_stages(stages);
    }

    /// The light and display the renderer had before #202: [`Look::LEGACY`](crate::Look::LEGACY),
    /// no stage of the art direction ([`Stages::NONE`](crate::Stages::NONE)) and the old default
    /// sun (high, 0.04 rad), so that the lit image is the sRGB encoding of the light of the old
    /// constants. For the tests whose answers are worked out from those constants, and the bench's
    /// convergence phase, whose numbers are compared from report to report. A sun set afterwards
    /// with [`Offscreen::set_sun`] replaces the old one.
    pub fn use_legacy_light(&mut self) {
        self.set_look(crate::look::Look::LEGACY);
        self.set_stages(crate::post::Stages::NONE);
        self.set_sun(Sun::legacy());
    }

    /// Draws the sun and the sky alone, in both views: no GI and no emitters. Primary has no
    /// ambient term and no emitted light, and the Reference follows no path past its first
    /// surface and adds no emitted light (see [`Tracer::set_sun_and_sky_only`]). The bench's
    /// shadows view uses it (#52).
    pub fn set_sun_and_sky_only(&mut self, only: bool) {
        self.tracer.set_sun_and_sky_only(only);
    }

    /// Puts the flat ambient of before #54 in place of Primary's GI, or takes it out (see
    /// [`Tracer::set_flat_ambient`]). **An `Offscreen` starts with it in**: a caller that looks at
    /// GI (the bench, the look-dev sheet, the tests of the cache) calls `set_flat_ambient(false)`.
    /// The window's tracer has GI from the start.
    pub fn set_flat_ambient(&mut self, flat: bool) {
        self.tracer.set_flat_ambient(flat);
    }

    /// Sets how many shadow rays a pixel of Primary casts towards the sun's disc (see
    /// [`Tracer::set_shadow_rays`]). The bench's `--shadow-rays` uses it (#52).
    pub fn set_shadow_rays(&mut self, rays: u32) {
        self.tracer.set_shadow_rays(rays);
    }

    /// Chooses how much of Primary's denoiser runs (see [`Tracer::set_denoise`]). **An `Offscreen`
    /// starts with it off**, like the flat ambient and for the same reason: a caller that draws
    /// Primary as the game does (the bench, the look-dev sheet) calls
    /// `set_denoise(Denoise::Full)`. The window's tracer has it on from the start.
    pub fn set_denoise(&mut self, mode: crate::denoise::Denoise) {
        self.tracer.set_denoise(mode);
    }

    /// Sets how strongly the upscaled image is sharpened (see [`Tracer::set_sharpening`]).
    /// **An `Offscreen` starts with none**, as it starts with no denoiser: a caller that draws
    /// Primary as the game does sets [`crate::SHARPENING`].
    pub fn set_sharpening(&mut self, strength: f32) {
        self.tracer.set_sharpening(strength);
    }

    /// Holds the pre-exposure at `stops` (see [`Tracer::pin_pre_exposure`]). For tests.
    pub fn pin_pre_exposure(&mut self, stops: Option<u32>) {
        self.tracer.pin_pre_exposure(stops);
    }

    /// The stops of pre-exposure of the last frame.
    pub fn pre_exposure_stops(&self) -> u32 {
        self.tracer.pre_exposure_stops()
    }

    /// What a half-float image of the last frame is multiplied by to be light again.
    fn unscale(&self) -> f32 {
        crate::camera_exposure::pre_exposure_scale(self.tracer.pre_exposure_stops()).recip()
    }

    /// Chooses how the sun's shadow rays are weighed (see [`Tracer::set_shadow_weight`]).
    pub fn set_shadow_weight(&mut self, weight: crate::tracer::ShadowWeight) {
        self.tracer.set_shadow_weight(weight);
    }

    /// The light that the last frame of [`Offscreen::render_upscaled`] was lit with: the incident
    /// light in xyz and the sun's weight in w for every pixel of the traced image, rows from the
    /// top, after the denoiser (or as the frame's samples are where it is off). For tests.
    pub fn read_light_signals(&mut self) -> Vec<[f32; 4]> {
        let (plane, wide) = self.tracer.light_signals(&self.target);
        // Only the half-float plane is stored pre-exposed.
        let unscale = if wide { 1.0 } else { self.unscale() };
        let mut signals = self.read_signals(&plane.texture.clone(), wide);
        for [x, y, z, _] in &mut signals {
            *x *= unscale;
            *y *= unscale;
            *z *= unscale;
        }
        signals
    }

    /// The frame's samples of the same two signals before the denoiser. For tests.
    pub fn read_frame_samples(&mut self) -> Vec<[f32; 4]> {
        let texture = self.tracer.frame_samples(&self.target).texture.clone();
        self.read_signals(&texture, true)
    }

    fn read_signals(&mut self, texture: &wgpu::Texture, wide: bool) -> Vec<[f32; 4]> {
        let size = self.target.resolution().internal;
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let bytes_per = if wide { 16 } else { 8 };
        let bytes = read_texture(&self.device, &self.queue, encoder, texture, size, bytes_per);
        bytes
            .chunks(bytes_per as usize)
            .map(|texel| {
                std::array::from_fn(|c| {
                    if wide {
                        f32::from_le_bytes(texel[4 * c..4 * c + 4].try_into().unwrap())
                    } else {
                        half_to_f32(u16::from_le_bytes([texel[2 * c], texel[2 * c + 1]]))
                    }
                })
            })
            .collect()
    }

    /// Chooses what is drawn: the lit image, or one of the debug views.
    pub fn set_debug_view(&mut self, view: DebugView) {
        self.tracer.set_debug_view(view);
    }

    /// The GPU time of each pass, as of the last frame rendered. Unlike in a window, a frame's
    /// times are in by the time it has been read back. Without timestamp queries there are
    /// none (see [`Offscreen::timers_supported`]).
    pub fn timings(&self) -> &Timings {
        self.profiler.timings()
    }

    /// Bytes of GPU memory that the Planet's bricks take.
    pub fn scene_bytes(&self) -> u64 {
        self.tracer.scene_bytes()
    }

    /// How many brick pages the tracing shaders declare: the pages the scene has made, from 1 (a
    /// scene in one page is read with no page branch).
    pub fn shader_pages(&self) -> u32 {
        self.tracer.shader_pages()
    }

    /// Bytes of staging memory the scene upload belt's chunks take now.
    pub fn staging_bytes(&self) -> u64 {
        self.tracer.staging_bytes()
    }

    /// Bytes of the Planet written to the GPU so far, at the start and by each update.
    pub fn uploaded_bytes(&self) -> u64 {
        self.tracer.uploaded_bytes()
    }

    /// Bytes that the last [`Offscreen::update_scene`] copied on the GPU into buffers that grew
    /// (the host wrote none of them; they are not in [`Offscreen::uploaded_bytes`]).
    pub fn last_grown_bytes(&self) -> u64 {
        self.tracer.last_grown_bytes()
    }

    /// Copies that the last [`Offscreen::update_scene`] wrote into the scene's buffers, counted as
    /// they were made (see [`Offscreen::uploaded_bytes`]); 0 for a rebuild.
    pub fn last_writes(&self) -> u32 {
        self.tracer.last_writes()
    }

    /// How long the last [`Offscreen::update_scene`] took, on the host, to make the buffers that
    /// grew and record the copies into them. Zero if none grew.
    pub fn last_grow_time(&self) -> std::time::Duration {
        self.tracer.last_grow_time()
    }

    /// How many times each of the scene's four buffers has been replaced by a bigger one (see
    /// [`Tracer::buffer_generations`]).
    pub fn buffer_generations(&self) -> [u32; 4] {
        self.tracer.buffer_generations()
    }

    /// The most bytes of GPU memory the scene's buffers have taken at once while a buffer grew,
    /// the old buffer and the new one both counted ([`Tracer::peak_growth_bytes`]), and while a
    /// rebuilt scene was made ([`Tracer::peak_rebuild_bytes`]); each 0 if it has not happened.
    pub fn peak_growth_bytes(&self) -> u64 {
        self.tracer.peak_growth_bytes()
    }

    pub fn peak_rebuild_bytes(&self) -> u64 {
        self.tracer.peak_rebuild_bytes()
    }

    /// The device's brick page layout and scene budget (#438).
    pub fn scene_paging(&self) -> ScenePaging {
        self.tracer.paging()
    }

    /// The most words an unpaged buffer of the scene may have on this device (see
    /// [`Scene::set_buffer_limit`]).
    pub fn buffer_limit_words(&self) -> usize {
        self.tracer.paging().single_buffer_words
    }

    /// The GPU that this renders on.
    pub fn gpu_info(&self) -> &GpuInfo {
        &self.info
    }

    /// Whether the device can time passes.
    pub fn timers_supported(&self) -> bool {
        self.profiler.supported()
    }

    /// The exposure, in stops (log2), that the display transform has kept for the Reference view
    /// (`reference`) or for Primary, or `None` if it has not metered one. For tests.
    pub fn exposure_stops(&mut self, reference: bool) -> Option<f32> {
        let view = if reference {
            crate::post::Exposed::Reference
        } else {
            crate::post::Exposed::Primary
        };
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let bytes = crate::read_buffer(
            &self.device,
            &self.queue,
            encoder,
            self.tracer.exposure_state(view),
            16,
        );
        let word = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        (word(2) != 0.0).then(|| word(0))
    }

    /// How much of the sky the camera of the last lit frame saw, 0 to 1 (`sky_probe.wgsl`), which
    /// the game never reads back: for tests of the camera's exposure.
    pub fn sky_share(&mut self) -> f32 {
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let bytes = crate::read_buffer(
            &self.device,
            &self.queue,
            encoder,
            self.tracer.sky_share(),
            16,
        );
        f32::from_le_bytes(bytes[..4].try_into().unwrap())
    }

    /// Primary's last frame as linear light before the display transform, and the bloom the
    /// transform made of it at a quarter of the size: both as RGB, rows from the top, with their
    /// sizes. For tests of the bloom, which the 8-bit image shows only coarsely.
    #[allow(clippy::type_complexity)]
    pub fn read_hdr_and_bloom(&mut self) -> ((u32, u32, Vec<[f32; 3]>), (u32, u32, Vec<[f32; 3]>)) {
        let size = self.target.resolution().internal;
        let unscale = self.unscale();
        let (hdr, (bloom, bloom_size)) = self.target.lit_hdr_and_bloom();
        let (hdr, bloom) = (hdr.texture.clone(), bloom.texture.clone());
        let read = |texture: &wgpu::Texture, size: (u32, u32)| {
            let encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            let bytes = read_texture(&self.device, &self.queue, encoder, texture, size, 8);
            let pixels = bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|texel| {
                    std::array::from_fn(|c| {
                        half_to_f32(u16::from_le_bytes([texel[2 * c], texel[2 * c + 1]])) * unscale
                    })
                })
                .collect();
            (size.0, size.1, pixels)
        };
        (read(&hdr, size), read(&bloom, bloom_size))
    }

    /// A table of the atmosphere as it was last filled, as linear RGB, rows from the top: for tests.
    pub fn read_atmosphere_table(&mut self, id: crate::atmosphere::TableId) -> Vec<[f32; 3]> {
        use crate::atmosphere::TableId;
        // The sky's tables hold light and are stored pre-exposed; the other two hold shares of it.
        let unscale = match id {
            TableId::Transmittance | TableId::MultiScatter | TableId::AerialTransmittance => 1.0,
            TableId::SkyView
            | TableId::SunFreeSky
            | TableId::SunFreeSkyClear
            | TableId::AerialScatter => self.unscale(),
        };
        let (texture, size) = self.tracer.atmosphere_tables().texture(id);
        let texture = texture.clone();
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let bytes = read_texture(&self.device, &self.queue, encoder, &texture, size, 8);
        bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|texel| {
                std::array::from_fn(|c| {
                    half_to_f32(u16::from_le_bytes([texel[2 * c], texel[2 * c + 1]])) * unscale
                })
            })
            .collect()
    }

    /// The cumulative distribution of the sun-free sky's brightness, as the Reference samples it:
    /// the 32 rows' (up to and including each), then each row's 64 texels', then the total weight.
    /// For tests.
    pub fn read_sky_distribution(&mut self) -> Vec<f32> {
        let buffer = self.tracer.atmosphere_tables().cdf().clone();
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let words = crate::atmosphere::SKY_CDF_WORDS;
        let bytes = crate::read_buffer(&self.device, &self.queue, encoder, &buffer, words * 4);
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| f32::from_le_bytes(*w))
            .collect()
    }

    /// The radiance cache's table as it stands, `GI_SLOT_WORDS` words a slot, for tests of
    /// how the table is kept (`cache.wgsl` has the layout).
    pub fn read_radiance_cache(&mut self) -> Vec<u32> {
        let buffer = crate::tracer::radiance_cache_buffer(&self.tracer).clone();
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let size = crate::tracer::GI_CACHE_SLOTS * crate::tracer::GI_SLOT_WORDS * 4;
        let bytes = crate::read_buffer(&self.device, &self.queue, encoder, &buffer, size);
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| u32::from_le_bytes(*w))
            .collect()
    }

    /// Keeps every pass time from now on, for a report over many frames.
    pub fn set_keep_history(&mut self, keep: bool) {
        self.profiler.set_keep_history(keep);
    }

    /// Renders primary visibility from `camera` at the traced resolution and reads it back: one
    /// ray through the centre of each pixel, with nothing carried over from earlier frames and no
    /// upscaling. This is also what [`Offscreen::gbuffer`] then holds.
    pub fn render(&mut self, camera: &Camera) -> Image {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.profiler.begin_frame();
        let sun = self.lit_sun(camera);
        self.tracer.encode_primary(
            &self.device,
            &self.queue,
            &mut self.profiler,
            &mut encoder,
            camera,
            &sun,
            &self.target,
        );
        let size = self.target.resolution().internal;
        let texture = self.target.lit().texture.clone();
        self.read_image(encoder, &texture, size)
    }

    /// Renders one frame of what the window shows in primary mode, and reads back the image at
    /// the output resolution: primary visibility traced at the internal resolution, through a
    /// different point of each pixel every frame, upscaled together with the frames before. Call
    /// it every frame with the camera of that frame: a still camera converges. A new size or a
    /// debug view that is not the lit image or the history length starts the sequence over.
    pub fn render_upscaled(&mut self, camera: &Camera) -> Image {
        self.render_upscaled_adapting(camera, None)
    }

    /// [`Offscreen::render_upscaled`] for the first frame of a view that is to be the same
    /// whatever was drawn before it: the exposure goes **at once** to what this frame's image
    /// settles at, instead of a step of the way from the last frame's (which a path of frames, drawn
    /// one after the other, would carry from each to the next). The frames after it adapt as usual.
    pub fn render_upscaled_first(&mut self, camera: &Camera) -> Image {
        self.render_upscaled_adapting(camera, Some(1.0))
    }

    fn render_upscaled_adapting(&mut self, camera: &Camera, rate: Option<f32>) -> Image {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.profiler.begin_frame();
        let sun = self.lit_sun(camera);
        match rate {
            None => self.tracer.encode_upscaled(
                &self.device,
                &self.queue,
                &mut self.profiler,
                &mut encoder,
                camera,
                &sun,
                &self.target,
            ),
            Some(rate) => self.tracer.encode_upscaled_at_rate(
                &self.device,
                &self.queue,
                &mut self.profiler,
                &mut encoder,
                camera,
                &sun,
                &self.target,
                rate,
            ),
        }
        let size = self.target.resolution().output;
        let texture = self.target.image().texture.clone();
        self.read_image(encoder, &texture, size)
    }

    /// Like [`Offscreen::render_upscaled`], without reading the image back: the frame is drawn and
    /// its pass times are in when this returns. For a run of frames that is timed and whose
    /// pictures are not looked at (the bench), where reading back every output image (15 MB at
    /// 1440p) would be most of the CPU time of a frame and leave the GPU idle between frames.
    pub fn draw_upscaled(&mut self, camera: &Camera) {
        self.draw_upscaled_timed(camera);
    }

    /// [`Offscreen::draw_upscaled`], and how long the CPU took to encode the frame and submit it,
    /// before it waited for the GPU: what the frame thread of a window spends on drawing (the wait
    /// is the GPU's time, which the window does not wait for on the CPU).
    pub fn draw_upscaled_timed(&mut self, camera: &Camera) -> std::time::Duration {
        let began = std::time::Instant::now();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.profiler.begin_frame();
        // What the update before the draw cost is the update's: the draw's is what follows.
        self.tracer.take_hardware_cost();
        let sun = self.lit_sun(camera);
        self.tracer.encode_upscaled(
            &self.device,
            &self.queue,
            &mut self.profiler,
            &mut encoder,
            camera,
            &sun,
            &self.target,
        );
        let hardware = self.tracer.take_hardware_cost();
        self.profiler.resolve(&mut encoder);
        let commands = encoder.finish();
        let encoded = began.elapsed();
        // The uniforms of the next frame are written over these.
        self.queue.submit([commands]);
        let submitted = began.elapsed();
        self.profiler.collect(&self.device, true);
        // Without timers `collect` does not wait, and the frame is not over until it has.
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("device poll failed");
        let waited = began.elapsed() - submitted;
        self.last_passes = self
            .profiler
            .times_of_this_frame()
            .map(|frame| {
                let timings = self.profiler.timings();
                frame
                    .passes
                    .iter()
                    .map(|&(pass, ms)| (timings.passes()[pass].name.to_string(), ms))
                    .collect()
            })
            .unwrap_or_default();
        let gpu = self.profiler.times_of_this_frame().map(|frame| {
            let timings = self.profiler.timings();
            let named = |name: &str| {
                frame
                    .passes
                    .iter()
                    .find(|&&(pass, _)| timings.passes()[pass].name == name)
                    .map(|&(_, ms)| ms)
            };
            GpuPasses {
                primary_ms: named("primary"),
                upscale_ms: named("upscale"),
                total_ms: frame.total,
            }
        });
        self.last_draw = DrawTimes {
            encode: encoded,
            hardware,
            submit: submitted - encoded,
            wait: waited,
            gpu,
        };
        submitted
    }

    /// The G-buffer of the last frame of primary visibility ([`Offscreen::render`] or
    /// [`Offscreen::render_upscaled`]).
    pub fn gbuffer(&mut self) -> GBuffer {
        let (width, height) = self.target.resolution().internal;
        let read = |plane: &Plane, bytes: u32| {
            let encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            read_texture(
                &self.device,
                &self.queue,
                encoder,
                &plane.texture,
                (width, height),
                bytes,
            )
        };
        let words = read(self.target.gbuffer(), 16);
        let mut gbuffer = GBuffer {
            width,
            height,
            depth: Vec::new(),
            normal: Vec::new(),
            albedo: Vec::new(),
        };
        for texel in words.as_chunks::<16>().0 {
            let [d0, d1, d2, d3, r, g, b, face, ..] = *texel;
            gbuffer.depth.push(f32::from_le_bytes([d0, d1, d2, d3]));
            gbuffer.albedo.extend_from_slice(&[r, g, b, 255]);
            gbuffer.normal.push(match face {
                0 => [0.0; 3],
                code => {
                    let mut n = [0.0; 3];
                    n[usize::from(code - 1) / 2] = if (code - 1) % 2 == 1 { 1.0 } else { -1.0 };
                    n
                }
            });
        }
        gbuffer
    }

    /// The smooth normals that the `normals` pass wrote for the last Primary frame, at the traced
    /// resolution, rows from the top: xyz is the unit normal (zero where no hit), w is 1 where
    /// there was a hit. Reads the shipped G-buffer → level word → normals path (#433).
    pub fn read_shading_normals(&mut self) -> Vec<[f32; 4]> {
        let (width, height) = self.target.resolution().internal;
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let bytes = read_texture(
            &self.device,
            &self.queue,
            encoder,
            &self.target.shading_normals().texture,
            (width, height),
            8,
        );
        bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|texel| {
                std::array::from_fn(|c| {
                    half_to_f32(u16::from_le_bytes([texel[2 * c], texel[2 * c + 1]]))
                })
            })
            .collect()
    }

    /// Adds `samples` samples of the reference path tracer to the image of `camera` and reads
    /// back the mean so far. The image starts over if `camera` or the sun is not the one of the
    /// previous call. With zero samples it just reads the image again.
    pub fn render_reference(&mut self, camera: &Camera, samples: u32) -> Image {
        for _ in 0..samples {
            self.reference_sample(camera);
        }
        let size = self.target.reference_size();
        let texture = self.target.reference().texture.clone();
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.read_image(encoder, &texture, size)
    }

    /// Adds one sample of the reference path tracer to the image of `camera`, without reading
    /// anything back, and waits until the GPU has done it: the pass is timed (see
    /// [`Offscreen::timings`]) the same way as every sample of [`Offscreen::render_reference`].
    pub fn reference_sample(&mut self, camera: &Camera) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.profiler.begin_frame();
        let sun = self.lit_sun(camera);
        self.tracer.encode_reference(
            &self.device,
            &self.queue,
            &mut self.profiler,
            &mut encoder,
            camera,
            &sun,
            &self.target,
        );
        self.profiler.resolve(&mut encoder);
        // The uniforms of the next sample are written over these.
        self.queue.submit([encoder.finish()]);
        self.profiler.collect(&self.device, true);
    }

    /// Shows the Reference view's mean so far again, under the current [`Stages`](crate::Stages)
    /// and with the exposure it has (held, not metered again), and reads it back. The mean is not
    /// touched: the tone curve is only a way of showing it, so one accumulation can be seen
    /// through every curve. `None` if the view has no samples (it has just started over), whose
    /// mean is not an image of this view.
    pub fn reshow_reference(&mut self) -> Option<Image> {
        if self.reference_samples() == 0 {
            return None;
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.profiler.begin_frame();
        self.tracer.encode_reference_post(
            &self.device,
            &self.queue,
            &mut self.profiler,
            &mut encoder,
            &self.target,
            crate::post::REFERENCE_METERED_UP_TO,
        );
        self.profiler.resolve(&mut encoder);
        self.queue.submit([encoder.finish()]);
        self.profiler.collect(&self.device, true);
        let size = self.target.reference_size();
        let texture = self.target.reference().texture.clone();
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        Some(self.read_image(encoder, &texture, size))
    }

    /// [`Offscreen::reshow_reference`] with the exposure Primary has now. Primary's exposure takes
    /// seconds to follow a sudden change of the light, and the Reference's own is settled at once:
    /// compared with each its own, the two differ by the exposure and not by the light.
    pub fn reshow_reference_as_primary(&mut self) -> Option<Image> {
        self.take_primary_exposure();
        self.reshow_reference()
    }

    /// Gives the Reference view the exposure that Primary has now.
    fn take_primary_exposure(&mut self) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let primary = self.tracer.exposure_state(crate::post::Exposed::Primary);
        let reference = self.tracer.exposure_state(crate::post::Exposed::Reference);
        encoder.copy_buffer_to_buffer(primary, 0, reference, 0, primary.size());
        self.queue.submit([encoder.finish()]);
    }

    /// Everything of this renderer that the Reference of `camera` is made of, bar the scene's
    /// Voxels, as names and readable text (`client lookdev --test-set`, #828): two renderers that
    /// say the same of the same Voxels draw the same mean.
    pub fn reference_inputs(&mut self, camera: &Camera) -> Vec<(&'static str, String)> {
        let sun = self.lit_sun(camera);
        let mut inputs = self.tracer.reference_inputs(camera, &sun, &self.target);
        inputs.push((
            "adapter",
            format!(
                "{} ({}, {})",
                self.info.name, self.info.backend, self.info.driver_info
            ),
        ));
        inputs
    }

    /// The Reference view's mean as it stands, to be kept and shown again
    /// ([`Offscreen::show_reference`]).
    pub fn read_reference_mean(&mut self) -> ReferenceMean {
        let (width, height) = self.target.reference_size();
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let texels = read_texture(
            &self.device,
            &self.queue,
            encoder,
            &self.target.reference_hdr().texture,
            (width, height),
            MEAN_TEXEL_BYTES,
        );
        ReferenceMean {
            width,
            height,
            pre_exposure: self.tracer.reference_pre_exposure(),
            texels,
        }
    }

    /// Shows `mean` as the Reference view of `camera`, under the current [`Stages`](crate::Stages)
    /// and the exposure `exposure` says, and reads it back. The samples drawn since are lost: the
    /// image is `mean`'s. `None` if `mean` is not of this Reference's size.
    pub fn show_reference(
        &mut self,
        camera: &Camera,
        mean: &ReferenceMean,
        exposure: ReferenceExposure,
    ) -> Option<Image> {
        let (width, height) = self.target.reference_size();
        let bytes = width as usize * height as usize * MEAN_TEXEL_BYTES as usize;
        if (mean.width, mean.height) != (width, height) || mean.texels.len() != bytes {
            return None;
        }
        let sun = self.lit_sun(camera);
        self.tracer.light_for_reference(camera, &sun);
        self.tracer.set_reference_pre_exposure(mean.pre_exposure);
        self.queue.write_texture(
            self.target.reference_hdr().texture.as_image_copy(),
            &mean.texels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * MEAN_TEXEL_BYTES),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let first = match exposure {
            ReferenceExposure::Metered => 0,
            ReferenceExposure::Primary => {
                self.take_primary_exposure();
                crate::post::REFERENCE_METERED_UP_TO
            }
        };
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.profiler.begin_frame();
        self.tracer.encode_reference_post(
            &self.device,
            &self.queue,
            &mut self.profiler,
            &mut encoder,
            &self.target,
            first,
        );
        self.profiler.resolve(&mut encoder);
        self.queue.submit([encoder.finish()]);
        self.profiler.collect(&self.device, true);
        let texture = self.target.reference().texture.clone();
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        Some(self.read_image(encoder, &texture, (width, height)))
    }

    /// The most samples one dispatch of the Reference view may take at the size it is traced at
    /// ([`crate::batch::max_samples`]).
    pub fn max_batch_samples(&self) -> u32 {
        self.target.max_batch()
    }

    /// Adds `samples` samples of the reference path tracer in **one dispatch**, without reading
    /// anything back, and waits until the GPU has done it. The accumulation is that of the same
    /// number of [`Offscreen::reference_sample`]s, bit for bit. Returns the samples taken, which
    /// is `samples` up to the cap ([`crate::batch::max_samples`]).
    pub fn reference_batch(&mut self, camera: &Camera, samples: u32) -> u32 {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.profiler.begin_frame();
        let sun = self.lit_sun(camera);
        let taken = self.tracer.encode_reference_batch(
            &self.device,
            &self.queue,
            &mut self.profiler,
            &mut encoder,
            camera,
            &sun,
            &self.target,
            samples,
        );
        self.profiler.resolve(&mut encoder);
        self.queue.submit([encoder.finish()]);
        self.profiler.collect(&self.device, true);
        taken
    }

    /// Draws one frame as a window in Reference mode (`reference`) or Primary mode does, by the
    /// still-frame policy of ADR 0005 (see [`Tracer::encode_frame`]): Primary until the view has
    /// been still for 2 frames, then a batch of the Reference view, which starts over from sample
    /// 0 whenever the camera, the sun, the size or the Planet change. `now` is the time of the
    /// frame on any one clock (it runs the fade). Nothing is read back; the frame is over when
    /// this returns, and its GPU time is in the result.
    pub fn draw_frame(
        &mut self,
        camera: &Camera,
        reference: bool,
        now: std::time::Duration,
    ) -> FrameDrawn {
        let began = std::time::Instant::now();
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.profiler.begin_frame();
        let sun = self.lit_sun(camera);
        let plan = self.tracer.encode_frame(
            &self.device,
            &self.queue,
            &mut self.profiler,
            &mut encoder,
            camera,
            &sun,
            &self.target,
            reference,
            now,
        );
        // The copy to the "window", timed as the window's is, so that a frame costs what it
        // costs there.
        self.present(&mut encoder, plan.fade());
        self.profiler.resolve(&mut encoder);
        self.queue.submit([encoder.finish()]);
        self.profiler.collect(&self.device, true);
        // Without timers `collect` does not wait, and the frame is not over until it has.
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("device poll failed");
        let wall = began.elapsed();
        let reference_ms = self.profiler.times_of_this_frame().and_then(|frame| {
            let timings = self.profiler.timings();
            frame
                .passes
                .iter()
                .find(|&&(pass, _)| timings.passes()[pass].name == "reference")
                .map(|&(_, ms)| ms)
        });
        FrameDrawn {
            plan,
            samples: self.tracer.samples(),
            reference_ms,
            wall,
        }
    }

    /// Records the copy that a window does after the passes of a frame, to a texture of its own:
    /// Primary's image, the Reference view's, or the one fading in over the other by `fade`. It
    /// reads the images and writes none of them, so it never changes the accumulation.
    fn present(&mut self, encoder: &mut wgpu::CommandEncoder, fade: f32) {
        let (width, height) = self.target.resolution().output;
        if self.presenter.is_none() {
            let composite = Composite::new(&self.device, crate::tracer::IMAGE_FORMAT);
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("shown"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: crate::tracer::IMAGE_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let group = composite.group(&self.device, self.target.image(), self.target.reference());
            self.presenter = Some(Presenter {
                composite,
                texture,
                group,
            });
        }
        let presenter = self.presenter.as_ref().expect("made above");
        self.shown_fade = fade;
        presenter.composite.set_fade(&self.queue, fade);
        let view = presenter
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut pass = self.profiler.render_pass(
            encoder,
            "blit",
            &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
        );
        presenter.composite.draw(&mut pass, &presenter.group);
    }

    /// What the window would show for the last [`Offscreen::draw_frame`], at the output
    /// resolution: Primary's image, the Reference view's, or the one fading in over the other.
    ///
    /// # Panics
    /// If no frame has been drawn.
    pub fn shown(&mut self) -> Image {
        let size = self.target.resolution().output;
        let texture = self
            .presenter
            .as_ref()
            .expect("no frame has been drawn")
            .texture
            .clone();
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let rgba = read_texture(&self.device, &self.queue, encoder, &texture, size, 4);
        Image {
            width: size.0,
            height: size.1,
            rgba,
        }
    }

    /// The saved picture of the last [`Offscreen::draw_frame`], made to fit `max`, as the window
    /// makes its own ([`crate::Renderer::capture`]).
    pub fn capture(&mut self, max: (u32, u32)) -> Capture {
        self.capturer.capture(
            &self.device,
            &self.queue,
            (self.target.image(), self.target.reference()),
            self.shown_fade,
            self.target.resolution().output,
            max,
        )
    }

    /// The texture that stands for the window's surface, for a test to paint over.
    #[cfg(test)]
    pub(crate) fn window_texture(&self) -> wgpu::Texture {
        let presenter = self.presenter.as_ref().expect("no frame has been drawn");
        presenter.texture.clone()
    }

    /// The image that Primary's last frame left for the copy pass (the upscaled image), at the
    /// output resolution.
    pub fn primary_image(&mut self) -> Image {
        let size = self.target.resolution().output;
        let texture = self.target.image().texture.clone();
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let rgba = read_texture(&self.device, &self.queue, encoder, &texture, size, 4);
        Image {
            width: size.0,
            height: size.1,
            rgba,
        }
    }

    /// Sets the seed of the reference's random numbers (the default is
    /// [`crate::tracer::RNG_SEED`]) and starts its image over. Another seed gives an independent
    /// image of the same view, with the same expected value.
    pub fn set_reference_seed(&mut self, seed: u32) {
        self.tracer.set_seed(seed);
    }

    /// Builds the Reference view with `options` and starts its image over. For tests; the
    /// default is the player's.
    pub fn set_reference_options(&mut self, options: ReferenceOptions) {
        self.tracer.set_reference_options(&self.device, options);
    }

    /// The cuts of Still views since the renderer was made, by cause (#217): see
    /// [`crate::tracer::Tracer::cuts`].
    pub fn still_cuts(&self) -> crate::still::Cuts {
        self.tracer.cuts()
    }

    /// Samples in the reference image so far.
    pub fn reference_samples(&self) -> u32 {
        self.tracer.samples()
    }

    /// The reference's running mean as the accumulation buffer holds it, in linear light before
    /// the display encoding and the clamp to 0..1: RGB for each pixel of the traced image, rows
    /// from the top (`3 * width * height` floats).
    pub fn read_accumulation(&mut self) -> Vec<f32> {
        let (width, height) = self.target.reference_size();
        let size = u64::from(width) * u64::from(height) * 16;
        let encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let bytes = crate::read_buffer(
            &self.device,
            &self.queue,
            encoder,
            self.target.accum(),
            size,
        );
        let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
        for texel in bytes.as_chunks::<16>().0 {
            for channel in texel[..12].as_chunks::<4>().0 {
                rgb.push(f32::from_le_bytes(*channel));
            }
        }
        rgb
    }

    /// Reads back `texture`, an image `(width, height)` big, after the work recorded in `encoder`,
    /// which ends the frame the profiler is timing (if any).
    fn read_image(
        &mut self,
        mut encoder: wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        (width, height): (u32, u32),
    ) -> Image {
        self.profiler.resolve(&mut encoder);
        let rgba = read_texture(
            &self.device,
            &self.queue,
            encoder,
            texture,
            (width, height),
            4,
        );
        self.profiler.collect(&self.device, true);
        Image {
            width,
            height,
            rgba,
        }
    }

    /// Casts `rays` through the GPU `trace()` and returns the hits, in order.
    pub fn trace_rays(&mut self, rays: &[Ray]) -> Vec<Option<Hit>> {
        self.tracer.trace_rays(&self.device, &self.queue, rays)
    }

    /// [`Self::trace_rays`], with the water entry that a water face at each hit reads (#366): the
    /// hit's own, else the sea's within a metre of sea level and still water elsewhere, by
    /// `metres_over_sea` of each ray.
    pub fn trace_rays_reading_water(
        &mut self,
        rays: &[Ray],
        metres_over_sea: &[f32],
    ) -> Vec<Option<(Hit, brick_store::WaterEntry)>> {
        self.tracer
            .trace_rays_reading_water(&self.device, &self.queue, rays, metres_over_sea)
    }
}

/// The environment variable that makes every `Offscreen` that was not asked for a backend run on
/// one (#50): `hw` or `hw-nearest`, for running the golden and lighting tests on the hardware
/// backend (`BHAYANAK_RT_BACKEND=hw cargo test -p render --release`). An adapter without ray queries
/// runs compute, as everywhere; whatever is unset or else is compute.
pub const BACKEND_VARIABLE: &str = "BHAYANAK_RT_BACKEND";

/// What `Offscreen::new` and the constructors like it run: compute, unless [`BACKEND_VARIABLE`]
/// says another.
fn default_backend() -> RtBackend {
    match std::env::var(BACKEND_VARIABLE).as_deref() {
        Ok("hw") => RtBackend::Hardware,
        Ok("hw-nearest") => RtBackend::HardwareNearest,
        _ => RtBackend::Compute,
    }
}

/// The middle of the first level's regions, in Voxels: where the hardware backend's frame starts
/// before a camera is known.
fn scene_centre(scene: &Scene) -> [f64; 3] {
    scene.levels.first().map_or([0.0; 3], |l| {
        std::array::from_fn(|a| {
            (f64::from(l.occupied_first[a]) + f64::from(l.occupied_end[a])) * 32.0
        })
    })
}
