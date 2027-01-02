//! The hardware tracer that fails, or loses its device, at start falls back to compute (#271).
//!
//! #260 made a failed *request* for the ray-query device fall back. A driver can also accept the
//! experimental device and then fail it while the hardware tracer is first built (a BLAS, the TLAS
//! or a ray-query pipeline that does not validate, a device that is lost), and the owner's rule is
//! that the game never fails to start. So:
//!
//! - [`DeviceWatch`] is installed on the window's device: an uncaptured-error handler that logs
//!   what wgpu would panic with, and a device-lost callback that records it.
//! - [`guarded`] runs a build inside error scopes and waits for the device, so that what a build
//!   got wrong is an `Err` with a reason, never a panic or a silent bad device.
//! - [`start`] is the control flow, free of wgpu so that it is tested with no GPU: build on the
//!   device made for the setting, and if a hardware build fails, make a device without the
//!   experimental features and build compute on it, once.
//! - [`start_tracer`] is [`start`] on real devices; its `build` is the seam where the tests inject
//!   failures (a window cannot be made on CI).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::scene::Scene;
use crate::tracer::Tracer;
use crate::{Result, RtBackend, RtChoice, RtDevice, make_device, request_gpu_for, request_on};

/// How many uncaptured errors the watch keeps for [`guarded`] to quote: a broken pass can make one
/// a frame.
const KEPT_ERRORS: usize = 16;

/// How many uncaptured errors are logged; the rest are counted, and the overlay shows the count.
pub const LOGGED_ERRORS: u64 = 5;

#[derive(Default)]
struct Seen {
    /// What wgpu reported outside every error scope, oldest first, up to [`KEPT_ERRORS`].
    errors: Vec<String>,
    /// Why the device was lost, if it was.
    lost: Option<String>,
}

#[derive(Default)]
struct Record {
    seen: Mutex<Seen>,
    /// How many errors there were, kept or not: read every frame by the overlay, so no lock.
    error_count: AtomicU64,
    /// Whether the device was lost: read every frame by the frame loop, so no lock.
    lost: AtomicBool,
}

/// What a device has said that no error scope took (#271). Clones share one record.
#[derive(Clone, Default)]
pub struct DeviceWatch {
    record: Arc<Record>,
}

impl std::fmt::Debug for DeviceWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceWatch")
            .field("lost", &self.lost())
            .field("errors", &self.error_count())
            .finish()
    }
}

impl DeviceWatch {
    /// Makes `device` report to a new watch: **an error that no scope takes is counted, and the
    /// first [`LOGGED_ERRORS`] are logged, not a panic** (wgpu's default), and a lost device is
    /// recorded and logged. Only the game's window installs it, through [`start_tracer`] and
    /// [`switch`] (the tests of those do too): the bench's and the goldens' devices, and the other
    /// tests', keep the panic, which is how they notice a validation error.
    pub fn install(device: &wgpu::Device) -> Self {
        let watch = Self::default();
        let record = Arc::clone(&watch.record);
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            let n = record.error_count.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= LOGGED_ERRORS {
                eprintln!("warning: GPU error, carrying on ({n}): {error}");
                if n == LOGGED_ERRORS {
                    eprintln!("warning: further GPU errors are counted (the overlay shows how many), not logged");
                }
            }
            let mut seen = record.seen.lock().unwrap_or_else(|e| e.into_inner());
            if seen.errors.len() < KEPT_ERRORS {
                seen.errors.push(error.to_string());
            }
        }));
        let record = Arc::clone(&watch.record);
        device.set_device_lost_callback(move |reason, message| {
            // A device that is dropped on purpose (the one that a failed hardware tracer
            // replaces) says Destroyed: not news.
            if reason != wgpu::DeviceLostReason::Destroyed {
                eprintln!("warning: GPU device lost ({reason:?}): {message}");
            }
            let mut seen = record.seen.lock().unwrap_or_else(|e| e.into_inner());
            seen.lost
                .get_or_insert_with(|| format!("{reason:?}: {message}"));
            record.lost.store(true, Ordering::Release);
        });
        watch
    }

    /// Why the device was lost, if it was. One atomic load while it is not: the frame loop asks
    /// every frame.
    pub fn lost(&self) -> Option<String> {
        if !self.record.lost.load(Ordering::Acquire) {
            return None;
        }
        self.lock().lost.clone()
    }

    /// How many errors the device has had that no error scope took.
    pub fn error_count(&self) -> u64 {
        self.record.error_count.load(Ordering::Relaxed)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Seen> {
        self.record.seen.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Forgets the errors kept so far (the count stays).
    fn clear_errors(&self) {
        self.lock().errors.clear();
    }

    /// Takes the errors kept so far.
    fn take_errors(&self) -> Vec<String> {
        std::mem::take(&mut self.lock().errors)
    }
}

/// Runs `build` on `device`, which must be the calling thread's to build on (error scopes are per
/// thread), and says why it did not work if it did not: `build` returned an error, panicked, got a
/// validation, out-of-memory or internal error from wgpu, or the device was lost. With `wait` the
/// device is polled to idle first, so that work that `build` submitted has run and a device that
/// died under it is known; a rebuild of the scene while the game runs does not wait (it would stall
/// the frame thread), and a lost device shows in the next check.
///
/// Whatever `build` made is dropped by the caller when this is an `Err`: the value is returned only
/// when nothing was wrong.
pub fn guarded<T>(
    device: &wgpu::Device,
    watch: &DeviceWatch,
    wait: bool,
    build: impl FnOnce() -> Result<T>,
) -> std::result::Result<T, String> {
    // What the device said before this build is not this build's.
    watch.clear_errors();
    let earlier = watch.error_count();
    let scopes = [
        device.push_error_scope(wgpu::ErrorFilter::Validation),
        device.push_error_scope(wgpu::ErrorFilter::OutOfMemory),
        device.push_error_scope(wgpu::ErrorFilter::Internal),
    ];
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(build));
    let mut problems = Vec::new();
    if wait && let Err(e) = device.poll(wgpu::PollType::wait_indefinitely()) {
        problems.push(format!("the device did not finish the build: {e}"));
    }
    // Popped in the reverse order of the pushes.
    for scope in scopes.into_iter().rev() {
        if let Some(error) = pollster::block_on(scope.pop()) {
            problems.push(error.to_string());
        }
    }
    if watch.error_count() > earlier {
        problems.extend(watch.take_errors());
    }
    if let Some(lost) = watch.lost() {
        problems.push(format!("the device was lost ({lost})"));
    }
    match outcome {
        Err(panic) => {
            let what = panic
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "no message".to_string());
            // What the device said is the likelier cause (a lost device makes a build panic).
            problems.push(format!("it panicked: {what}"));
            Err(problems.join("; "))
        }
        Ok(Err(e)) => {
            problems.insert(0, e.to_string());
            Err(problems.join("; "))
        }
        Ok(Ok(built)) if problems.is_empty() => Ok(built),
        Ok(Ok(_)) => Err(problems.join("; ")),
    }
}

/// The start of a launch: `make` makes a device and says which backend runs on it, `build` builds
/// the tracer on it (the hardware one's build is guarded, so a failure is an `Err`).
///
/// `make(None)` is the device for the setting. If the backend on it is a hardware one and `build`
/// fails, the device is dropped, a warning says why, and `make(Some(why))` makes the device again
/// **without** the experimental features and with the reason, on which compute is built, once. A
/// failure of the compute build is the error: there is nothing left to fall back to. A compute
/// device from the start is built once, with no retry.
pub fn start<G, T>(
    mut make: impl FnMut(Option<&str>) -> Result<(G, RtBackend)>,
    mut build: impl FnMut(&G, RtBackend) -> std::result::Result<T, String>,
) -> Result<(G, RtBackend, T)> {
    let (gpu, backend) = make(None)?;
    match build(&gpu, backend) {
        Ok(tracer) => Ok((gpu, backend, tracer)),
        Err(why) if backend.is_hardware() => {
            eprintln!(
                "warning: the hardware tracer could not be built ({why}); \
                 running compute on a device without ray queries"
            );
            drop(gpu);
            let (gpu, backend) = make(Some(&why))?;
            match build(&gpu, backend) {
                Ok(tracer) => Ok((gpu, backend, tracer)),
                Err(again) => Err(format!(
                    "the compute tracer could not be built either ({again}), after the \
                     hardware tracer failed ({why})"
                )
                .into()),
            }
        }
        Err(why) => Err(why.into()),
    }
}

/// A device, its queue and what it can do: what [`start_tracer`] makes.
pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub rt: RtChoice,
    pub rt_device: RtDevice,
    pub watch: DeviceWatch,
}

/// The build of a tracer for a scene on a backend: [`Tracer::on_backend`], or a test's failure.
pub type TracerBuild<'a> =
    dyn Fn(&wgpu::Device, &wgpu::Queue, &Scene, [f64; 3], RtBackend) -> Result<Tracer> + 'a;

/// What a launch asks of [`start_tracer`].
#[derive(Clone, Copy, Debug)]
pub struct StartOptions {
    /// Whether the device has timestamp queries where the adapter does.
    pub timers: bool,
    /// The player's setting.
    pub backend: RtBackend,
    /// **For tests:** takes the adapter to have ray queries, though it may not (CI's lavapipe may
    /// not), so that the hardware tracer's build is tried, and a test's `build` fails it. The
    /// device is then made without the features, and `build` must not need them.
    #[cfg(test)]
    pub assume_ray_queries: bool,
}

impl StartOptions {
    /// The options of a launch: with timers if the adapter has them, for the setting `backend`.
    pub fn new(timers: bool, backend: RtBackend) -> Self {
        Self {
            timers,
            backend,
            #[cfg(test)]
            assume_ray_queries: false,
        }
    }
}

/// A device for the setting and a tracer for `scene` on it, and **a launch that survives a
/// hardware tracer that fails** (#271): see [`start`]. The device is made as [`request_gpu_for`]
/// does (with the retries of #260 and #271 for the request itself), and `build` is how a tracer is
/// made on it: [`Tracer::on_backend`] for the game, a failure for a test. `rt_device.build_failed`
/// says why when the fallback ran, which the log and the overlay show.
pub fn start_tracer(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
    options: StartOptions,
    scene: &Scene,
    camera: [f64; 3],
    build: &TracerBuild<'_>,
) -> Result<(Gpu, Tracer)> {
    let (gpu, _, tracer) = start(
        |failure| {
            // After a failed build, the compute setting: no ray-query features, no opt-in.
            let asked = if failure.is_some() {
                RtBackend::Compute
            } else {
                options.backend
            };
            let (adapter, device, queue, mut rt, mut rt_device) =
                request_gpu_for(instance, surface, options.timers, asked, false)?;
            let watch = DeviceWatch::install(&device);
            #[cfg(test)]
            if options.assume_ray_queries && failure.is_none() && asked.is_hardware() {
                rt.active = asked;
                rt.fallback = None;
                rt_device.on_device = true;
            }
            if let Some(why) = failure {
                rt_device.build_failed = Some(why.to_string());
                rt = rt_device.choose(options.backend, device.features(), &device.limits());
            }
            let active = rt.active;
            Ok((
                Gpu {
                    adapter,
                    device,
                    queue,
                    rt,
                    rt_device,
                    watch,
                },
                active,
            ))
        },
        |gpu, active| {
            // Both are guarded (#271): the handler that logs instead of panicking is on this
            // device, and a compute build that raises an error must be an error, as it was a panic.
            guarded(&gpu.device, &gpu.watch, true, || {
                build(&gpu.device, &gpu.queue, scene, camera, active)
            })
        },
    )?;
    Ok((gpu, tracer))
}

/// How a tracer is rebuilt on a device for a scene and a backend: [`Tracer::switch_backend`], or a
/// test's failure.
pub type SwitchBuild<'a> = dyn Fn(&mut Tracer, &wgpu::Device, &wgpu::Queue, &Scene, [f64; 3], RtBackend) -> Result<()>
    + 'a;

/// The device that replaces one whose hardware tracer failed to build (#271), and the tracer is on
/// it (see [`switch`]).
pub struct Replacement {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub watch: DeviceWatch,
    /// Why the hardware build failed.
    pub why: String,
    /// Why the new device was made with the fewest demands, if it was.
    pub reduced: Option<String>,
}

/// Rebuilds `tracer` for `scene` on the backend `target`, on the device the window has, and
/// **survives a hardware tracer that fails** (#271), as [`start`] does for the first build:
///
/// - `first` is the Planet's first build (the one that runs once, during loading, with the
///   Planet's real BLAS and TLAS): it is guarded and **waited for**, so a build that fails on the
///   GPU, or loses the device, shows here and not as a frozen window. Later rebuilds (a change of
///   the setting) are guarded and not waited for: a wait would stall the frame thread.
/// - A hardware build that fails, or a device that was lost before the first build, gives
///   `Ok(Some(replacement))`: a new device without the experimental features, with compute built
///   on it by `build`. The caller adopts it (it owns the surface and the rest).
/// - A device that was lost after the first build is an error: it ends the client with the reason.
/// - A compute build that fails, on either device, is an error naming the cause.
///
/// `Ok(None)` is a build that worked, on the device as it was.
#[allow(clippy::too_many_arguments)]
pub fn switch(
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    watch: &DeviceWatch,
    tracer: &mut Tracer,
    scene: &Scene,
    camera: [f64; 3],
    target: RtBackend,
    first: bool,
    build: &SwitchBuild<'_>,
) -> Result<Option<Replacement>> {
    let lost_error = |lost: String| -> Box<dyn std::error::Error> {
        format!("the GPU device was lost ({lost})").into()
    };
    let why = if let Some(lost) = watch.lost() {
        if !first {
            return Err(lost_error(lost));
        }
        format!("the device was lost ({lost})")
    } else {
        match guarded(device, watch, first, || {
            build(tracer, device, queue, scene, camera, target)
        }) {
            Ok(()) => return Ok(None),
            Err(why) if !target.is_hardware() => {
                return Err(format!("the compute tracer could not be built ({why})").into());
            }
            Err(why) => match watch.lost() {
                Some(lost) if !first => return Err(lost_error(format!("{lost}; {why}"))),
                _ => why,
            },
        }
    };
    eprintln!(
        "warning: the {} could not be built ({why}); making a device without ray queries and \
         running compute",
        if target.is_hardware() {
            "hardware tracer"
        } else {
            "device"
        }
    );
    let made = make_device(false, |demands| request_on(adapter, demands, true))?;
    let (new_device, new_queue) = made.device;
    let new_watch = DeviceWatch::install(&new_device);
    guarded(&new_device, &new_watch, true, || {
        build(
            tracer,
            &new_device,
            &new_queue,
            scene,
            camera,
            RtBackend::Compute,
        )
    })
    .map_err(|again| {
        format!(
            "the compute tracer could not be built either ({again}), after the hardware \
             tracer failed ({why})"
        )
    })?;
    Ok(Some(Replacement {
        device: new_device,
        queue: new_queue,
        watch: new_watch,
        why,
        reduced: made.reduced,
    }))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A fake device: what `make` was asked for, in order.
    #[derive(Debug, PartialEq)]
    struct Fake(Option<String>);

    type Started = Result<(Fake, RtBackend, &'static str)>;

    fn run(asked: Option<RtBackend>, fails: &[RtBackend]) -> (Started, Vec<Option<String>>) {
        let made = RefCell::new(Vec::new());
        let asked = asked.unwrap_or(RtBackend::Hardware);
        let out = start(
            |failure| {
                made.borrow_mut().push(failure.map(str::to_string));
                Ok((
                    Fake(failure.map(str::to_string)),
                    if failure.is_some() {
                        RtBackend::Compute
                    } else {
                        asked
                    },
                ))
            },
            |_, backend| {
                if fails.contains(&backend) {
                    Err(format!("injected {} failure", backend.name()))
                } else {
                    Ok("tracer")
                }
            },
        );
        (out, made.into_inner())
    }

    /// Nothing fails: one device, the setting's backend, no fallback.
    #[test]
    fn a_launch_where_nothing_fails_is_one_device_and_the_asked_backend() {
        let (out, made) = run(None, &[]);
        let (gpu, backend, tracer) = out.unwrap();
        assert_eq!(
            (gpu, backend, tracer),
            (Fake(None), RtBackend::Hardware, "tracer")
        );
        assert_eq!(made, [None]);
        let (out, made) = run(Some(RtBackend::Compute), &[]);
        assert_eq!(out.unwrap().1, RtBackend::Compute);
        assert_eq!(made, [None]);
    }

    /// A hardware build that fails ends in compute on a device made again, with the reason, and
    /// does not exit: for both hardware variants.
    #[test]
    fn a_failed_hardware_build_falls_back_to_compute_and_says_why() {
        for hardware in [RtBackend::Hardware, RtBackend::HardwareNearest] {
            let (out, made) = run(Some(hardware), &[hardware]);
            let (gpu, backend, _) = out.unwrap();
            assert_eq!(backend, RtBackend::Compute);
            assert_eq!(
                gpu.0.as_deref(),
                Some(format!("injected {} failure", hardware.name()).as_str())
            );
            assert_eq!(
                made.len(),
                2,
                "the setting's device, then one without ray queries"
            );
            assert_eq!(made[0], None);
        }
    }

    /// If compute fails too there is nothing left: the error names both, and it is tried once
    /// each, never in a loop.
    #[test]
    fn a_failed_compute_build_after_a_failed_hardware_one_is_the_error() {
        let (out, made) = run(None, &[RtBackend::Hardware, RtBackend::Compute]);
        let message = out.unwrap_err().to_string();
        assert!(
            message.contains("injected compute failure") && message.contains("injected hw failure")
        );
        assert_eq!(made.len(), 2);
        // A compute setting has no fallback: its failure is the error, from the first device.
        let (out, made) = run(Some(RtBackend::Compute), &[RtBackend::Compute]);
        assert_eq!(out.unwrap_err().to_string(), "injected compute failure");
        assert_eq!(made.len(), 1);
    }

    /// A device that cannot be made again is the error, as a first one is.
    #[test]
    fn a_device_that_cannot_be_made_for_the_fallback_is_the_error() {
        let calls = RefCell::new(0);
        let out = start::<(), ()>(
            |failure| {
                *calls.borrow_mut() += 1;
                if failure.is_some() {
                    Err("no device".into())
                } else {
                    Ok(((), RtBackend::Hardware))
                }
            },
            |_, _| Err("boom".to_string()),
        );
        assert_eq!(out.unwrap_err().to_string(), "no device");
        assert_eq!(*calls.borrow(), 2);
    }

    // ---- Through real devices (lavapipe on CI): failures injected into the tracer's build ----

    use crate::shared_instance;

    /// A failure that a test puts into the hardware tracer's build. Each is a real wgpu failure
    /// except the last two, which are the other ways a build ends a launch.
    #[derive(Clone, Copy, Debug)]
    enum Injected {
        /// A BLAS one primitive over the device's limit (any device's, which is 0 without the features):
        /// a validation error.
        Blas,
        /// A TLAS one instance over the limit: a validation error.
        Tlas,
        /// A pipeline whose shader does not compile.
        Pipeline,
        /// The device is destroyed under the build, which is how wgpu lets a test lose one.
        DeviceLost,
        /// The build panics (a wgpu or driver `unwrap`).
        Panic,
        /// The build returns an error.
        Error,
    }

    fn failing(
        injected: Injected,
    ) -> impl Fn(&wgpu::Device, &wgpu::Queue, &Scene, [f64; 3], RtBackend) -> Result<Tracer> {
        move |device, queue, scene, camera, backend| {
            if !backend.is_hardware() {
                return Tracer::on_backend(device, queue, scene, camera, backend);
            }
            match injected {
                Injected::Blas => {
                    let _ = device.create_blas(
                        &wgpu::CreateBlasDescriptor {
                            label: Some("injected"),
                            flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                        },
                        wgpu::BlasGeometrySizeDescriptors::AABBs {
                            descriptors: vec![wgpu::BlasAABBGeometrySizeDescriptor {
                                primitive_count: device
                                    .limits()
                                    .max_blas_primitive_count
                                    .saturating_add(1),
                                flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
                            }],
                        },
                    );
                }
                Injected::Tlas => {
                    let _ = device.create_tlas(&wgpu::CreateTlasDescriptor {
                        label: Some("injected"),
                        max_instances: device.limits().max_tlas_instance_count.saturating_add(1),
                        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                    });
                }
                Injected::Pipeline => {
                    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("injected"),
                        source: wgpu::ShaderSource::Wgsl("this is not wgsl".into()),
                    });
                    let _ = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                        label: Some("injected"),
                        layout: None,
                        module: &module,
                        entry_point: Some("main"),
                        compilation_options: Default::default(),
                        cache: None,
                    });
                }
                Injected::DeviceLost => {
                    // wgpu loses a destroyed device when it is polled with a submission behind it.
                    queue.submit([]);
                    device.destroy();
                }
                Injected::Panic => panic!("injected panic in the hardware build"),
                Injected::Error => return Err("injected error in the hardware build".into()),
            }
            // What was injected went wrong, or did not, as the device decided; the build itself
            // goes on as it would: a failure must not rely on `build` returning an error.
            Tracer::on_backend(device, queue, scene, camera, RtBackend::Compute)
        }
    }

    fn start_with(backend: RtBackend, build: &TracerBuild<'_>) -> Result<(Gpu, Tracer)> {
        start_tracer(
            shared_instance(),
            None,
            StartOptions {
                timers: false,
                backend,
                assume_ray_queries: true,
            },
            &Scene::default(),
            [0.0; 3],
            build,
        )
    }

    /// The tests of #271's first acceptance line: a hardware tracer build that fails in each of
    /// the ways it can (the BLAS, the TLAS, a pipeline, a lost device, a panic, an error) does not
    /// end the launch. The client runs compute, on a device made without the experimental
    /// features, and the reason is in the choice (the log's line) and the note (the overlay's).
    #[test]
    fn a_hardware_tracer_that_fails_in_any_way_runs_compute_and_says_why() {
        let wanted = [
            (Injected::Blas, "validation"),
            (Injected::Tlas, "validation"),
            (Injected::Pipeline, "validation"),
            (Injected::DeviceLost, "was lost (destroyed"),
            (Injected::Panic, "injected panic in the hardware build"),
            (Injected::Error, "injected error in the hardware build"),
        ];
        for (injected, text) in wanted {
            // Both hardware settings take the same path; one error each is enough to show it.
            let backends: &[RtBackend] = if matches!(injected, Injected::Error) {
                &[RtBackend::Hardware, RtBackend::HardwareNearest]
            } else {
                &[RtBackend::Hardware]
            };
            for &backend in backends {
                let (gpu, tracer) = start_with(backend, &failing(injected)).unwrap_or_else(|e| {
                    panic!("{injected:?} on {backend:?} ended the launch: {e}")
                });
                assert_eq!(tracer.backend(), RtBackend::Compute, "{injected:?}");
                assert_eq!(gpu.rt.requested, backend);
                assert_eq!(gpu.rt.active, RtBackend::Compute);
                let why = gpu.rt.fallback.clone().expect("the choice says why");
                assert!(
                    why.contains("hardware tracer could not be built")
                        && why.to_lowercase().contains(text),
                    "{injected:?}: {why}"
                );
                let note = gpu.rt_device.note(backend).expect("the overlay says why");
                assert!(note.contains("compute runs"), "{note}");
                assert!(
                    !gpu.device
                        .features()
                        .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY),
                    "the compute tracer's device is made without the experimental features"
                );
                assert!(!gpu.rt_device.on_device);
                assert!(
                    gpu.watch.lost().is_none(),
                    "the new device is the one that is kept"
                );
            }
        }
    }

    /// Nothing fails: the build runs once, on the device made for the setting, and the choice is
    /// what the setting says, with nothing to report.
    #[test]
    fn a_launch_that_loses_nothing_keeps_its_device_and_reports_nothing() {
        let (gpu, tracer) = start_with(RtBackend::Compute, &Tracer::on_backend).unwrap();
        assert_eq!(tracer.backend(), RtBackend::Compute);
        assert_eq!(
            (gpu.rt.active, gpu.rt.fallback.clone()),
            (RtBackend::Compute, None)
        );
        assert_eq!(gpu.rt_device.build_failed, None);
        assert_eq!(gpu.rt_device.note(RtBackend::Compute), None);
        assert_eq!(gpu.watch.error_count(), 0);
        assert!(gpu.watch.lost().is_none());
    }

    /// A compute build that raises a wgpu error is an error, not a launch with a broken tracer that
    /// the log-only handler let through (the reviewer's case): the compute setting, the low-end
    /// profile and the fallback's own device are all this.
    #[test]
    fn a_compute_build_that_raises_a_validation_error_is_the_launch_error() {
        let invalid_buffer = |device: &wgpu::Device,
                              queue: &wgpu::Queue,
                              scene: &Scene,
                              camera: [f64; 3],
                              backend: RtBackend| {
            let _ = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("injected"),
                size: 16,
                usage: wgpu::BufferUsages::empty(),
                mapped_at_creation: false,
            });
            Tracer::on_backend(device, queue, scene, camera, backend)
        };
        let error = start_with(RtBackend::Compute, &invalid_buffer)
            .err()
            .expect("a validation error in the compute build ends the launch");
        assert!(error.to_string().contains("alidation"), "{error}");
        // After a failed hardware build the compute build on the new device is guarded the same
        // way: the error names both.
        let error = start_with(
            RtBackend::Hardware,
            &|device, queue, scene, camera, backend| {
                if backend.is_hardware() {
                    return Err("injected hardware failure".into());
                }
                invalid_buffer(device, queue, scene, camera, backend)
            },
        )
        .err()
        .expect("both builds failed");
        let error = error.to_string();
        assert!(
            error.contains("injected hardware failure") && error.contains("alidation"),
            "{error}"
        );
    }

    /// The guard on its own: an error scope's error, a loss and a panic are each an `Err`, and a
    /// build with none is its value.
    #[test]
    fn a_guarded_build_reports_what_went_wrong_and_returns_what_went_right() {
        let (_, device, queue, ..) =
            crate::request_gpu_for(shared_instance(), None, false, RtBackend::Compute, false)
                .unwrap();
        let watch = DeviceWatch::install(&device);
        assert_eq!(guarded(&device, &watch, true, || Ok(7)).unwrap(), 7);
        let bad = guarded(&device, &watch, true, || {
            let _ = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::MAX / 2,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            });
            Ok(())
        });
        assert!(bad.is_err(), "a validation error is a failure");
        // The scope took it: the device's handler saw nothing, and the device is still good.
        assert_eq!(watch.error_count(), 0);
        assert_eq!(guarded(&device, &watch, true, || Ok(8)).unwrap(), 8);
        let panicked = guarded(&device, &watch, true, || -> Result<()> { panic!("boom") });
        assert!(panicked.unwrap_err().contains("boom"));
        // A device that dies under the build (wgpu says a destroyed one is lost, when it is polled).
        let lost = guarded(&device, &watch, true, || {
            queue.submit([]);
            device.destroy();
            Ok(9)
        });
        assert!(lost.unwrap_err().contains("lost"));
        assert!(watch.lost().is_some());
    }

    /// The uncaptured-error handler logs and counts what no scope takes, instead of the panic that
    /// wgpu's default is.
    #[test]
    fn an_error_outside_every_scope_is_counted_not_a_panic() {
        let (_, device, ..) =
            crate::request_gpu_for(shared_instance(), None, false, RtBackend::Compute, false)
                .unwrap();
        let watch = DeviceWatch::install(&device);
        let _ = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::MAX / 2,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(watch.error_count(), 1);
        assert!(watch.lost().is_none());
    }

    /// The tracer makes its pipelines side by side (#806), so a shader that does not compile may
    /// fail on a thread that has none of the guard's error scopes. The device's handler takes the
    /// error then, and the guard still says that the build failed.
    #[test]
    fn a_shader_that_fails_on_another_thread_fails_the_guarded_build() {
        if machine::threads() < 2 {
            return; // The pipelines are made one at a time there.
        }
        let (_, device, ..) =
            crate::request_gpu_for(shared_instance(), None, false, RtBackend::Compute, false)
                .unwrap();
        let watch = DeviceWatch::install(&device);
        let caller = std::thread::current().id();
        let arrived = std::sync::atomic::AtomicUsize::new(0);
        let built = guarded(&device, &watch, true, || {
            machine::par_map(&[(); 2], 1, 2, |()| {
                // Each piece waits for the other, so that two threads run them.
                arrived.fetch_add(1, Ordering::SeqCst);
                let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
                while arrived.load(Ordering::SeqCst) < 2 && std::time::Instant::now() < until {
                    std::thread::yield_now();
                }
                if std::thread::current().id() != caller {
                    let _ = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some("injected"),
                        source: wgpu::ShaderSource::Wgsl("this is not wgsl".into()),
                    });
                }
            });
            Ok(())
        });
        assert!(built.unwrap_err().contains("alidation"));
        assert_eq!(watch.error_count(), 1, "no scope took it: the handler did");
    }

    // ---- The Planet's first build, and the rebuilds after it ----

    /// The rebuild of a tracer with `injected` put into a hardware target's build, as
    /// [`failing`] does for the first: a compute target builds as it would.
    fn failing_switch(
        injected: Injected,
    ) -> impl Fn(&mut Tracer, &wgpu::Device, &wgpu::Queue, &Scene, [f64; 3], RtBackend) -> Result<()>
    {
        let fail = failing(injected);
        move |tracer, device, queue, scene, camera, backend| {
            let built = fail(device, queue, scene, camera, backend)?;
            // The compute tracer that `failing` makes stands for the hardware one that worked.
            *tracer = built;
            Ok(())
        }
    }

    fn a_compute_launch() -> (Gpu, Tracer) {
        start_with(RtBackend::Compute, &Tracer::on_backend).unwrap()
    }

    fn switch_with(
        gpu: &Gpu,
        tracer: &mut Tracer,
        target: RtBackend,
        first: bool,
        build: &SwitchBuild<'_>,
    ) -> Result<Option<Replacement>> {
        switch(
            &gpu.adapter,
            &gpu.device,
            &gpu.queue,
            &gpu.watch,
            tracer,
            &Scene::default(),
            [0.0; 3],
            target,
            first,
            build,
        )
    }

    /// #271 item 2: the Planet's first hardware build, which waits, fails in each way (and a device
    /// is lost at it): a new device without the experimental features, compute on it, the reason
    /// kept, and no error for the client to exit on.
    #[test]
    fn the_planets_first_hardware_build_that_fails_or_loses_the_device_is_replaced_by_compute() {
        for injected in [
            Injected::Blas,
            Injected::Tlas,
            Injected::Pipeline,
            Injected::DeviceLost,
            Injected::Panic,
            Injected::Error,
        ] {
            let (gpu, mut tracer) = a_compute_launch();
            let replacement = switch_with(
                &gpu,
                &mut tracer,
                RtBackend::Hardware,
                true,
                &failing_switch(injected),
            )
            .unwrap_or_else(|e| panic!("{injected:?} ended the client: {e}"))
            .unwrap_or_else(|| panic!("{injected:?}: the failed build was not replaced"));
            assert_eq!(tracer.backend(), RtBackend::Compute, "{injected:?}");
            assert!(replacement.watch.lost().is_none());
            assert!(
                !replacement
                    .device
                    .features()
                    .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
            );
            assert!(!replacement.why.is_empty(), "{injected:?}");
        }
    }

    /// A device lost before the Planet's first build (while it loaded) is replaced at the build;
    /// after it, it is the error that ends the client, and a later rebuild checks the flag too.
    #[test]
    fn a_lost_device_is_replaced_before_the_first_build_and_the_error_after_it() {
        let lose = |gpu: &Gpu| {
            gpu.queue.submit([]);
            gpu.device.destroy();
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            assert!(gpu.watch.lost().is_some());
        };
        let works = |tracer: &mut Tracer,
                     device: &wgpu::Device,
                     queue: &wgpu::Queue,
                     scene: &Scene,
                     camera: [f64; 3],
                     backend: RtBackend|
         -> Result<()> {
            *tracer = Tracer::on_backend(device, queue, scene, camera, backend)?;
            Ok(())
        };
        // During loading: replaced, and the new device is whole.
        let (gpu, mut tracer) = a_compute_launch();
        lose(&gpu);
        let replacement = switch_with(&gpu, &mut tracer, RtBackend::Compute, true, &works)
            .unwrap()
            .expect("replaced");
        assert!(replacement.why.contains("lost"), "{}", replacement.why);
        assert!(replacement.watch.lost().is_none());
        // After the first build: the error, with the reason, for any target, without a build.
        for target in [RtBackend::Compute, RtBackend::Hardware] {
            let (gpu, mut tracer) = a_compute_launch();
            lose(&gpu);
            let error = switch_with(&gpu, &mut tracer, target, false, &works)
                .err()
                .expect("a lost device after the first build ends the client")
                .to_string();
            assert!(error.contains("device was lost"), "{error}");
        }
    }

    /// After the first build a failed hardware rebuild (a change of the setting) is still replaced
    /// when the device is whole, and a compute build that fails is the error, with its cause, on
    /// the first build and after.
    #[test]
    fn a_later_rebuild_that_fails_is_replaced_for_hardware_and_an_error_for_compute() {
        let (gpu, mut tracer) = a_compute_launch();
        let replacement = switch_with(
            &gpu,
            &mut tracer,
            RtBackend::Hardware,
            false,
            &failing_switch(Injected::Tlas),
        )
        .unwrap()
        .expect("replaced");
        assert!(replacement.why.contains("alidation"), "{}", replacement.why);

        let broken = |_: &mut Tracer,
                      device: &wgpu::Device,
                      _: &wgpu::Queue,
                      _: &Scene,
                      _: [f64; 3],
                      _: RtBackend|
         -> Result<()> {
            let _ = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("injected"),
                size: 16,
                usage: wgpu::BufferUsages::empty(),
                mapped_at_creation: false,
            });
            Ok(())
        };
        for first in [true, false] {
            let (gpu, mut tracer) = a_compute_launch();
            let error = switch_with(&gpu, &mut tracer, RtBackend::Compute, first, &broken)
                .err()
                .expect("a failed compute build is the error")
                .to_string();
            assert!(
                error.contains("compute tracer could not be built"),
                "{error}"
            );
        }
    }

    /// The watch counts what no scope takes, and the log is throttled: the count goes on past
    /// the logged ones, and `guarded` quotes only its own build's errors.
    #[test]
    fn the_watch_counts_past_what_it_logs_and_a_guard_quotes_only_its_own_errors() {
        let (_, device, ..) =
            crate::request_gpu_for(shared_instance(), None, false, RtBackend::Compute, false)
                .unwrap();
        let watch = DeviceWatch::install(&device);
        let bad = || {
            let _ = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 16,
                usage: wgpu::BufferUsages::empty(),
                mapped_at_creation: false,
            });
        };
        for _ in 0..(LOGGED_ERRORS + 3) {
            bad();
        }
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert_eq!(watch.error_count(), LOGGED_ERRORS + 3);
        // An old error is not the next guarded build's.
        let failed = guarded(&device, &watch, true, || -> Result<()> {
            Err("mine".into())
        });
        assert_eq!(failed.unwrap_err(), "mine");
    }
}
