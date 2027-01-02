//! Rendering to a window surface.

use std::time::Instant;

use crate::camera::Camera;
use crate::capture::{Capture, Capturer, PICTURE_MAX};
use crate::composite::Composite;
use crate::cpu::RenderCpu;
use crate::daylight::{DaySky, LocalFrame, Night};
use crate::debug_view::DebugView;
use crate::fallback::{DeviceWatch, Gpu, StartOptions, start_tracer, switch};
use crate::look::Look;
use crate::offscreen::{Image, half_to_f32, read_texture};
use crate::post::Stages;
use crate::profiler::Profiler;
use crate::scene::{Scene, SceneUpdate};
use crate::still::Plan;
use crate::sun::Sun;
use crate::timing::Timings;
use crate::tracer::{Target, Tracer, View};
use crate::upscale::{DEFAULT_SCALE, Resolution};
use crate::{Result, RtBackend, RtChoice, RtDevice, card, shared_instance};

/// **Debug builds only:** if this environment variable is set, the Planet's first hardware build
/// fails, so that the replacement of the device (#271) can be run on a real window.
#[cfg(debug_assertions)]
const FORCE_FIRST_BUILD_FAILURE: &str = "BHAYANAK_FAIL_FIRST_HARDWARE_BUILD";

/// How the Planet is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Primary visibility, shaded by normal and albedo: cheap and noise-free. It is traced at
    /// a share of the window's size and upscaled over the frames.
    #[default]
    Primary,
    /// The Reference view when the view is Still (ADR 0005): primary visibility while the camera,
    /// the sun or the window change, and once nothing has changed for 2 frames the reference path
    /// tracer, at the output resolution, taking as many samples a frame as fit in 12 ms and
    /// fading in over the last Primary image. Any change cuts to Primary at once.
    Reference,
}

/// Makes the window's surface from an instance (see [`Renderer::adopt`]).
type MakeSurface = Box<dyn Fn(&wgpu::Instance) -> Result<wgpu::Surface<'static>>>;

/// Traces the Planet into an image and presents it.
pub struct Renderer {
    /// What `make_surface` made, which a replacement device (#271) needs made again: see
    /// [`Renderer::adopt`].
    instance: wgpu::Instance,
    make_surface: MakeSurface,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    tracer: Tracer,
    /// What the player asked for and what runs (#50): hardware ray queries, which are the default,
    /// or the compute walk (see [`Renderer::set_backend`]).
    rt: RtChoice,
    /// What the device has of ray queries and why (#260): its features are fixed when it is made,
    /// from the setting of that launch.
    rt_device: RtDevice,
    /// The adapter the device was made on, which a replacement device (#271) is made on too.
    adapter: wgpu::Adapter,
    /// Whether the Planet's first tracer has been built: that build waits for the device, and a
    /// device lost after it ends the client (#271).
    planet_built: bool,
    /// The device was replaced, and egui's textures are not on the new one: see [`Renderer::render`].
    gui_stale: bool,
    /// How many devices have replaced the first (#271).
    replacements: u32,
    /// What the device has said that no error scope took (#271): errors are logged, not panics, and
    /// a lost device is known.
    watch: DeviceWatch,
    /// Where the camera was at the last frame: where the hardware backend's frame starts when the
    /// tracer is built again (a new Planet, or a change of backend).
    camera_position: [f64; 3],
    profiler: Profiler,
    /// What the CPU spent drawing the last frame.
    last_cpu: RenderCpu,
    /// Paints egui's output over the image.
    gui: egui_wgpu::Renderer,
    /// A picture of the next frame was asked for, and the one that was taken.
    capture_asked: bool,
    captured: Option<Image>,
    target: Target,
    /// The share of the window's width and height that primary visibility traces.
    scale: f32,
    mode: Mode,
    /// Primary is drawn though the mode is Reference: see [`Renderer::set_reference_wait`].
    reference_wait: bool,
    sun: Sun,
    /// If set, the sun is at these angles (azimuth, elevation, angular radius) in the camera's local
    /// frame, so it follows the Planet's up (see [`Sun::local`]); `sun` is then not used.
    local_sun: Option<(f32, f32, f32)>,
    /// The sky of the world clock's time of day (see [`Renderer::set_day_sky`]); it replaces the
    /// sun above while there is one.
    day_sky: Option<DaySky>,
    /// The Moon body that drives the Moon's direction, size and phase (#405), in place of the
    /// stand-in sky's moon when #398's Moon body is wired in.
    moon_body: Option<crate::daylight::MoonBody>,
    /// Copies the images to the surface, mixing the Reference view over Primary's as it fades in.
    composite: Composite,
    /// What `composite` reads: the upscaled image and the reference image.
    composite_group: wgpu::BindGroup,
    /// Time zero of the clock that the fade runs on.
    began: Instant,
    /// What the last frame drew.
    plan: Plan,
    /// Makes the saved picture of what the window shows (see [`Renderer::capture`]).
    capturer: Capturer,
    /// Whether the images hold a frame of the Planet that is set, at the size they now are.
    drawn: bool,
}

impl Renderer {
    /// `window` is anything wgpu can make a surface from, e.g. an `Arc<winit::window::Window>`.
    ///
    /// `backend` is how rays find the Planet (#50): the player's setting, and the default is
    /// [`RtBackend::Hardware`]. **The device is made with wgpu's experimental ray-query features
    /// only if `backend` is a hardware one, the adapter has them and the run is not held to none
    /// (`--profile low-end`)** (#260): the compute setting makes a device that cannot choke on
    /// them, and a change of the setting at run time ([`Renderer::set_backend`]) is a change of
    /// the next launch's device ([`Renderer::rt_note`] says so). If the device cannot be made with
    /// them it is made again without, and compute runs. An adapter without them runs the compute
    /// backend, with no error ([`Renderer::rt`] says why).
    pub fn new(
        window: impl Into<wgpu::SurfaceTarget<'static>> + Clone + 'static,
        width: u32,
        height: u32,
        scene: &Scene,
        backend: RtBackend,
    ) -> Result<Self> {
        // The one instance that the card was read through (#646).
        let instance = shared_instance().clone();
        // Kept, so that the surface can be made again for a replacement device (#271): a surface
        // is configured on one device, and the swapchain it holds cannot move to another.
        let make_surface: MakeSurface =
            Box::new(move |instance: &wgpu::Instance| Ok(instance.create_surface(window.clone())?));
        let surface = make_surface(&instance)?;
        // Until a frame is drawn the camera is at the Planet's middle, which the hardware backend's
        // frame starts from.
        let camera_position = [0.0; 3];
        // The device and the tracer are made together (#271): a hardware tracer that fails to build
        // on the device made for it, or loses it, is replaced by compute on a device made without
        // the experimental features, and `rt` and `rt_device` say why.
        let (
            Gpu {
                adapter,
                device,
                queue,
                rt,
                rt_device,
                watch,
            },
            mut tracer,
        ) = start_tracer(
            &instance,
            Some(&surface),
            StartOptions::new(true, backend),
            scene,
            camera_position,
            &Tracer::on_backend,
        )?;
        tracer.set_adapter_ray_queries(rt_device.unavailable.is_none());
        card::warn_if_another(&adapter);
        let mut config = surface
            .get_default_config(&adapter, width.max(1), height.max(1))
            .ok_or("surface is not supported by the adapter")?;
        // The traced image already holds display-encoded values (Lottes and the Grade by default; the plain
        // sRGB curve with the transform off), so present it to a surface that does not
        // encode them a second time.
        let formats = surface.get_capabilities(&adapter).formats;
        if let Some(format) = formats.iter().copied().find(|f| !f.is_srgb()) {
            config.format = format;
        }
        surface.configure(&device, &config);

        let profiler = Profiler::new(&device, &queue);
        let gui = egui_wgpu::Renderer::new(&device, config.format, Default::default());
        let composite = Composite::new(&device, config.format);
        let (target, composite_group) = Self::create_target(
            &device,
            &composite,
            Resolution::scaled((config.width, config.height), DEFAULT_SCALE),
        );
        let capturer = Capturer::new(&device);
        Ok(Self {
            instance,
            make_surface,
            surface,
            config,
            device,
            queue,
            tracer,
            rt,
            rt_device,
            adapter,
            planet_built: false,
            gui_stale: false,
            replacements: 0,
            watch,
            camera_position,
            profiler,
            last_cpu: RenderCpu::default(),
            gui,
            capture_asked: false,
            captured: None,
            target,
            scale: DEFAULT_SCALE,
            mode: Mode::default(),
            reference_wait: false,
            sun: Sun::default(),
            local_sun: Some((
                crate::sun::DEFAULT_AZIMUTH,
                crate::sun::DEFAULT_ELEVATION,
                crate::sun::DEFAULT_ANGULAR_RADIUS,
            )),
            day_sky: None,
            moon_body: None,
            composite,
            composite_group,
            began: Instant::now(),
            plan: Plan::Primary,
            capturer,
            drawn: false,
        })
    }

    /// The images for `resolution`, with the Reference view at the output resolution, and the
    /// bind group of the copy that reads them.
    fn create_target(
        device: &wgpu::Device,
        composite: &Composite,
        resolution: Resolution,
    ) -> (Target, wgpu::BindGroup) {
        let target = Target::with_full_reference(device, resolution);
        let group = composite.group(device, target.image(), target.reference());
        (target, group)
    }

    /// Replaces the Planet being drawn. A new Planet starts the reference image over. **The ray
    /// backend stays what it is** (#50): the tracer that replaces the old one is on the backend that
    /// [`Renderer::rt`] says, its acceleration structures made for the new Planet.
    pub fn set_scene(&mut self, scene: &Scene) -> Result<()> {
        self.switch_tracer(scene, self.tracer.backend())?;
        self.planet_built = true;
        self.drawn = false;
        Ok(())
    }

    /// Rebuilds the tracer for `scene` on `target` (see [`crate::fallback::switch`]), **and if a
    /// hardware tracer fails to build, or the device is lost before the Planet's first build, makes
    /// a new device without ray queries and runs compute** (#271): the failure is logged and kept
    /// in `rt_device`, so that [`Renderer::rt`] and [`Renderer::rt_note`] say why. The Planet's
    /// first build waits for the device; later ones do not, so a rebuild does not stall the frame
    /// thread. A device lost after the first build is the error.
    fn switch_tracer(&mut self, scene: &Scene, target: RtBackend) -> Result<()> {
        let first = !self.planet_built;
        let replacement = switch(
            &self.adapter,
            &self.device,
            &self.queue,
            &self.watch,
            &mut self.tracer,
            scene,
            self.camera_position,
            target,
            first,
            &|tracer, device, queue, scene, camera, backend| {
                // Debug builds only (a release build has no such thing): lets the replacement of
                // the device be run on a real window, with Vulkan validation on, by failing the
                // Planet's first hardware build.
                #[cfg(debug_assertions)]
                if backend.is_hardware()
                    && first
                    && std::env::var_os(FORCE_FIRST_BUILD_FAILURE).is_some()
                {
                    return Err(format!("forced by {FORCE_FIRST_BUILD_FAILURE}").into());
                }
                tracer.switch_backend(device, queue, scene, camera, backend)
            },
        )?;
        if let Some(replacement) = replacement {
            self.adopt(replacement)?;
        }
        self.rt = self.rt_device.choose(
            self.rt.requested,
            self.device.features(),
            &self.device.limits(),
        );
        Ok(())
    }

    /// Takes the device that replaces one whose hardware tracer failed (#271): the tracer is on it
    /// already, and everything else that was made on the old device is made again.
    ///
    /// **The surface is made again, not reconfigured**: a surface holds a swapchain made on its
    /// device, and wgpu-hal's Vulkan `configure` hands the old swapchain, with its fences and
    /// semaphores, to the device that configures it next (`old.release_resources(new_device)`),
    /// which is undefined behaviour for a different `VkDevice`. So a new surface is made from the
    /// instance for the same window, the old one is dropped while the old device is still alive
    /// (wgpu unconfigures a surface it drops, with its own device), and the new one is configured
    /// on the new device. The old device is dropped last, when `self.device` takes the new one.
    fn adopt(&mut self, replacement: crate::fallback::Replacement) -> Result<()> {
        let crate::fallback::Replacement {
            device,
            queue,
            watch,
            why,
            reduced,
        } = replacement;
        let surface = (self.make_surface)(&self.instance)?;
        drop(std::mem::replace(&mut self.surface, surface));
        self.surface.configure(&device, &self.config);
        self.profiler = Profiler::new(&device, &queue);
        self.gui = egui_wgpu::Renderer::new(&device, self.config.format, Default::default());
        self.gui_stale = true;
        self.replacements += 1;
        self.composite = Composite::new(&device, self.config.format);
        self.capturer = Capturer::new(&device);
        self.device = device;
        self.queue = queue;
        self.watch = watch;
        self.recreate_target();
        self.rt_device.on_device = false;
        self.rt_device.build_failed = Some(why);
        if reduced.is_some() {
            self.rt_device.reduced = reduced;
        }
        Ok(())
    }

    /// What makes a device of its own on the renderer's adapter, for the fill of ground (#562),
    /// to be called on a thread that may wait. It is an error where the adapter is no GPU.
    pub fn side_device_maker(
        &self,
    ) -> impl FnOnce() -> std::result::Result<crate::SideDevice, String> + Send + 'static {
        crate::side_device_maker(self.adapter.clone())
    }

    /// Why the device was lost, if it was: the frame loop asks every frame (one atomic load until
    /// it is) and ends the client with the reason, since nothing can be drawn on a lost device.
    /// Before the Planet's first build a lost device is replaced instead ([`Renderer::set_scene`]).
    pub fn device_lost(&self) -> Option<String> {
        if self.planet_built {
            self.watch.lost()
        } else {
            None
        }
    }

    /// How many errors the device has had that no error scope took (#271): logged for the first
    /// few, then only counted. The overlay shows it.
    pub fn gpu_errors(&self) -> u64 {
        self.watch.error_count()
    }

    /// Which way rays find the Planet: what the player asked for and what runs, and why not the
    /// one asked for if it is not (the adapter has no ray queries).
    pub fn rt(&self) -> &RtChoice {
        &self.rt
    }

    /// Why this adapter cannot run ray queries, if it cannot: the compute backend is then the only
    /// one, whatever the setting says.
    pub fn rt_unavailable(&self) -> Option<&str> {
        self.rt_device.unavailable.as_deref()
    }

    /// What the player should know about the device's ray-query features against the setting, if
    /// anything (#260): a restart is needed for hardware ray tracing on a device that was made
    /// without them, the next launch makes a device without them after a switch to compute, or the
    /// device could not be made with them. The overlay says it.
    pub fn rt_note(&self) -> Option<String> {
        self.rt_device.note(self.rt.requested)
    }

    /// Whether the device was made with the ray-query features.
    pub fn device_has_ray_queries(&self) -> bool {
        self.rt_device.on_device
    }

    /// Changes how rays find the Planet to `requested`, for `scene`, which is the Planet being drawn
    /// (what the window draws, and what [`Renderer::update_scene`] has kept up to date): the
    /// player's setting, changed at run time (#50). The tracer is made again for the scene, so this
    /// takes a moment, as a rebuild of the scene does; the sun, the look and the rest of its
    /// settings stay. On an adapter without ray queries the compute backend stays, with no error,
    /// and so it does on a device that was made without them (for the compute setting, #260, or
    /// because it could not be made with them): a switch to hardware is then kept as the setting
    /// and takes effect at the next launch ([`Renderer::rt_note`]).
    pub fn set_backend(&mut self, scene: &Scene, requested: RtBackend) -> Result<()> {
        let rt = self
            .rt_device
            .choose(requested, self.device.features(), &self.device.limits());
        if rt.active != self.tracer.backend() {
            self.switch_tracer(scene, rt.active)?;
        }
        // What runs may not be what was chosen, if the hardware tracer failed to build just now.
        self.rt = self
            .rt_device
            .choose(requested, self.device.features(), &self.device.limits());
        Ok(())
    }

    /// Brings the GPU copy of the Planet up to date with `scene`, after `update` (the result of
    /// [`Scene::update`]) changed it. This starts the reference image over.
    pub fn update_scene(&mut self, scene: &Scene, update: &SceneUpdate) -> Result<()> {
        self.tracer
            .update_scene(&self.device, &self.queue, scene, update)
    }

    /// Says that the player's Edit changed `bricks` (when it was made, not when the scene thread's
    /// patch of it arrives), so that the radiance cache follows the light round them faster (see
    /// [`Tracer::edit_made`]); streaming loads and moves of the scene are not Edits.
    pub fn edit_made(&mut self, bricks: &[brick_store::BrickCoord]) {
        self.tracer.edit_made(bricks);
    }

    /// Bytes of GPU memory that the Planet's bricks take.
    pub fn scene_bytes(&self) -> u64 {
        self.tracer.scene_bytes()
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Switches how the Planet is drawn.
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    /// Holds the Reference view back (or lets it start) in Reference mode: while the client waits
    /// for the scene to reach a camera that has stopped (#217), what is drawn is Primary, and the
    /// Reference view starts, from sample 0, in the frame after this is false.
    pub fn set_reference_wait(&mut self, wait: bool) {
        self.reference_wait = wait;
    }

    pub fn debug_view(&self) -> DebugView {
        self.tracer.debug_view()
    }

    /// Chooses what is drawn: the lit image, or one of the debug views. The reference image
    /// keeps accumulating whichever is chosen.
    pub fn set_debug_view(&mut self, view: DebugView) {
        self.tracer.set_debug_view(view);
    }

    /// The GPU time of each pass, as of a frame or two ago. Where the device has no timestamp
    /// queries there are none ([`Renderer::timers_supported`]).
    pub fn timings(&self) -> &Timings {
        self.profiler.timings()
    }

    /// Bytes of the Planet written to the GPU so far: what the buffers were made from, and what
    /// each [`Renderer::update_scene`] wrote.
    pub fn uploaded_bytes(&self) -> u64 {
        self.tracer.uploaded_bytes()
    }

    /// The device's brick page layout and scene budget (#438).
    pub fn scene_paging(&self) -> crate::paging::ScenePaging {
        self.tracer.paging()
    }

    /// The most words an unpaged buffer of the scene may have on this device (see
    /// [`Scene::set_buffer_limit`](crate::Scene::set_buffer_limit)).
    pub fn buffer_limit_words(&self) -> usize {
        self.tracer.paging().single_buffer_words
    }

    /// The most bytes of GPU memory the scene's buffers have taken at once while a buffer grew
    /// (the old buffer and the new one both counted), and while a rebuilt scene was made; each 0
    /// if it has not happened.
    pub fn peak_growth_bytes(&self) -> u64 {
        self.tracer.peak_growth_bytes()
    }

    pub fn peak_rebuild_bytes(&self) -> u64 {
        self.tracer.peak_rebuild_bytes()
    }

    /// How frames are presented, which says whether acquiring one waits for vertical sync.
    pub fn present_mode(&self) -> wgpu::PresentMode {
        self.config.present_mode
    }

    /// What the CPU spent in the last call to [`Renderer::render`], by part.
    pub fn last_cpu(&self) -> RenderCpu {
        self.last_cpu
    }

    /// Whether the device can time passes.
    pub fn timers_supported(&self) -> bool {
        self.profiler.supported()
    }

    /// Keeps every pass time from now on, for a report over many frames.
    pub fn set_keep_history(&mut self, keep: bool) {
        self.profiler.set_keep_history(keep);
    }

    /// Changes the sun. In reference mode this starts the image over.
    pub fn set_sun(&mut self, sun: Sun) {
        if self.local_sun.is_some() || self.day_sky.is_some() || sun != self.sun {
            self.tracer.sun_changed();
        }
        self.sun = sun;
        self.local_sun = None;
        self.day_sky = None;
    }

    /// Puts the sun at `azimuth` and `elevation` radians in the camera's local frame, `radius`
    /// radians wide: it follows the local up, so it stays at the same height in the sky over the
    /// whole Planet ([`Sun::local`]). In reference mode this starts the image over when it moves.
    pub fn set_local_sun(&mut self, azimuth: f32, elevation: f32, radius: f32) {
        if self.day_sky.is_some() || self.local_sun != Some((azimuth, elevation, radius)) {
            self.tracer.sun_changed();
        }
        self.local_sun = Some((azimuth, elevation, radius));
        self.day_sky = None;
    }

    /// Puts the sky at the world clock's time of day (#203): the sun, the moon, the night's floor
    /// and the stars, in the camera's local frame ([`LocalFrame::of`]), so they keep their place in
    /// the sky over the whole Planet. It replaces [`Renderer::set_sun`] and
    /// [`Renderer::set_local_sun`]. Call it every frame with what `Daylight::step` said:
    /// **`jumped` is what tells the light's caches that the sun was put somewhere** (the clock was
    /// set, or the step was big) and makes them forget at once; a sky that only drifted on from the
    /// last frame's is followed by the caches' normal updates, and the upscaler's history goes on.
    /// The Reference view starts over whenever the sky changes at all.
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

    /// Sets the Moon body that drives the Moon's direction, its size and its phase (#405), or
    /// `None` for the stand-in sky's moon. #398's Moon body will call this with its body.
    pub fn set_moon_body(&mut self, body: Option<crate::daylight::MoonBody>) {
        self.moon_body = body;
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

    /// Pins the water's tier, or gives it back to the machine with `None` (the debug key and the
    /// `BHAYANAK_WATER_TIER` pin).
    pub fn pin_water_tier(&mut self, tier: Option<crate::WaterTier>) {
        self.tracer.pin_water_tier(tier);
    }

    /// Sets the wind the water's waves are weighted by (metres a second in the Planet's frame), or
    /// `None` for the Weather's. For look-dev.
    pub fn set_water_wind(&mut self, wind: Option<[f32; 3]>) {
        self.tracer.set_water_wind(wind);
    }

    /// The sun, the night and the dawn haze for a frame seen from `camera`.
    fn sky_for(&self, camera: &Camera) -> (Sun, Night, f32) {
        if let Some(sky) = &self.day_sky {
            let frame = LocalFrame::of(camera);
            let night = match self.moon_body {
                Some(body) => sky.night_in(&frame).with_moon_body(body),
                None => sky.night_in(&frame),
            };
            return (sky.sun_in(&frame), night, sky.dawn_haze());
        }
        let sun = match self.local_sun {
            Some((azimuth, elevation, radius)) => Sun::local(camera, azimuth, elevation, radius),
            None => self.sun,
        };
        (sun, Night::NONE, 1.0)
    }

    /// How many times the sun has jumped: see [`Tracer::sun_epoch`](crate::tracer::Tracer::sun_epoch).
    pub fn sun_epoch(&self) -> u64 {
        self.tracer.sun_epoch()
    }

    /// Sets how much the Weather's humidity thickens the haze (see [`Tracer::set_humid_haze`]).
    pub fn set_humid_haze(&mut self, thickening: f32) {
        self.tracer.set_humid_haze(thickening);
    }

    /// Sets the light's palette (see [`Look`]).
    pub fn set_look(&mut self, look: Look) {
        self.tracer.set_look(look);
    }

    /// Sets the height of the Planet's ground along the up, in Voxels, which the atmosphere
    /// measures the camera's height from: the Planet's radius over the Planet (see
    /// [`Tracer::set_ground_level`]).
    pub fn set_ground_level(&mut self, voxels: f64) {
        self.tracer.set_ground_level(voxels);
    }

    /// Sets the Planet's sea radius to `voxels` Voxels and scales the atmosphere's air with it
    /// (#397): the ground level and the air's top, scale heights and scattering all follow the
    /// Planet's radius.
    pub fn set_planet_radius(&mut self, voxels: f64) {
        self.tracer.set_planet_radius(voxels);
    }

    /// Sets the Weather that Primary's clouds draw (#335); the Reference view has none until slice
    /// 4 of `docs/clouds.md`. [`Weather::Clear`] draws none.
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

    /// Sets the player's cap on the clouds' quality (#337): Auto, the default, has none, and the
    /// controller steps the quality by the measured time of the cloud passes under it.
    pub fn set_cloud_quality(&mut self, quality: crate::cloud_control::CloudQuality) {
        self.tracer.set_cloud_quality(quality);
    }

    pub fn cloud_quality(&self) -> crate::cloud_control::CloudQuality {
        self.tracer.cloud_quality()
    }

    /// Sets the rate the machine is aimed at, in frames a second (the display's refresh rate): the
    /// clouds' budget is 8% of that frame's time.
    pub fn set_cloud_target_hz(&mut self, hz: f64) {
        self.tracer.set_cloud_target_hz(hz);
    }

    /// The tier the clouds draw at, and where the controller is on its ladder.
    pub fn cloud_tier(&self) -> crate::clouds::CloudTier {
        self.tracer.cloud_tier()
    }

    pub fn cloud_status(&self) -> crate::cloud_control::Status {
        self.tracer.cloud_status()
    }

    /// Switches the stages of the art direction (see [`Stages`]).
    pub fn set_stages(&mut self, stages: Stages) {
        self.tracer.set_stages(stages);
    }

    pub fn stages(&self) -> Stages {
        self.tracer.stages()
    }

    /// Samples in the reference image so far, to show on screen.
    pub fn samples(&self) -> u32 {
        self.tracer.samples()
    }

    /// Samples that the last frame added to the reference image, for the overlay: 0 for a frame
    /// that showed Primary.
    pub fn samples_per_frame(&self) -> u32 {
        self.plan.samples()
    }

    /// The size the reference image is traced at, which a resize changes (and so restarts it).
    pub fn reference_size(&self) -> (u32, u32) {
        self.target.reference_size()
    }

    /// What the reference image would be of with the view from `camera`: it starts over when this
    /// changes (see [`View`]), so comparing it from frame to frame tells whether the view is still.
    pub fn view(&self, camera: &Camera) -> View {
        let (sun, night, dawn) = self.sky_for(camera);
        View::new(
            camera,
            &sun,
            &night,
            dawn * self.tracer.humid_haze(),
            &self.target,
        )
    }

    /// Reconfigures the surface and the images. Zero-sized windows (minimised) are ignored.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.recreate_target();
    }

    /// [`Renderer::resize`], if the size is not already this.
    pub fn resize_if_changed(&mut self, width: u32, height: u32) {
        if (width, height) != (self.config.width, self.config.height) {
            self.resize(width, height);
        }
    }

    /// The share of the window's width and height that primary visibility traces.
    pub fn render_scale(&self) -> f32 {
        self.scale
    }

    /// Traces primary visibility at `scale` of the window's width and height (0.5 is the default,
    /// 1.0 traces every pixel); the upscaler fills in the rest. The reference path tracer traces
    /// every pixel of the window, whatever the scale is.
    pub fn set_render_scale(&mut self, scale: f32) {
        if scale.is_finite() && scale > 0.0 && scale != self.scale {
            self.scale = scale;
            self.recreate_target();
        }
    }

    fn recreate_target(&mut self) {
        let resolution = Resolution::scaled((self.config.width, self.config.height), self.scale);
        (self.target, self.composite_group) =
            Self::create_target(&self.device, &self.composite, resolution);
        self.tracer.reset_accumulation();
        self.drawn = false;
    }

    /// The picture of what the window shows, without what egui painted over it, made to fit
    /// [`PICTURE_MAX`] (#831). It records and submits one copy and waits for nothing: read the
    /// [`Capture`] on another thread. `None` if no frame of this Planet has been drawn at this
    /// size, or the device is lost.
    pub fn capture(&mut self) -> Option<Capture> {
        if !self.drawn || self.watch.lost().is_some() {
            return None;
        }
        Some(self.capturer.capture(
            &self.device,
            &self.queue,
            (self.target.image(), self.target.reference()),
            self.plan.fade(),
            (self.config.width, self.config.height),
            PICTURE_MAX,
        ))
    }

    /// Traces the view from `camera` and presents it: in reference mode, one more sample of the
    /// image, which starts over if the camera moved. A frame that cannot be acquired is
    /// skipped. A suboptimal surface is reconfigured after its frame is presented.
    ///
    /// `gui` is what egui drew this frame, with the context that drew it, to paint over the
    /// image. Pass `None` to draw no overlay at all: nothing of egui is run or painted.
    pub fn render(&mut self, camera: &Camera, mut gui: Option<(&egui::Context, egui::FullOutput)>) {
        if self.gui_stale
            && let Some((ctx, _)) = &gui
        {
            // The new device has none of egui's textures (the font atlas), which egui sends once.
            resend_egui_textures(ctx, self.replacements);
            self.gui_stale = false;
            // This frame has no overlay: egui sends the atlas with its next pass.
            if let Some((_, output)) = &mut gui {
                output.textures_delta.clear();
            }
            gui = None;
        }
        // egui sends each texture change once, so it is applied even if the frame is skipped.
        let freed = gui.as_mut().map(|(_, output)| {
            for (id, deltas) in std::mem::take(&mut output.textures_delta.set) {
                for delta in deltas {
                    self.gui
                        .update_texture(&self.device, &self.queue, id, &delta);
                }
            }
            std::mem::take(&mut output.textures_delta.free)
        });
        self.draw(camera, gui);
        for id in freed.into_iter().flatten() {
            self.gui.free_texture(&id);
        }
    }

    /// Has the next [`Renderer::render`] draw into an image instead of the window, for
    /// [`Renderer::take_capture`]: a picture of the game as it draws it, at the size last given to
    /// [`Renderer::resize`], whether or not the window can be seen. It stalls that frame.
    pub fn capture_next_frame(&mut self) {
        self.capture_asked = true;
    }

    /// The picture that was asked for, once: tightly packed RGBA8, rows from the top. `None` if no
    /// frame was drawn since, or the surface's format is not one of 8 bits a channel.
    pub fn take_capture(&mut self) -> Option<Image> {
        self.captured.take()
    }

    fn draw(&mut self, camera: &Camera, gui: Option<(&egui::Context, egui::FullOutput)>) {
        self.camera_position = camera.position;
        if std::mem::take(&mut self.capture_asked) {
            self.captured = self.draw_to_image(camera, gui);
            return;
        }
        let acquiring = Instant::now();
        let texture = self.surface.get_current_texture();
        self.last_cpu = RenderCpu {
            acquire_ms: acquiring.elapsed().as_secs_f64() * 1e3,
            ..RenderCpu::default()
        };
        let (frame, suboptimal) = match texture {
            wgpu::CurrentSurfaceTexture::Success(frame) => (frame, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => (frame, true),
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => return,
        };
        let encoding = Instant::now();
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let (encoder, mut commands) = self.encode(camera, gui, &view);
        commands.push(encoder.finish());
        self.queue.submit(commands);
        self.drawn = true;
        self.profiler.collect(&self.device, false);
        self.last_cpu.encode_ms = encoding.elapsed().as_secs_f64() * 1e3;
        let presenting = Instant::now();
        self.queue.present(frame);
        self.last_cpu.present_ms = presenting.elapsed().as_secs_f64() * 1e3;
        // The surface cannot be reconfigured while a frame is alive, so this waits until
        // the frame has been presented.
        if suboptimal {
            self.surface.configure(&self.device, &self.config);
        }
    }

    /// [`Renderer::draw`] into a texture of the window's size, read back.
    fn draw_to_image(
        &mut self,
        camera: &Camera,
        gui: Option<(&egui::Context, egui::FullOutput)>,
    ) -> Option<Image> {
        let format = self.config.format;
        let Some(texel) = Texel::of(format) else {
            eprintln!("capture: no picture can be made of a surface in {format:?}");
            return None;
        };
        let (width, height) = (self.config.width, self.config.height);
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("capture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let (encoder, commands) = self.encode(camera, gui, &view);
        self.queue.submit(commands);
        let read = read_texture(
            &self.device,
            &self.queue,
            encoder,
            &texture,
            (width, height),
            texel.bytes(),
        );
        // The view is traced, so a saved picture can be made of it.
        self.drawn = true;
        self.profiler.collect(&self.device, false);
        let rgba = texel.to_rgba8(read);
        Some(Image {
            width,
            height,
            rgba,
        })
    }

    /// Records the frame into `view`: the traced Planet, then egui over it. Returns its encoder and
    /// the commands to submit before it.
    fn encode(
        &mut self,
        camera: &Camera,
        gui: Option<(&egui::Context, egui::FullOutput)>,
        view: &wgpu::TextureView,
    ) -> (wgpu::CommandEncoder, Vec<wgpu::CommandBuffer>) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.profiler.begin_frame();
        let (sun, night, dawn) = self.sky_for(camera);
        self.tracer.set_night(night);
        self.tracer.set_dawn_haze(dawn);
        self.plan = self.tracer.encode_frame(
            &self.device,
            &self.queue,
            &mut self.profiler,
            &mut encoder,
            camera,
            &sun,
            &self.target,
            self.mode == Mode::Reference && !self.reference_wait,
            self.began.elapsed(),
        );
        self.composite.set_fade(&self.queue, self.plan.fade());
        {
            let mut pass = self.profiler.render_pass(
                &mut encoder,
                "blit",
                &color_attachment(view, wgpu::LoadOp::Clear(wgpu::Color::BLACK)),
            );
            self.composite.draw(&mut pass, &self.composite_group);
        }
        let mut commands = Vec::new();
        if let Some((ctx, output)) = gui {
            let paint_jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
            let screen = egui_wgpu::ScreenDescriptor {
                size_in_pixels: [self.config.width, self.config.height],
                pixels_per_point: output.pixels_per_point,
            };
            commands = self.gui.update_buffers(
                &self.device,
                &self.queue,
                &mut encoder,
                &paint_jobs,
                &screen,
            );
            let pass = self.profiler.render_pass(
                &mut encoder,
                "overlay",
                &color_attachment(view, wgpu::LoadOp::Load),
            );
            self.gui
                .render(&mut pass.forget_lifetime(), &paint_jobs, &screen);
        }
        self.profiler.resolve(&mut encoder);
        (encoder, commands)
    }
}

/// How a surface's format keeps a pixel, for [`Renderer::take_capture`].
#[derive(Clone, Copy)]
enum Texel {
    Rgba8,
    Bgra8,
    /// What some Wayland compositors offer first. It holds display-encoded values too.
    Rgba16Float,
}

impl Texel {
    fn of(format: wgpu::TextureFormat) -> Option<Self> {
        match format.remove_srgb_suffix() {
            wgpu::TextureFormat::Rgba8Unorm => Some(Self::Rgba8),
            wgpu::TextureFormat::Bgra8Unorm => Some(Self::Bgra8),
            wgpu::TextureFormat::Rgba16Float => Some(Self::Rgba16Float),
            _ => None,
        }
    }

    fn bytes(self) -> u32 {
        match self {
            Self::Rgba8 | Self::Bgra8 => 4,
            Self::Rgba16Float => 8,
        }
    }

    /// `read` as opaque RGBA8.
    fn to_rgba8(self, mut read: Vec<u8>) -> Vec<u8> {
        if let Self::Rgba16Float = self {
            let byte = |pair: &[u8]| {
                let value = half_to_f32(u16::from_le_bytes([pair[0], pair[1]]));
                (value.clamp(0.0, 1.0) * 255.0).round() as u8
            };
            read = read
                .as_chunks::<8>()
                .0
                .iter()
                .flat_map(|p| [byte(&p[0..2]), byte(&p[2..4]), byte(&p[4..6]), 255])
                .collect();
        }
        for pixel in read.as_chunks_mut::<4>().0 {
            if let Self::Bgra8 = self {
                pixel.swap(0, 2);
            }
            pixel[3] = 255;
        }
        read
    }
}

/// Makes `ctx` send its textures (the font atlas) again with the next pass, for a device that has
/// none (#271): new font definitions make egui rebuild its fonts, and a rebuilt atlas goes out in
/// full. egui does nothing for definitions equal to what it has, so each replacement adds an unused
/// font of its own, named by `generation`.
///
/// The new definitions start from the ones `ctx` has, so the fonts that were installed (the menus',
/// #830) stay. Call it only after a pass, as egui has no fonts before one.
pub fn resend_egui_textures(ctx: &egui::Context, generation: u32) {
    const MARK: &str = "after device replacement ";
    let mut fonts = ctx.fonts(|f| f.definitions().clone());
    // The last replacement's goes, so they do not pile up.
    fonts.font_data.retain(|name, _| !name.starts_with(MARK));
    if let Some(data) = fonts.font_data.values().next().cloned() {
        fonts.font_data.insert(format!("{MARK}{generation}"), data);
    }
    ctx.set_fonts(fonts);
}

/// The attachment of a render pass that draws to `view` and keeps the result.
fn color_attachment(
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> [Option<wgpu::RenderPassColorAttachment<'_>>; 1] {
    [Some(wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations {
            load,
            store: wgpu::StoreOp::Store,
        },
    })]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The font atlas goes out in full again after `resend_egui_textures`, once per call, with
    /// no other change to what egui draws.
    #[test]
    fn egui_sends_its_font_atlas_again_after_a_device_replacement() {
        let ctx = egui::Context::default();
        // A font of the caller's own, in a family of its own, as the menus have.
        let mut own = egui::FontDefinitions::default();
        let family = egui::FontFamily::Name("own".into());
        let data = own.font_data.values().next().cloned().unwrap();
        own.font_data.insert("own font".to_string(), data);
        own.families
            .insert(family.clone(), vec!["own font".to_string()]);
        ctx.set_fonts(own);
        let pass = |ctx: &egui::Context| {
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                egui::Area::new(egui::Id::unique("a")).show(ctx, |ui| {
                    ui.label("text");
                });
            })
        };
        let atlas_sets = |mut out: egui::FullOutput| {
            let sets = out
                .textures_delta
                .set
                .iter()
                .filter(|(id, deltas)| {
                    **id == egui::TextureId::default() && deltas.iter().any(|d| d.pos.is_none())
                })
                .count();
            out.textures_delta.clear();
            sets
        };
        assert_eq!(atlas_sets(pass(&ctx)), 1, "the first pass sends it");
        assert_eq!(atlas_sets(pass(&ctx)), 0, "and then it is not sent again");
        for generation in 1..=2 {
            resend_egui_textures(&ctx, generation);
            // The first pass after the new definitions, not a later one: the frame in between
            // skips the overlay (`Renderer::render`), so no pass is drawn with a missing atlas.
            assert_eq!(
                atlas_sets(pass(&ctx)),
                1,
                "replacement {generation} sends the atlas in full with the next pass"
            );
            let fonts = ctx.fonts(|f| f.definitions().clone());
            assert_eq!(fonts.families[&family], ["own font"]);
            assert!(fonts.font_data.contains_key("own font"));
            let marks = fonts
                .font_data
                .keys()
                .filter(|name| name.starts_with("after device replacement"))
                .count();
            assert_eq!(marks, 1, "the marks do not pile up");
        }
    }
}
