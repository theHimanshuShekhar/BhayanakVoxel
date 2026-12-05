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
            Err(format!("it panicked: {what}"))
        }
        Ok(Err(e)) => Err(e.to_string()),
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

/// A device for the setting `backend` and a tracer for `scene` on it, and **a launch that
/// survives a hardware tracer that fails** (#271): see [`start`]. The device is made as
/// [`request_gpu_for`] does (with the retries of #260 and #271 for the request itself), and
/// `build` is how a tracer is made on it: [`Tracer::on_backend`] for the game, a failure for a test.
/// `rt_device.build_failed` says why when the fallback ran, which the log and the overlay show.
#[allow(clippy::too_many_arguments)]
pub fn start_tracer(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
    timers: bool,
    backend: RtBackend,
    hide_ray_queries: bool,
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
                backend
            };
            let (adapter, device, queue, rt, mut rt_device) =
                request_gpu_for(instance, surface, timers, asked, hide_ray_queries)?;
            let watch = DeviceWatch::install(&device);
            let mut rt = rt;
            if let Some(why) = failure {
                rt_device.build_failed = Some(why.to_string());
                rt = rt_device.choose(backend, device.features(), &device.limits());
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

    fn run(
        asked: Option<RtBackend>,
        fails: &[RtBackend],
    ) -> (Result<(Fake, RtBackend, &'static str)>, Vec<Option<String>>) {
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
}
