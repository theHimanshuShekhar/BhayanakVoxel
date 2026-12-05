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

use std::sync::{Arc, Mutex};

use crate::scene::Scene;
use crate::tracer::Tracer;
use crate::{Result, RtBackend, RtChoice, RtDevice, request_gpu_for};

/// How many uncaptured errors the watch keeps: a broken pass can make one a frame.
const KEPT_ERRORS: usize = 16;

#[derive(Default)]
struct Seen {
    /// What wgpu reported outside every error scope, oldest first, up to [`KEPT_ERRORS`].
    errors: Vec<String>,
    /// How many there were, kept or not.
    error_count: u64,
    /// Why the device was lost, if it was.
    lost: Option<String>,
}

/// What a device has said that no error scope took (#271). Clones share one record.
#[derive(Clone, Default)]
pub struct DeviceWatch {
    seen: Arc<Mutex<Seen>>,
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
    /// Makes `device` report to a new watch: **an error that no scope takes is logged, not a
    /// panic** (wgpu's default), and a lost device is recorded and logged. Only the game's window
    /// calls this: a test's device keeps the panic, which is how a test notices a validation error.
    pub fn install(device: &wgpu::Device) -> Self {
        let watch = Self::default();
        let seen = Arc::clone(&watch.seen);
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            eprintln!("warning: GPU error, carrying on: {error}");
            let mut seen = seen.lock().unwrap_or_else(|e| e.into_inner());
            seen.error_count += 1;
            if seen.errors.len() < KEPT_ERRORS {
                seen.errors.push(error.to_string());
            }
        }));
        let seen = Arc::clone(&watch.seen);
        device.set_device_lost_callback(move |reason, message| {
            // A device that is dropped on purpose (the one that a failed hardware tracer
            // replaces) says Destroyed: not news.
            if reason != wgpu::DeviceLostReason::Destroyed {
                eprintln!("warning: GPU device lost ({reason:?}): {message}");
            }
            let mut seen = seen.lock().unwrap_or_else(|e| e.into_inner());
            seen.lost
                .get_or_insert_with(|| format!("{reason:?}: {message}"));
        });
        watch
    }

    /// Why the device was lost, if it was.
    pub fn lost(&self) -> Option<String> {
        self.lock().lost.clone()
    }

    /// How many errors the device has had that no error scope took.
    pub fn error_count(&self) -> u64 {
        self.lock().error_count
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner())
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
    /// Takes the adapter to have no ray queries (a test of the fallback through the real device
    /// request).
    pub hide_ray_queries: bool,
    /// **For tests:** takes the adapter to have ray queries, though it may not (CI's lavapipe may
    /// not), so that the hardware tracer's build is tried, and a test's `build` fails it. The
    /// device is then made without the features, and `build` must not need them.
    pub assume_ray_queries: bool,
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
            let (adapter, device, queue, mut rt, mut rt_device) = request_gpu_for(
                instance,
                surface,
                options.timers,
                asked,
                options.hide_ray_queries,
            )?;
            let watch = DeviceWatch::install(&device);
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
            let make = || build(&gpu.device, &gpu.queue, scene, camera, active);
            if active.is_hardware() {
                guarded(&gpu.device, &gpu.watch, true, make)
            } else {
                make().map_err(|e| e.to_string())
            }
        },
    )?;
    Ok((gpu, tracer))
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
                hide_ray_queries: false,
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
}
