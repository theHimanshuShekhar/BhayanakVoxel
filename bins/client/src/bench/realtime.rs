//! The real-time mode of the streaming bench (#162): the full-size Planet with the real loader
//! workers and the real scene thread, on the machine's clock, along paths of the flights of ADR
//! 0004 and #143, and what the frame thread and the scene thread cost on them.
//!
//! The stepped mode (`stream.rs`, #181) is the opposite: the test Planet, no threads, a clock that a
//! driver moves, and counts that are the same on every run. This one is **not deterministic**. A
//! frame is at 60 Hz by the machine's clock, the loader's workers and the scene thread run when the
//! operating system lets them, and so what they have done by each frame differs from run to run.
//! Everything in [`RealTimeReport`] is made by this mode, and none of it is in the stepped mode's
//! counts or its hash. Because the counts vary, the paths are run [`--runs`](super::args) times
//! (three by default), the report keeps every run and the minimum and the maximum of each number
//! over them, and the gates are held to the worst run.
//!
//! One run: the world is made as the client makes it ([`crate::load`]), and the **cold start** is
//! the frames at the Spawn from the first until the resident set is complete. The sizing constants
//! are measured there. Then each path starts at the Spawn, with the resident set complete and the
//! camera still, and ends with the camera back at it and the loader caught up. Each frame is the
//! frame thread's work, in the order the game does it: [`World::recentre`], the copy to the GPU, and
//! the draw. **Frame time** is all of that, up to the GPU having finished (the offscreen draw
//! waits for it). **Frame-thread CPU time** is the part that is the CPU's: the recentring, the copy
//! of the update to the GPU's buffers, and the encoding and submitting of the draw, without the wait.
//! Outside both: the camera's own computation before the frame starts (it reads the store, so it
//! can wait for its lock; see [`SlowFrame::camera_ms`]), and the frame's look at the memory after
//! its time is taken (the store's lock again; [`SlowFrame::after_ms`]). A frame over the limit is
//! reported with its parts ([`SlowFrame`]), so that the time can be placed.
//!
//! Holes are counted **exactly at every publish** from the scene's incremental count
//! ([`render::Scene::holes`], #195): the selection tracks split bricks whose children are not
//! resident as nodes are made or unmade split and as arrivals and evictions change residency, so a
//! publish reads the count with no pass over the nodes. The scene thread does **not** sample looks
//! during the paths (that full look costs hundreds of milliseconds at full size and holds the
//! store's read lock), but makes **one full look at the end of each run** as a cross-check against
//! the incremental count, outside the measured frames ([`HolesCrossCheck`]). The report says how
//! many publishes there were, how many had a hole, and the holes at them, per path and per run.
//! The holes gate is on every publish of the **whole run**, from the moment the measuring began,
//! and on the end cross-check agreeing and finding no hole; it fails if a run had no publish at all
//! (a path with none changed nothing since the publish before it). A hole that opens and fills
//! between two frames is still seen at its publish.
//!
//! The **quick run** (`--quick`, #708) flies the same paths but starts them when a player has
//! control, not after the whole resident set is loaded, so it takes a fraction of the time. The
//! camera is held to the Guard as in the game while the Guard is being made
//! ([`World::hold_to_guard`]), and between paths it waits for the near ground or a limit
//! ([`WaitEnded`]), never for the whole set. What cannot be judged with the set part-loaded is
//! left out of the gates and listed ([`Gates::not_measured`]); holes are gated as ever.

use std::any::Any;
use std::error::Error;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::{Duration, Instant};

use brick_store::{Budget, VOXELS_PER_METRE};
use net::{ServerEnd, loopback};
use planet_gen::cost::{ExtraCost, ExtraCostStats};
use planet_gen::planet::{Planet, interior_radius_for, max_radius_for, tangents};
use planet_gen::world_map::{Relief, TEST_RADIUS, WorldMap};
use render::reference::{Ray, trace};
use render::{
    Camera, GpuPasses, Mode, Offscreen, Rebuild, Resolution, RtBackend, RtChoice, Scene,
    SceneUpdate, camera,
};
use serde::Serialize;
use serde_json::Value;
use sim::Predictor;

use super::args::{LoadLook, LoadPlace};
use super::budget::{EXIT_OVER_BUDGET, StreamingBudgets};
use super::ground::GroundReport;
#[cfg(test)]
use super::ground::SpawnGround;
use super::memory::MemoryBreakdown;
use super::process;
use super::rt::{AccelSummary, HwFrame, PathHardware};
use super::stream::{
    Constants, Series, Sizing, Start, TestPlanet, measure_sizes, over_the_ground, percentile_99,
    test_planet_with, within_reach,
};
use crate::loader::gpu_maker::Handle as Maker;
use crate::loader::{Loader, workers_for};
use crate::scene_worker::{BLOCK_RINGS_M, Blocks, Cause, Done, Longest, Spent, UPLOAD_BUDGET};
use crate::tool::Tool;
use crate::world::{Hold, STILL_FRAMES, StillCuts, Stillness, World};

/// A frame at 60 a second.
const FRAME: Duration = Duration::from_micros(16_667);
/// The camera's speed on the flights: 50 m/s, as #143's.
const FLIGHT_METRES_PER_SECOND: f64 = 50.0;
/// The radii in metres of [`ColdStart::near_complete_s`] (#544).
pub const NEAR_RADII_M: [u16; 6] = [25, 50, 100, 200, 400, 800];
/// The radius in metres of the near ground that a quick run waits for between paths (#708), one of
/// [`NEAR_RADII_M`]: all of level 0 is inside it (`d0` is about 51 m at bias 1), so it is the
/// sharp ground that a player stands in, and it is the "near" of the loading goal (#551).
pub const QUICK_NEAR_RADIUS_M: u16 = 100;
/// How long the near ground must have been in, with the scene at the camera, for a wait of the
/// quick run to believe it: the measure is made every 100 ms, so one older than the camera's
/// return to the Spawn is not taken for one of it.
const NEAR_HELD: Duration = Duration::from_millis(250);
/// What [`Gates::not_measured`] and [`Memory::note`] say of a run whose set was not complete.
const SET_NOT_COMPLETE: &str = "the resident set was not complete: these are not the peaks of a \
                                run with it loaded, and no gate reads them";
/// How often the store's size is looked at, in frames: it takes the store's read lock.
const STORE_EVERY: u64 = 6;
/// Metres above the 2 m flight that the high one flies.
const HIGH_METRES: f64 = 48.0;
/// How often the process's resident memory is looked at, in frames (every half second at 60 a
/// second).
const RESIDENT_EVERY: u64 = 30;
/// Frames that the Edit may take to show before it is said not to have: ten seconds.
const EDIT_FRAMES_CAP: u64 = 600;

/// How long each path goes on for, and how long the waits are held to.
#[derive(Clone, Copy, Debug)]
pub struct Script {
    pub flight: Duration,
    pub take_off: Duration,
    pub turn: Duration,
    /// How long the flight before the stop goes on.
    pub flight_before_stop: Duration,
    /// How long the view is held Still after the flight of the still hold (#217).
    pub still_hold: Duration,
    /// The most that the camera is stopped for before the soft misses are said not to settle.
    pub settle_cap: Duration,
    /// The most that the cold start and the catching up between paths wait for the loader.
    pub fill_cap: Duration,
    pub between_cap: Duration,
    /// How long the scene thread takes in what the loader made for while the loader's workers are
    /// as far ahead as they may be ([`crate::scene_worker::BACKED_UP_SLICE`], or what
    /// `--stream-slice-ms` said).
    pub stream_slice: Duration,
    /// The quick run (#708): the most that a wait between paths, or a hold that the full run
    /// makes for the whole set, goes on for. `None` is the full run, which waits for the set.
    pub quick: Option<Duration>,
}

/// The limit of a wait of the quick run (#708): long enough for the near ground to come in on the
/// 4090 and short against the paths, and not an error on a machine that is slower.
const QUICK_WAIT: Duration = Duration::from_secs(60);

impl Script {
    /// The measurement, at full size: the paths of #143.
    pub fn full() -> Self {
        Self {
            flight: Duration::from_secs(10),
            take_off: Duration::from_secs(6),
            turn: Duration::from_secs(2),
            flight_before_stop: Duration::from_secs(5),
            still_hold: Duration::from_secs(3),
            settle_cap: Duration::from_secs(120),
            fill_cap: Duration::from_secs(3 * 3600),
            between_cap: Duration::from_secs(1200),
            stream_slice: crate::scene_worker::BACKED_UP_SLICE,
            quick: None,
        }
    }

    /// These paths as a quick run (#708): started when the player has control, and no wait for the
    /// whole resident set, each wait that stands in for one ending at the latest at [`QUICK_WAIT`].
    pub fn quick(self) -> Self {
        Self {
            quick: Some(QUICK_WAIT),
            ..self
        }
    }

    /// The smoke test, on the test Planet: the same paths for a second or two each.
    pub fn short() -> Self {
        Self {
            flight: Duration::from_secs(1),
            take_off: Duration::from_secs(1),
            turn: Duration::from_secs(1),
            flight_before_stop: Duration::from_secs(1),
            still_hold: Duration::from_secs(1),
            settle_cap: Duration::from_secs(20),
            fill_cap: Duration::from_secs(600),
            between_cap: Duration::from_secs(300),
            stream_slice: crate::scene_worker::BACKED_UP_SLICE,
            quick: None,
        }
    }
}

/// What the frame thread does with a frame's update and its drawing: the copy to a GPU and a draw
/// there, or nothing in a test with no GPU.
pub trait Gpu {
    /// Copies `update` (how `scene` changed), if there is one, to the GPU and draws a frame from
    /// `camera`. Returns the parts of the time that took, the wait for the GPU last.
    fn frame(
        &mut self,
        camera: &Camera,
        scene: &Scene,
        update: Option<&SceneUpdate>,
    ) -> Result<GpuFrame, Box<dyn Error>>;

    /// The most bytes of GPU memory the scene's buffers have taken at once while a buffer grew
    /// (the old buffer and the new one both counted: `Tracer::peak_growth_bytes`), and while a
    /// rebuilt scene was made (`Tracer::peak_rebuild_bytes`), in all the updates so far. 0 with no
    /// GPU, and 0 for what has not happened.
    fn peak_growth_bytes(&self) -> u64 {
        0
    }

    fn peak_rebuild_bytes(&self) -> u64 {
        0
    }

    /// Bytes the upload staging belt holds now (zero with no GPU or a stepped one).
    fn staging_bytes(&self) -> u64 {
        0
    }

    /// What the device's allocator keeps (`Offscreen::device_memory`): `None` with no GPU or where
    /// it cannot say.
    fn device_memory(&self) -> Option<render::hw::DeviceMemory> {
        None
    }

    /// The GPU's own time of each pass of the frame just drawn, by the pass's name, in
    /// milliseconds: empty with no GPU, no timers, or where this frame's times did not come in.
    fn pass_times(&self) -> Vec<(String, f64)> {
        Vec::new()
    }
}

/// What a frame's copy to the GPU and draw took, by part.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuFrame {
    /// Queuing the update's copies to the staging belt (and the new buffers of one that grew), or
    /// for a rebuild making the new buffers.
    pub write: Duration,
    /// The submit that sends them.
    pub flush: Duration,
    /// Copies written to the belt: each is a copy on the GPU with a barrier of its own.
    pub writes: u32,
    /// Encoding the draw, and submitting it.
    pub encode: Duration,
    pub submit: Duration,
    /// Waiting for the GPU to be done: the update's copies and the draw, and whatever else the GPU
    /// was doing.
    pub wait: Duration,
    /// The GPU's own time for this frame's passes, from its timestamps. None where the device has
    /// no timers, or this frame's own times did not come in: never an earlier frame's.
    pub passes: Option<GpuPasses>,
    /// What making the buffers that grew in this frame's update took on the host (new buffers and
    /// the copies into them, recorded; it is inside `write`), and the bytes of the old buffers
    /// that were copied. Zero if no buffer grew.
    pub grow: Duration,
    pub grown_bytes: u64,
    /// What the hardware backend's acceleration structures took in the frame outside the update's
    /// call: the groups built as the draw followed the camera (#236). It is not in `encode`, and
    /// the frame's update is `write + flush + hardware`, wherever the builds were encoded.
    pub hardware: Duration,
    /// The same by part, from every update of the frame (the call's and the draw's), for a frame
    /// on the hardware backend; None on the compute one (see [`PathReport::hardware`]).
    pub accel: Option<HwFrame>,
}

impl GpuFrame {
    /// The CPU's part: all but the wait.
    fn cpu(&self) -> Duration {
        self.write + self.flush + self.hardware + self.encode + self.submit
    }
}

/// The offscreen GPU of the bench, and the updates of the hardware backend's acceleration
/// structures that it has taken from the GPU (every frame: the GPU keeps a few thousand).
pub struct OffscreenGpu<'a> {
    pub gpu: &'a mut Offscreen,
    pub accel: Vec<render::HwUpdate>,
}

impl<'a> OffscreenGpu<'a> {
    pub fn new(gpu: &'a mut Offscreen) -> Self {
        Self {
            gpu,
            accel: Vec::new(),
        }
    }
}

impl Gpu for OffscreenGpu<'_> {
    fn frame(
        &mut self,
        camera: &Camera,
        scene: &Scene,
        update: Option<&SceneUpdate>,
    ) -> Result<GpuFrame, Box<dyn Error>> {
        let mut frame = GpuFrame::default();
        if let Some(update) = update {
            self.gpu.update_scene(scene, update)?;
            let times = self.gpu.last_update_times();
            frame.write = times.write;
            frame.flush = times.flush;
            frame.writes = times.writes;
            frame.grow = self.gpu.last_grow_time();
            frame.grown_bytes = self.gpu.last_grown_bytes();
        }
        self.gpu.draw_upscaled_timed(camera);
        let drawn = self.gpu.last_draw_times();
        // The groups the draw built as it followed the camera are the frame's update, as the
        // ones of the update's own call are (#236): out of the encode, into `hardware`.
        frame.hardware = drawn.hardware;
        frame.encode = drawn.encode.saturating_sub(drawn.hardware);
        frame.submit = drawn.submit;
        frame.wait = drawn.wait;
        frame.passes = drawn.gpu;
        let updates = self.gpu.take_hardware_updates();
        if self.gpu.rt().active.is_hardware() {
            frame.accel = Some(HwFrame {
                tlas_instances: self.gpu.hardware_instances(),
                draw_submit: drawn.submit.as_secs_f64() * 1e3,
                ..HwFrame::of(&updates)
            });
        }
        self.accel.extend(updates);
        Ok(frame)
    }

    fn peak_growth_bytes(&self) -> u64 {
        self.gpu.peak_growth_bytes()
    }

    fn staging_bytes(&self) -> u64 {
        self.gpu.staging_bytes()
    }

    fn pass_times(&self) -> Vec<(String, f64)> {
        self.gpu.last_draw_pass_times().to_vec()
    }

    fn peak_rebuild_bytes(&self) -> u64 {
        self.gpu.peak_rebuild_bytes()
    }

    fn device_memory(&self) -> Option<render::hw::DeviceMemory> {
        self.gpu.device_memory()
    }
}

/// A run with no GPU: only the frame thread's work on the world.
#[cfg(test)]
pub struct NoGpu;

#[cfg(test)]
impl Gpu for NoGpu {
    fn frame(
        &mut self,
        _: &Camera,
        _: &Scene,
        _: Option<&SceneUpdate>,
    ) -> Result<GpuFrame, Box<dyn Error>> {
        Ok(GpuFrame::default())
    }
}

/// Times in milliseconds of the frames of a path: the 95th and 99th percentiles (nearest rank),
/// the worst and the mean.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Spread {
    pub samples: usize,
    pub mean_ms: f64,
    /// The 95th percentile (#236 holds the frame thread's update to compute's at it).
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub worst_ms: f64,
}

impl Spread {
    pub fn of(times: &[f64]) -> Self {
        if times.is_empty() {
            return Self::default();
        }
        let mut sorted = times.to_vec();
        sorted.sort_by(f64::total_cmp);
        let rank = (sorted.len() * 99).div_ceil(100);
        let rank95 = (sorted.len() * 95).div_ceil(100);
        Self {
            samples: sorted.len(),
            mean_ms: sorted.iter().sum::<f64>() / sorted.len() as f64,
            p95_ms: sorted[rank95 - 1],
            p99_ms: sorted[rank - 1],
            worst_ms: sorted[sorted.len() - 1],
        }
    }
}

/// The parts of every frame of a path, in milliseconds (see [`PathReport::frame_parts`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct FrameParts {
    /// The frame thread's recentring of the world.
    pub recentre: Spread,
    /// The update's copy to the GPU, over every frame (0 where there was no update).
    pub update: Spread,
    /// Encoding the draw, and submitting it.
    pub encode: Spread,
    pub submit: Spread,
    /// The wait for the GPU to be done.
    pub wait: Spread,
    /// What the GPU says the frame took, first pass to last (frames whose times came in).
    pub gpu_total: Spread,
    /// The wait less that: the GPU's time that no pass timed, and what it took to wake.
    pub wait_not_passes: Spread,
}

/// What the uploads of a path's frames came to (#145): the frames that had an update, what each cost
/// on the CPU, the bytes and the copies of each, and how often and for how long the scene thread
/// held work back for the upload budget (`scene_worker::UPLOAD_BUDGET`). The gate on frame time is
/// the one this is for; nothing here is gated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct PathUpload {
    /// Frames of the path that had an update.
    pub updates: usize,
    /// The CPU's time of the update's copy to the GPU (the copies made and sent), over those frames.
    pub time: Spread,
    /// The bytes and the copies (each a barrier of its own) of those frames: the 99th percentile
    /// (nearest rank) and the largest. A rebuild makes new buffers and has no copies.
    pub bytes_p99: u64,
    pub bytes_max: u64,
    pub writes_p99: u64,
    pub writes_max: u64,
    /// Frames in which the scene thread held work back for the budget, so that the frame's upload
    /// was cut.
    pub cut_frames: usize,
    /// The longest run of frames in a row that did, in frames and in milliseconds: how long the
    /// longest backlog lasted.
    pub longest_backlog_frames: usize,
    pub longest_backlog_ms: f64,
    /// The frames whose upload was **over the plain budget** (more than `UPLOAD_BUDGET`'s bytes or
    /// more than its copies), by cause. A frame can take up to the budget plus the operation that
    /// took what waits to it plus the round's first batch of arrivals plus the gap words, and some
    /// work is not budgeted at all (see [`OverBudget`]).
    pub over_budget: OverBudget,
    /// Frames in which a buffer of the scene grew, the bytes of the old buffers those growths
    /// copied on the GPU, and the most that one frame spent on the host making a longer buffer: the
    /// frame thread's own copy (`lengthen_ms_max`, inside the recentre) and the GPU buffers and
    /// their copies (`grow_ms_max`, inside the update's write). The slowest frames carry the same
    /// per frame.
    pub growth_frames: usize,
    pub grown_bytes: u64,
    pub lengthen_ms_max: f64,
    pub grow_ms_max: f64,
}

/// The frames of a path whose upload was over the plain budget, and why. A frame is counted under
/// one cause, the first that applies, in this order: a **jump** or **bands** (the scene packed
/// again and uploaded whole), an **edit** (the frame took the newest Edit: Edits and their coarse
/// remakes are not budgeted), a **growth** (a buffer was made longer: the copy of its old words is
/// not budgeted and is not in the bytes), or else an **operation** (the operation that took what
/// waits to the budget, the round's first batch of arrivals that is taken after it, and the gap
/// words of joined ranges). Only a frame whose bytes or copies are over the budget is counted
/// (a rebuild of less is not), under exactly one cause, so the causes add up to `frames`. What
/// is counted is the update's bytes and copies, not a frame time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct OverBudget {
    pub frames: usize,
    pub operation: usize,
    pub edit: usize,
    pub jump: usize,
    pub bands: usize,
    pub growth: usize,
}

impl OverBudget {
    fn add(&mut self, cause: Option<&str>) {
        let Some(cause) = cause else { return };
        self.frames += 1;
        match cause {
            "jump" => self.jump += 1,
            "bands" => self.bands += 1,
            "edit" => self.edit += 1,
            "growth" => self.growth += 1,
            _ => self.operation += 1,
        }
    }
}

/// Why a frame's upload was over the plain budget (see [`OverBudget`]), if it was.
fn over_budget_cause(
    update: &str,
    bytes: u64,
    writes: u32,
    rebuilt: Option<Rebuild>,
    took_edit: bool,
    grown: bool,
) -> Option<&'static str> {
    let budget = UPLOAD_BUDGET;
    if bytes <= budget.bytes && u64::from(writes) <= u64::from(budget.writes) {
        return None;
    }
    Some(if update == "rebuild" {
        // (None is not expected for a rebuild: it is counted as a jump.)
        match rebuilt {
            Some(Rebuild::Bands | Rebuild::Release) => "bands",
            _ => "jump",
        }
    } else if took_edit {
        "edit"
    } else if grown {
        "growth"
    } else {
        "operation"
    })
}

/// How long the scene thread spent on each part of its rounds, in milliseconds, over a path or a
/// run (`Spent`): following the camera (selecting again and packing what changed), packing what the
/// loader made, publishing (copying what changed out for the frame thread, which copies it to the
/// GPU: the upload), eviction, remaking the coarse levels over an Edit, sampled looks for holes
/// (the real-time mode makes one full look at the end of each run for the cross-check, and none in
/// a path), and the change of the bands for the camera's speed (`reband_ms`: looking again at the
/// nodes that a change of depth listed, which is not part of `follow_ms`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct SceneThread {
    pub follow_ms: f64,
    pub pack_ms: f64,
    pub upload_ms: f64,
    pub evict_ms: f64,
    pub coarse_ms: f64,
    pub hole_scan_ms: f64,
    /// Measuring the cold-start far ring (#430): a diagnostic of the real-time bench.
    pub far_ring_ms: f64,
    pub reband_ms: f64,
    /// Making the scene again for a finer depth, at a flight's end (#168, `Rebuild::Release`): the
    /// scene thread's time in the rebuild, which the frame thread does not wait for, against
    /// #217's cap on the catch-up (12 s). The copy for the frame thread is in `upload_ms`.
    pub release_ms: f64,
    /// What `pack_ms` is made of (#251), parts of it and not added to it: asking the loader for
    /// what the scene wants and handing the workers their jobs, taking arrivals from the channel,
    /// holding their bricks in the store (the write lock included), and the scene splitting the
    /// bricks under which they are and packing the change.
    pub pack_request_ms: f64,
    pub pack_receive_ms: f64,
    pub pack_hold_ms: f64,
    /// Choosing what the scene takes in next of the bricks that wait for their regions (#577).
    pub pack_take_ms: f64,
    pub pack_arrive_ms: f64,
    /// The part of `pack_arrive_ms` that updates the tree and its levels of detail (#577).
    pub pack_select_ms: f64,
    /// The sampled looks for holes' share of the scene thread's **busy** time above (0 to 1): the
    /// sum of the parts, not wall time, so a thread that is idle most of the time can still read
    /// high. The real-time bench makes one full look at the end of each run for the cross-check:
    /// 0 in a path's frames, and the end look's share in the run's `scene_thread`.
    pub hole_scan_share: f64,
}

impl SceneThread {
    /// What was spent from `then` to `now`.
    fn between(then: Spent, now: Spent) -> Self {
        let ms = |now: Duration, then: Duration| now.saturating_sub(then).as_secs_f64() * 1e3;
        let parts = Self {
            follow_ms: ms(now.follow, then.follow),
            pack_ms: ms(now.pack, then.pack),
            upload_ms: ms(now.publish, then.publish),
            evict_ms: ms(now.evict, then.evict),
            coarse_ms: ms(now.coarse, then.coarse),
            hole_scan_ms: ms(now.hole_scan, then.hole_scan),
            far_ring_ms: ms(now.far_ring, then.far_ring),
            reband_ms: ms(now.reband, then.reband),
            release_ms: ms(now.release, then.release),
            pack_request_ms: ms(now.pack_request, then.pack_request),
            pack_receive_ms: ms(now.pack_receive, then.pack_receive),
            pack_hold_ms: ms(now.pack_hold, then.pack_hold),
            pack_take_ms: ms(now.pack_take, then.pack_take),
            pack_arrive_ms: ms(now.pack_arrive, then.pack_arrive),
            pack_select_ms: ms(now.pack_select, then.pack_select),
            hole_scan_share: 0.0,
        };
        let all = parts.follow_ms
            + parts.pack_ms
            + parts.upload_ms
            + parts.evict_ms
            + parts.coarse_ms
            + parts.hole_scan_ms
            + parts.far_ring_ms
            + parts.reband_ms
            + parts.release_ms;
        Self {
            hole_scan_share: if all > 0.0 {
                parts.hole_scan_ms / all
            } else {
                0.0
            },
            ..parts
        }
    }
}

/// How far under sea level the sea-level crossing goes, and how high over it, in metres: the pit of
/// #146's stepped test (the cap goes off about 20 m under, and comes back on 50 m over).
pub const CROSSING_UNDER_METRES: f64 = 30.0;
pub const CROSSING_OVER_METRES: f64 = 80.0;
/// The longest that the crossing waits at the bottom and at the top for the scene to come to the
/// camera.
pub const CROSSING_HOLD_CAP: Duration = Duration::from_secs(90);

/// The camera held under the sea (#226): it dives to [`CROSSING_UNDER_METRES`] under sea level at
/// [`HELD_DIVE_METRES_PER_SECOND`], under the 10 m/s at which the speed-scaled bands go coarser
/// (a faster dive is measured at that depth and hides the scene this path is for, #168), and stays
/// until the scene has settled there: at the camera, nothing absorbing or rebanding, nothing waiting
/// and the loader with nothing out, or [`HELD_HOLD_CAP`].
pub const HELD_DIVE_METRES_PER_SECOND: f64 = 8.0;
/// The longest that the held camera waits for the scene to settle: the wide scene of a cap that is
/// off peaked 82 s into the hold at full size (#213).
pub const HELD_HOLD_CAP: Duration = Duration::from_secs(240);

/// How many of the slowest frames of a path are kept.
const SLOWEST: usize = 5;

/// One frame over the limit, or among the slowest of its path, with where its time went. The parts
/// are in milliseconds, in the order the frame does them: [`SlowFrame::recentre_ms`], then the
/// update's copy to the GPU, then the draw's encoding and submitting, then the wait for the GPU;
/// `other_ms` is what none of them says (`time_ms` less all five). `camera_ms` and `after_ms` are
/// outside `time_ms`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SlowFrame {
    /// The frame's place in its path (from 0), and the milliseconds from the path's start to the
    /// frame's start.
    pub index: usize,
    pub at_ms: f64,
    /// The frame's time, as the gate measures it, and its CPU part (the recentre, the update's
    /// write and flush, the encode and the submit).
    pub time_ms: f64,
    pub cpu_ms: f64,
    /// Working out the camera, before the frame started: the flights read the store for the
    /// ground, and wait for its lock. Not in the frame's time, but it delays the frame's start.
    pub camera_ms: f64,
    /// `World::recentre`: telling the scene thread the camera and taking what it published.
    pub recentre_ms: f64,
    /// The update's copy to the GPU: the writes queued and the submit that sends them, in all and
    /// each. Zero with no update.
    pub update_ms: f64,
    pub update_write_ms: f64,
    pub update_flush_ms: f64,
    /// Copies written to the staging belt (each a copy on the GPU with a barrier of its own).
    pub writes: u32,
    /// Encoding the draw (the passes, the timer queries' resolving, and finishing the command
    /// buffer), and `Queue::submit`.
    pub encode_ms: f64,
    pub submit_ms: f64,
    /// Waiting for the GPU: after the CPU's clock has stopped. It holds the readback of the pass
    /// times, the device poll and what wgpu frees inside it (the belt's chunks that were used) as
    /// well as the GPU's work.
    pub wait_ms: f64,
    /// What the GPU says its passes of **this frame** took, from the timestamps the passes wrote
    /// (the device's clock, not wall time): the primary pass, the upscale pass, and from the start
    /// of the first to the end of the last (gaps included). Null where the device has no timers or
    /// this frame's own times did not come in (never an earlier frame's: the profiler says which
    /// frame a readback is of).
    pub gpu_primary_ms: Option<f64>,
    pub gpu_upscale_ms: Option<f64>,
    pub gpu_total_ms: Option<f64>,
    /// `wait_ms` less `gpu_total_ms`: what the wait was that was not the passes (the update's
    /// copies, which are queued ahead of them, the driver, other GPU clients, our own cleanup in
    /// the poll). Negative if the passes were already running while the CPU was still in the
    /// submit. Null with `gpu_total_ms`.
    pub wait_not_passes_ms: Option<f64>,
    pub other_ms: f64,
    /// The frame's look at the memory after its time was taken: the store's lock, and the read of
    /// the process's resident memory. Not in `time_ms`. `after_lock_ms` is what of it was the wait
    /// for the store's read lock (taken every sixth frame); the rest is the harness's own read of
    /// the resident memory (every thirtieth) and its bookkeeping, which a player's frame does not
    /// do.
    pub after_ms: f64,
    pub after_lock_ms: f64,
    /// The frame's pacing, which `time_ms` leaves out (#167): the milliseconds from the end of the
    /// frame before (its pacing sleep done) to this frame's start (`before_ms`: working out the
    /// camera and the harness's own bookkeeping), the sleep this frame asked for to fill the
    /// 16.667 ms (`sleep_asked_ms`, 0 for a frame that was already longer) and by how much the
    /// sleep ran over what it asked (`sleep_over_ms`: the thread waking late, which on Windows is
    /// the timer's tick and the scheduler), and the frame's cycle from its start to the end of its
    /// sleep (`cycle_ms`, so the cycle from this frame's start to the next frame's is `cycle_ms`
    /// plus the next frame's `before_ms`). A frame whose `time_ms` is long with a `wait_ms` that is
    /// not the GPU's (`wait_not_passes_ms`) and a normal `cpu_ms` is a late wake-up of the frame
    /// thread inside the device poll; a long `sleep_over_ms` is one inside the sleep.
    pub before_ms: f64,
    /// The harness's own work between the look at the memory and the sleep (working out what the
    /// frame uploaded and its parts for this report), so that `time_ms`, `after_ms`, `between_ms`, `sleep_asked_ms` and
    /// `sleep_over_ms` add up to `cycle_ms`.
    pub between_ms: f64,
    pub sleep_asked_ms: f64,
    pub sleep_over_ms: f64,
    pub cycle_ms: f64,
    /// Of `before_ms`, what the harness itself did between the frames: the look it makes at the
    /// stop of a flight (`Session::look`), which waits for the scene thread to finish a round and
    /// copies what that made to the GPU. A player's frame does not do it. The rest of `before_ms`
    /// is working out the camera (`camera_ms`) and the microseconds of the loop.
    pub harness_ms: f64,
    /// What the update copied: `none`, `patch` (the words it lists) or `rebuild` (new buffers, all
    /// of the scene written), the bytes in all (header and tables included) and those of a patch's
    /// words.
    pub update: &'static str,
    pub upload_bytes: u64,
    pub patch_bytes: u64,
    /// What making a buffer longer cost in this frame, in milliseconds, in the two places it is
    /// paid, and the bytes of the old buffers copied on the GPU: the frame thread's own copy of the
    /// scene (inside `recentre_ms`; its `Vec` is lengthened and filled with zeros), and the GPU's
    /// new buffers and their copies (inside `update_write_ms`). All zero if no buffer grew.
    pub lengthen_ms: f64,
    pub grow_ms: f64,
    pub grown_bytes: u64,
    /// Why this frame's upload was over the plain budget (`jump`, `bands`, `edit`, `growth` or
    /// `operation`, see [`OverBudget`]); null if it was not.
    pub over_budget: Option<&'static str>,
    /// On the hardware backend, what the frame built (#236): BLASes, of them the ones that could
    /// not wait, their boxes, and the submits of acceleration structures. Null on the compute
    /// backend. A frame whose `wait_not_passes_ms` is long says here whether it built much.
    pub hw_blas: Option<u32>,
    pub hw_blas_urgent: Option<u32>,
    pub hw_boxes: Option<u64>,
    pub hw_submits: Option<u32>,
    /// Of `hw_blas`, the BLASes **made** (allocated), and the updates that grew the box pool or
    /// made the TLAS again (#236).
    pub hw_created: Option<u32>,
    pub hw_pool_grew: Option<u32>,
    pub hw_tlas_made: Option<u32>,
    /// With `--hw-wait`: the GPU's time of the frame's BLAS builds and TLAS build (see
    /// `hardware.gpu_blas`), ms.
    pub hw_gpu_blas_ms: Option<f64>,
    pub hw_gpu_tlas_ms: Option<f64>,
    /// The GPU's time from the box pass's end to the builds' start (`hardware.gpu_gap`), ms.
    pub hw_gpu_gap_ms: Option<f64>,
    /// With `--hw-wait`: the memory blocks the allocator made for the frame's recording, the
    /// bytes they reserve and the biggest scratch buffer (`hardware.scratch_bytes`), and the CPU's
    /// finishing of the command buffer and its submit (where wgpu makes the scratch buffers).
    pub hw_blocks_made: Option<u32>,
    pub hw_reserved_grew: Option<u64>,
    pub hw_scratch_bytes: Option<u64>,
    pub hw_finish_ms: Option<f64>,
    pub hw_submit_ms: Option<f64>,
}

/// How many frames of a path were of each kind of update.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct UpdateKinds {
    pub none: usize,
    pub patch: usize,
    pub rebuild: usize,
}

impl UpdateKinds {
    fn add(&mut self, kind: &str) {
        match kind {
            "patch" => self.patch += 1,
            "rebuild" => self.rebuild += 1,
            _ => self.none += 1,
        }
    }
}

/// The slowest frames of a path, in a list of fixed size: no allocation while the frames come.
struct Worst {
    frames: [Option<SlowFrame>; SLOWEST],
    /// What the list is of the most of.
    key: fn(&SlowFrame) -> f64,
}

impl Worst {
    /// The slowest frames.
    fn new() -> Self {
        Self::by(|f| f.time_ms)
    }

    /// The frames with the most of `key`.
    fn by(key: fn(&SlowFrame) -> f64) -> Self {
        Self {
            frames: [None; SLOWEST],
            key,
        }
    }

    fn offer(&mut self, frame: SlowFrame) {
        let key = self.key;
        let value = |slot: &Option<SlowFrame>| slot.as_ref().map_or(f64::NEG_INFINITY, key);
        let least = self
            .frames
            .iter_mut()
            .min_by(|a, b| value(a).total_cmp(&value(b)))
            .expect("the list has room");
        if key(&frame) > value(least) {
            *least = Some(frame);
        }
    }

    /// The most first.
    fn sorted(&self) -> Vec<SlowFrame> {
        let key = self.key;
        let mut frames: Vec<SlowFrame> = self.frames.iter().flatten().copied().collect();
        frames.sort_by(|a, b| key(b).total_cmp(&key(a)));
        frames
    }
}

/// How many indexes of frames over the limit a path keeps.
const OVER_LIMIT_INDEXES: usize = 200;

/// How long the camera stood after a flight before the scene had no soft misses.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Settle {
    /// From the frame the camera stopped in, to the first frame in which the scene is at the
    /// camera (the drawn scene's camera is the frame's) and has no soft misses and nothing waiting:
    /// or to the cap, if it was not. `walk_s`, `reband_s` and `fill_s` are its three parts and add
    /// up to it.
    pub seconds: f64,
    pub settled: bool,
    /// The first part: from the stop to the scene's camera being the frame's (the scene thread
    /// walking to where the camera stopped, with the bands as they are then). The whole of
    /// `seconds` if it never was.
    pub walk_s: f64,
    /// The second part: from there until the scene thread has looked at every node that the
    /// change of the bands for the stop listed (the finer bands' bricks being made round the
    /// stop: the scene thread's own work, `SceneThread::reband_ms`), 0 if it was done by then.
    pub reband_s: f64,
    /// The third part: from there to settled (what is left is the loader's bricks being waited
    /// for, and made into the scene).
    pub fill_s: f64,
}

/// How long what a hold had held back took to catch up (#217).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct CatchUp {
    pub seconds: f64,
    pub settled: bool,
}

/// Cuts of a Still view by what the scene thread's work was (#217). A cut is an update that the
/// frame thread took in while the view was Still: it restarts the Reference view from sample 0 (two
/// Primary frames and a fade). A cut that several kinds of work made counts under each, so the
/// causes add up to at least `cuts`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct StillCutsReport {
    /// Frames of the path that the view was Still for.
    pub still_frames: u64,
    pub cuts: u64,
    pub by_cause: CutCauses,
}

/// How many cuts each kind of work was part of (see [`Cause`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CutCauses {
    pub edit: u64,
    pub bands: u64,
    pub coarse: u64,
    pub follow: u64,
    pub arrival: u64,
    pub coarsen: u64,
    pub reband: u64,
}

impl From<StillCuts> for StillCutsReport {
    fn from(cuts: StillCuts) -> Self {
        Self {
            still_frames: cuts.frames,
            cuts: cuts.cuts,
            by_cause: CutCauses {
                edit: cuts.of(Cause::Edit),
                bands: cuts.of(Cause::Bands),
                coarse: cuts.of(Cause::Coarse),
                follow: cuts.of(Cause::Follow),
                arrival: cuts.of(Cause::Arrival),
                coarsen: cuts.of(Cause::Coarsen),
                reband: cuts.of(Cause::Reband),
            },
        }
    }
}

/// What the scene did between the view going Still and the hold beginning (#217): the game
/// catches the scene up with the camera first, with loading going on and Primary drawn, and
/// holds it then ([`World::hold_still`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct BeforeHold {
    /// How far the scene was behind the camera, in Voxels, when the view went Still: what a hold
    /// at once (the first form of #217) would have held it at, and the Reference view converged on.
    pub lag_when_still_voxels: f64,
    /// And when the hold began: under [`crate::world::CAUGHT_UP_LAG`] unless the cap ended the wait.
    pub lag_when_held_voxels: f64,
    /// From the view going Still to the hold beginning: how long the Reference view started
    /// later than it would have.
    pub waited_s: f64,
    /// The wait ran to [`crate::world::CATCH_UP_CAP`] and the hold began with the scene still behind the camera.
    /// **Expected false:** a cap that is hit means the Reference view starts on a lagging scene.
    pub hit_cap: bool,
}

/// The view held Still after a flight, with the game's policy (the scene catches up with the
/// camera, then loading is paused, as `Mode::Reference` does), and then let go (#217): the cuts
/// that the scene thread made while it was held, and the catch-up after.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct StillAfterFlight {
    /// The catch-up of the scene before the hold began.
    pub before_hold: BeforeHold,
    /// How long the camera was held after the hold began, in seconds.
    pub hold_s: f64,
    /// The cuts while it was held. **The acceptance of #217 is at most 1 cut here**, from scene
    /// patches (the Planet has no Edit in this run).
    pub cuts: StillCutsReport,
    /// From the frame that ended the hold (the view changes, loading goes on) to the first frame
    /// with no soft misses and nothing waiting: the catch-up of what was held back.
    /// Null in a quick run (#708): a time to catch up with the set part-loaded is not the full
    /// run's.
    pub catch_up: Option<CatchUp>,
    /// What the look at every split brick found after the catch-up. Must be 0: nothing held back
    /// leaves a hole.
    pub holes_after_catch_up: u64,
}

/// One path of the camera, with what the frames of it cost.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PathReport {
    pub name: &'static str,
    pub frames: usize,
    pub seconds: f64,
    /// Frame time, up to the GPU being done, and the frame thread's CPU time (see the module).
    pub frame_time: Spread,
    pub frame_cpu: Spread,
    /// What the frame time is made of, by part (the parts of [`SlowFrame`], over every frame of the
    /// path): so that a path that costs more than another can be placed in the recentring, the copy
    /// to the GPU, the encoding, the submit, the wait for the GPU, or what the GPU says its passes
    /// took. The slowest frames have the same parts one by one; this is all of them.
    pub frame_parts: FrameParts,
    /// Where the hardware backend's part of `frame_parts.update` went, by what the frame thread
    /// did (host prep, recording, finish, submit), and how much it built a frame (#236); null on
    /// the compute backend.
    pub hardware: Option<PathHardware>,
    /// The GPU's own time of each pass, by the pass's name, over the frames whose times came in
    /// (#54: GI is passes `gi` and `shade`, and the frame's cost is read against main's here).
    pub gpu_passes: std::collections::BTreeMap<String, Spread>,
    /// The frames' cycle from the start of one to the start of the next (the last frame of the
    /// path has none), and by how much their pacing sleeps ran over what they asked for, over the
    /// frames that slept (#167). A cycle over 16.7 ms that `frame_time` does not show is the
    /// thread waking late from its sleep or the harness between frames; see
    /// [`SlowFrame::sleep_over_ms`].
    pub frame_cycle: Spread,
    pub sleep_overshoot: Spread,
    /// The frames with the longest turn (`before_ms` + `cycle_ms`: from the end of the frame before
    /// to the end of this one's sleep), longest first, with their parts: where a long cycle that
    /// `frame_time` does not show is, and which of `camera_ms`, `harness_ms`, `after_lock_ms`, the
    /// rest of `after_ms` or the sleep it was (#167). Reported; not gated, as a cycle's length
    /// is as much the harness's work between frames as the frame's.
    pub slowest_cycles: Vec<SlowFrame>,
    /// Frames whose time was over the frame-time limit (the gate's: the 99th percentile is held to
    /// it, and this is how many frames there were above it), and the slowest few, worst first, with
    /// their parts. In the min and the max the i-th slowest of each run is taken with the i-th of
    /// the others, member by member, and null if the runs did not all keep as many.
    pub frames_over_limit: usize,
    /// Those frames by what their update was: none, a patch or a rebuild.
    pub frames_over_limit_by_update: UpdateKinds,
    pub slowest: Vec<SlowFrame>,
    /// The places in the path (from 0) of the first frames over the limit, so that where the slow
    /// frames are can be read against where the largest updates are (`largest_updates`): kept up
    /// to a few hundred, `frames_over_limit` says how many there were.
    pub over_limit_at: Vec<usize>,
    /// The frames whose update copied the most bytes, the most first, in the same form as
    /// `slowest`: with `index` and `at_ms` to read against the slow frames, and each one's time,
    /// copies and wait.
    pub largest_updates: Vec<SlowFrame>,
    /// How far behind the camera the scene that was drawn was, at each frame of the path: the
    /// distance between the frame thread's camera and the centre of the scene it draws (the one the
    /// scene thread had published, and the frame thread taken), in Voxels and in `d0` (the
    /// report's, so that it reads against the jump: 2 `d0`), the most and the 99th percentile. A
    /// scene that is always walked to, never made again, falls behind without limit above the
    /// speed it keeps up at; a path that ends with the camera standing ends with the lag the
    /// scene has then (0 if it has caught up).
    pub scene_lag_voxels_max: f64,
    pub scene_lag_d0_max: f64,
    pub scene_lag_voxels_p99: f64,
    pub scene_lag_d0_p99: f64,
    /// The mean of the drawn scene's lag over the frames of the path, in `d0` (#168: how far
    /// behind the camera the scene is for most of a flight, which the maximum and the 99th
    /// percentile do not say). Reported, not gated.
    pub scene_lag_d0_mean: f64,
    /// Rounds in which the scene thread moved the scene to the camera, and in which it held work
    /// back for the upload budget (`Done::follow_steps` and `budget_cuts`), and the frames that
    /// scored a camera soft miss in each second of the path (the flights only; empty for the
    /// others): whether they are at the start of a flight, or all along it.
    pub scene_follow_steps: u64,
    pub scene_budget_cuts: u64,
    /// Times the camera's speed gave a depth back and the scene was made again at it
    /// (`Rebuild::Release`; `SceneThread::release_ms` is the scene thread's time in it) instead of
    /// the nodes being looked at again, and the frame thread's cost of taking one: the longest
    /// frame that had it, and the longest of those frames' update (the copy to the GPU). 0 if
    /// none was in the path's frames.
    pub scene_release_rebuilds: u64,
    pub release_frame_ms_max: f64,
    pub release_update_ms_max: f64,
    /// The frames with a camera soft miss in each second of the path (the second a frame began in,
    /// counted from the path's first frame): one entry for every second the path's frames cover,
    /// so a path of 10 s has 10, and a last entry of 0 is a second without a miss (an array that
    /// ended at the last second with one made a miss at 5 to 6 s look like a path of 6 s).
    pub camera_soft_miss_per_second: Vec<u32>,
    /// The camera misses split by what can have caused them (#168): a frame whose drawn scene is
    /// further from the camera than level 0 reaches (`floor(1)` less the hysteresis: the miss
    /// score asks for level 0 within it of the frame's camera) is a miss by construction, whatever
    /// the loader has made, so the frames over that lag are counted (`lag_over_floor_frames`,
    /// misses or not), and the misses are the **lag side** (the frame was over it: the scene
    /// thread's following, P1) or the **loader side** (it was not: a brick that the bands ask for
    /// is not there, which is decision A's). They add up to `camera_soft_miss_frames`.
    pub camera_soft_miss_lag_side: usize,
    pub camera_soft_miss_loader_side: usize,
    /// The camera misses by the level of the brick that was drawn whole under the camera (#251):
    /// entry `l` is the frames in which it was of level `l`. Empty for a path with none scored.
    pub camera_soft_miss_by_level: Vec<u32>,
    pub lag_over_floor_frames: usize,
    /// The scene's buffers in use and the bricks drawn at each level when the path ended (to be
    /// read against `scene_used_peak_mib`: a peak over it is a transient).
    pub scene_used_end_mib: f64,
    pub scene_level_bricks_end: Vec<usize>,
    /// What the frames' uploads came to, and how often the budget cut them.
    pub upload: PathUpload,
    /// Soft misses a frame reported. The scene thread counts them ten times a second at the most,
    /// and less often when a count takes long (a twentieth of its time at the most: every few
    /// seconds with millions of bricks waiting, as in the cold start), so a frame reports the last
    /// count.
    pub soft_misses: Series,
    pub soft_misses_per_frame: f64,
    /// Frames in which the ground straight below **the frame's camera** (one ray down from it) was
    /// drawn coarser than the bands ask at its distance, with the bands' hysteresis: the soft miss
    /// of what the player sees, which the scene thread's own count (`soft_misses`, against the
    /// scene's camera, which lags the frame's) does not say. **This is what is gated**, on the
    /// flights (ADR 0009, #168).
    pub camera_soft_miss_frames: usize,
    /// What the loader did in the path's frames: the bricks the
    /// generator was asked for, and the bricks of the arrivals that the scene thread took in, so
    /// that a flight that falls short can be read as limited by the generator (few generated, many
    /// waiting) or not. And the loader's queue (the bricks asked for and not yet taken in, as of
    /// each frame): its most and its mean over the frames.
    pub generated_bricks: u64,
    pub arrived_bricks: u64,
    pub loader_queue_max: usize,
    pub loader_queue_mean: f64,
    /// What the loader's workers did with their time in the path, summed over them, in seconds:
    /// generating, and waiting with jobs queued because they were as far ahead as they may be (the
    /// scene thread's taking in is what limits the loader when this is most of it, #168); and how
    /// many times the scene thread took in what the loader made (the time of that is
    /// `scene_thread.pack_ms`), and in how many it stopped because its slice was used up.
    pub loader_generating_s: f64,
    pub loader_held_back_s: f64,
    pub stream_calls: u64,
    pub stream_slices_used: u64,
    /// How long the jobs that the scene thread took in during the path waited, by class (the
    /// bands split the brick, the margin, prefetch) and by part (#251): in the scene thread's own
    /// outbox, in the workers' queue, being made, in the channel until it was taken in, and all
    /// of those. For reading a flight's camera misses as the generator's, the queue's order or the
    /// scene thread's taking in. Of the machine's clock: not deterministic, not gated.
    pub loader_latency: LoaderLatency,
    /// The jobs that the workers had taken and the scene thread had not taken in, as of each frame
    /// (at `MAX_AHEAD` the workers wait for it, #251): the mean, the most, and the frames that
    /// were at the most.
    pub loader_ahead_mean: f64,
    pub loader_ahead_max: usize,
    pub loader_frames_at_max_ahead: usize,
    /// A flight's seconds one by one (#251; empty for the other paths): the camera misses, the
    /// loader's queue and the scene thread's work in each, to see what the second of a miss
    /// looked like.
    pub by_second: Vec<SecondReport>,
    /// Publishes of the scene thread in the path's frames, those in which the published scene had
    /// a hole, the holes at them summed (what the scene's incremental count said at each publish),
    /// and the mean holes per publish. Zero publishes if nothing changed in the path's frames;
    /// that scene was checked at the publish before it and is unchanged.
    pub publishes: u64,
    pub hole_publishes: u64,
    pub holes: u64,
    pub holes_per_publish: f64,
    /// The scene thread's time in the frames of the path.
    pub scene_thread: SceneThread,
    /// The longest round of the scene thread in the frames of the path, in milliseconds (no
    /// sampled look for holes runs in the real-time mode), and the longest single update of the
    /// scene to a camera in it (a step of following the camera): the longest that the scene stood
    /// still for the frame thread (`SceneWorker::take_longest`). The sea-level crossing's update is
    /// held against the other paths' worst.
    pub scene_round_max_ms: f64,
    pub scene_update_max_ms: f64,
    /// The updates in which the horizon cap came on or went off, and the longest update that was
    /// one of those or part of absorbing one (the revisiting goes on after the flip, and into the
    /// next path if the camera has stopped: its figures are in the path where it ends).
    pub cap_flips: u64,
    pub cap_flip_max_ms: f64,
    /// The most MiB of the scene in use at the end of one of the path's frames (the run's
    /// `memory.scene_used_peak_mib`, the gate, is the most of these and of the looks between frames).
    pub scene_used_peak_mib: f64,
    /// Absorbing a flip: the most nodes that waited to be revisited at once, the updates that
    /// were absorbing, and the milliseconds from the update that found a flip to the one that
    /// ended its absorbing (summed over the spans that ended in the path; flips that overlap are
    /// one span, and `absorb_updates` counts the same span's updates).
    pub backlog_peak: u64,
    pub absorb_updates: u64,
    pub absorb_ms: f64,
    /// For the stop after a flight only.
    pub settle: Option<Settle>,
    /// For the stop after a flight only (#217): the cuts the view would have had, from the frame it
    /// has stood for [`STILL_FRAMES`] frames. Nothing is held back in this path (it measures the
    /// settle time), so this is what a Still view gets when the scene thread works as it does for
    /// the Primary view; [`RunReport::still_after_flight`] is the game's policy.
    pub still_cuts: Option<StillCutsReport>,
    /// Frames of the path in which the camera was held to the ball that the Guard made so far
    /// covers ([`World::hold_to_guard`]). Only in a quick run (#708): the full run starts its
    /// paths with the Guard complete.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held_to_guard_frames: Option<usize>,
}

/// The time of a part of the jobs' waiting (#251, [`LoaderLatency`]): the mean, the upper bound of
/// the bin of the 99th percentile (the last bin has none: 500 says "over 250"), and the jobs
/// that took over 100 ms (the last two bins).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct LatencyFigures {
    pub mean_ms: f64,
    pub p99_ms: f64,
    pub over_100_ms: u64,
}

/// What the jobs of one class waited for (#251): how many were taken in, and each part's time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct ClassLatency {
    pub jobs: u64,
    /// From the scene thread asking for the brick's children to the workers' queue having the job
    /// (a sync that found the workers busy with the queue leaves it in the outbox).
    pub outbox: LatencyFigures,
    /// In the workers' queue, until a worker took it: the order and the `MAX_AHEAD` bound.
    pub queued: LatencyFigures,
    /// Being generated.
    pub made: LatencyFigures,
    /// Made, and in the channel until the scene thread took it in.
    pub waited: LatencyFigures,
    /// All four.
    pub total: LatencyFigures,
}

/// [`crate::loader::Latency`] as the report has it, by class (#251).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct LoaderLatency {
    pub drawn: ClassLatency,
    pub margin: ClassLatency,
    pub prefetch: ClassLatency,
}

impl LoaderLatency {
    fn of(latency: &crate::loader::Latency) -> Self {
        let class = |class: usize| {
            let figures = |phase: usize| LatencyFigures {
                mean_ms: latency.mean_ms(class, phase),
                p99_ms: latency.p99_ms(class, phase),
                over_100_ms: latency.over_100_ms(class, phase),
            };
            ClassLatency {
                jobs: latency.jobs(class),
                outbox: figures(0),
                queued: figures(1),
                made: figures(2),
                waited: figures(3),
                total: figures(4),
            }
        };
        Self {
            drawn: class(2),
            margin: class(1),
            prefetch: class(0),
        }
    }
}

/// One second of a flight (#251): what the loader and the scene thread were doing in the frames
/// that began in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct SecondReport {
    pub second: usize,
    pub frames: u32,
    /// Frames with a camera soft miss.
    pub camera_soft_misses: u32,
    /// The loader's queue (bricks asked for and not taken in), and the jobs ahead of the scene
    /// thread, as of the frames.
    pub loader_queue_mean: f64,
    pub loader_queue_max: usize,
    pub loader_ahead_mean: f64,
    /// Bricks taken in during the second, and the scene thread's time in it, in milliseconds.
    pub arrived_bricks: u64,
    pub scene_follow_ms: f64,
    pub scene_pack_ms: f64,
    pub scene_reband_ms: f64,
    /// The most the drawn scene was behind the camera, in `d0`.
    pub lag_d0_max: f64,
}

/// A second's frames, summed (the arrays of [`Capture`]'s seconds).
#[derive(Clone, Copy, Default)]
struct SecondSum {
    frames: u32,
    misses: u32,
    queue_sum: u64,
    queue_max: usize,
    ahead_sum: u64,
    lag_max: f64,
    /// What the world had counted when the second's last frame had been taken.
    arrived: u64,
    spent: Spent,
}

/// The cold start: the world made, and the frames at the Spawn until the resident set is complete.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ColdStart {
    /// Making the world map, which the client does before it loads the Planet: not in the time
    /// to control. Built, or read from the cache folder (#264: the stderr line says which, and
    /// `BHAYANAK_NO_MAP_CACHE=1` makes it built every time). Null for the test Planet's.
    pub world_map_s: Option<f64>,
    /// [`crate::load`]: the spawn ring, the Guard, and the first scene.
    pub load_s: f64,
    /// The spawn ring (20 m, #168), which is when the player has control (ADR 0009), and the part
    /// of the Guard after it that a camera within 2 km of the Spawn could see (#220:
    /// `guard_cells_at_control` of the `guard_cells` cells of the Guard, as
    /// [`crate::loader::plan_guard`] says), which the window waits for as well so that nothing
    /// visible past the ring is sky. Both are in
    /// `load_s`. **The `spawn_ring_s` gate is on the ring.**
    pub spawn_ring_s: f64,
    pub guard_s: f64,
    /// The cells of the Guard, in all (the bricks of the pyramid's top level that hold it, see
    /// `Planet::guard_cells`), and how many of them were made before the window opened (#220). The
    /// rest are made by the loader's workers in the background, `GUARD_WORKERS` of them at a time
    /// while there is other work. 0 for the test Planet's, whose Guard is whole at the start.
    pub guard_cells: u32,
    pub guard_cells_at_control: u32,
    /// The real time to control: from the world map being ready to the window opening (`load`
    /// returning: the ring, the Guard's visible part and the first scene, which is when `main`
    /// opens it). **The `time_to_control_s` gate is on this**: 5 s, and 15 s on the low-end profile (#247).
    pub time_to_control_s: f64,
    /// From the start of the load to the first frame with level 0 under the camera: one ray from
    /// the camera straight down hits the ground at level 0. This is **not** the spec's time to
    /// control (the ring of 20 m round the Spawn at full detail, and the character standing in it:
    /// the bench has no server). The spawn ring is made inside [`crate::load`], so this is the
    /// load time and about a frame.
    pub time_to_level_0_under_camera_s: f64,
    /// From the start of the load to the Guard being complete: the last cell taken in by the scene
    /// thread, seen by the first frame after it (#220). Reported, not gated; the camera's flights
    /// start after the fill, which waits for it, and until then a flying camera is held to 2 km of
    /// the Spawn ([`World::hold_to_guard`]).
    /// Null in a quick run (#708) if it was not complete by the end of the paths.
    pub guard_complete_s: Option<f64>,
    /// From the start of the load to the resident set being complete. Null in a quick run unless
    /// it was complete when the player had control.
    pub fill_s: Option<f64>,
    /// Seconds after control until every drawn brick still waiting for the loader whose box
    /// intersects the 1–5 km ring around the camera is drawn within 1 level (and within 2 levels)
    /// of its band's level (#430); `None` if it never fires. Recorded, not gated: the cold-start
    /// far-ring metric.
    pub far_ring_within_1_s: Option<f64>,
    pub far_ring_within_2_s: Option<f64>,
    /// Seconds from the start of the load until every drawn brick within each of [`NEAR_RADII_M`]
    /// of the camera is at the level its band wants (#544), with the scene at the camera; `None` if
    /// it never fired. The Plant pass is the same as the ground alone at these radii: it starts at
    /// level 7, which no band within 800 m asks for. Recorded, not gated.
    pub near_complete_s: [Option<f64>; NEAR_RADII_M.len()],
    /// An Edit made at the Spawn while the loader was filling the resident set (#168: a long
    /// slice of taking in is on the scene thread at the time, and the Edit waits for the round to
    /// end or for the slice to give way), timed as the one after the paths is. Null if the fill
    /// was over before one could be made. Reported, not gated.
    pub edit_during_fill: Option<EditLatency>,
    /// The bricks that the loader had been asked for and not taken in when that Edit was made: the
    /// streaming's, not the cells of the Guard, which are made beside them (#220).
    pub edit_during_fill_pending: usize,
}

/// What the run held, at the most.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Memory {
    /// The largest resident set of the samples taken during the run, where the system says: the
    /// working set on Windows, `VmRSS` on Linux. A sample is taken every 30 frames of the paths and
    /// the cold start, and at the start and the end of the run; not during the sizing, the looks
    /// for holes or the waits between paths. The samples are of this process, so the allocator may
    /// still hold memory from the normal bench and from earlier runs: the first run's figure is
    /// the cleanest reading of what a run needs.
    pub resident_peak_mib: Option<f64>,
    /// The OS's own peak for the **whole process** since it began, which includes the normal
    /// bench's generation of the Planet and every earlier run (the peak working set cannot be reset
    /// on Windows): only an upper bound of this run's. **The low-end RAM gate is on this.**
    pub whole_process_peak_mib: Option<f64>,
    /// The peak committed memory since the process began: `PeakPagefileUsage` on Windows (peak
    /// commit charge) and `VmPeak` on Linux (peak virtual address space). Reported, not gated.
    pub whole_process_commit_peak_mib: Option<f64>,
    /// What the run was doing when `resident_peak_mib` was last raised (the step label), or empty
    /// where the system does not report a peak.
    pub resident_peak_in: String,
    /// What the run was doing when `whole_process_peak_mib` was last raised.
    pub whole_process_peak_in: String,
    /// The scene's buffers in use (`Scene::used_bytes`), at the most of what the scene thread said,
    /// which it works out every 250 ms: not a value per frame. **The memory gate is on this**, not
    /// on what the GPU reserves.
    pub scene_used_peak_mib: f64,
    /// What the run was doing when `scene_used_peak_mib` was reached (a path's name, or the wait
    /// between paths, "the loader's catch-up after ..."; #168). Reported.
    pub scene_used_peak_in: String,
    /// The bricks drawn at each level when `scene_used_peak_mib` was reached.
    pub scene_used_peak_level_bricks: Vec<usize>,
    /// The scene's buffers as the GPU reserves them, used or not (`Scene::reserved_bytes`): this
    /// is the VRAM the scene takes, after its growths (a buffer that fills grows, #145: the most
    /// of the frames' is given). Reported; not gated.
    pub scene_reserved_mib: f64,
    /// What the device's allocator keeps at the end of the run, all of the GPU's buffers and not
    /// the scene's alone (#236): the memory blocks it holds, what they reserve, and what is
    /// allocated in them. The allocator **keeps up to two empty blocks** of a memory type (the
    /// patched `gpu-allocator`, `third_party/gpu-allocator/PATCH.md`), and the hardware backend makes
    /// the blocks of `hw::SPARE_BUFFERS` buffers of 60 MiB before its first build (two blocks, 384
    /// to 512 MiB), so this is the memory that the fix for the stall of a block made on a frame
    /// costs. `None` where the allocator cannot say. Reported; not gated (`scene_used_peak_mib` is).
    pub device_blocks: Option<u64>,
    pub device_reserved_mib: Option<f64>,
    pub device_allocated_mib: Option<f64>,
    /// How many of `device_blocks` have nothing allocated in them, and what they reserve: the
    /// part of the reserve that is kept and not used (the allocator keeps at most two of a memory
    /// type, `third_party/gpu-allocator/PATCH.md`); the rest of `device_reserved_mib` less
    /// `device_allocated_mib` is free space inside blocks that are used.
    pub device_empty_blocks: Option<u64>,
    pub device_empty_mib: Option<f64>,
    /// The peak **during a growth** (ADR 0004's accounting is of the buffers after it): the GPU's
    /// buffers at the most while a buffer grew, the old buffer and the new one both counted
    /// (`Tracer::peak_growth_bytes`: what the buffers held before, plus the new ones; 0 if none
    /// grew); and the frame thread's copy of the scene at the most, its reserved bytes after a growth plus the old
    /// words of the buffers that grew in that frame (a `Vec` that is lengthened may hold the old
    /// allocation and the new at once, which is what the platform's allocator does when it cannot
    /// extend in place: the upper bound; the scene thread's own copy, which grows the same way a
    /// round earlier, is not in it). Reported; not gated, and `scene_used_peak_mib` stays the gate.
    pub scene_gpu_peak_growth_mib: f64,
    pub scene_host_peak_growth_mib: f64,
    /// The GPU's peak while a **rebuilt** scene was made (the old scene's buffers and the new
    /// ones: a jump or other bands), apart from the growths'. 0 if there was none.
    pub scene_gpu_peak_rebuild_mib: f64,
    /// The store's size as its budget counts it, looked at every few frames, and the most it may
    /// hold before eviction starts.
    pub store_peak_bricks: u64,
    pub store_limit_bricks: u64,
    /// What the **sampled** resident peak (`resident_peak_mib`) was made of, at the sample that
    /// saw it (#439); this is a snapshot of that sampled peak, not of the OS's
    /// `whole_process_peak_mib` (which may have been reached earlier, before this run).
    pub breakdown: MemoryBreakdown,
    /// Only in a quick run (#708): that the numbers above were taken with the set part-loaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<&'static str>,
}

/// What the dig of a run came to.
enum Edit {
    Taken(EditLatency),
    /// There was no Edit to time, and the reason.
    NotMade(&'static str),
}

/// The Edit of the run: a dig of the default Tool at the Spawn after the stop, the one measure
/// that the stepped mode cannot make (ADR 0006's bound, which needs the real scene thread). Reported,
/// not gated.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct EditLatency {
    /// Frames from the frame the Edit was made in (it is made before that frame's look at the
    /// scene, where the game makes it) to the frame whose look took it in: 1 is the bound (an Edit
    /// made in frame N shows in N+1), 0 the frame that made it.
    pub frames: u64,
    /// The same in milliseconds: from before the Edit's call to the end of the look that took it in.
    pub ms: f64,
    /// The Edit's own call on the frame thread: planning and writing the bricks.
    pub call_ms: f64,
}

/// The end-of-run cross-check of the incremental hole count against the full look (one full look
/// per run, outside the measured frames). The holes gate fails if the two differ or either is
/// above 0.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct HolesCrossCheck {
    /// The scene's incremental count at the last publish.
    pub incremental: u64,
    /// The full look's count at the end of the run (`Scene::look_for_holes`).
    pub full: u64,
    /// The full look's time in the scene thread, milliseconds.
    pub look_ms: f64,
}

/// One run of the paths.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RunReport {
    pub cold_start: ColdStart,
    /// The cold start, then each path.
    pub paths: Vec<PathReport>,
    /// The scene thread's time over the whole run.
    pub scene_thread: SceneThread,
    /// Publishes over the whole run, from the moment the measuring began (the paths, the catching
    /// up between them, the sizing and the Edit), those in which the published scene had a hole,
    /// the holes at them summed, and the mean per publish: **this is what the holes gate is held
    /// to**, not the sum of the paths'.
    pub publishes: u64,
    pub hole_publishes: u64,
    pub holes: u64,
    pub holes_per_publish: f64,
    /// The incremental count and the one full look at the end of the run, and the look's time.
    pub holes_cross_check: HolesCrossCheck,
    /// Null if the dig could not be made: see `edit_not_made`.
    pub edit_latency: Option<EditLatency>,
    /// Why there was no Edit to time: `nothing in reach` (the camera at the Spawn looks at no
    /// Voxel within reach) or `refused` (the client knew the server would turn it down). Null when
    /// the Edit was made. An Edit that was made and never taken in is an error of the run, not this.
    pub edit_not_made: Option<&'static str>,
    pub memory: Memory,
    /// The client's sizing constants against what was measured at full size, with the resident set
    /// complete. Reported; the check of it is not a gate.
    /// Null in a quick run (#708), which never has the set complete.
    pub sizing: Option<Sizing>,
    /// The view held Still after a flight (#217).
    pub still_after_flight: StillAfterFlight,
    /// A control for the frame time: 180 frames with the camera standing at the Spawn, **not paced**
    /// (each frame follows the one before at once, as the GPU bench's do), with the same parts and
    /// per-pass GPU times as a path. A frame time that is much more paced than unpaced is the GPU
    /// (or its driver) idling between frames, which the game's own frames do too; one that is the
    /// same is the work. Not gated, and not one of `paths`.
    pub unpaced_control: PathReport,
    /// The ground the run was on (#309): the Spawn's direction, and the share of each flight in
    /// crystal country and its mean roughness. Reported, not gated; it says what ground the other
    /// numbers were taken on.
    pub ground: GroundReport,
    /// Only in a quick run (#708): how it waited between the paths.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quick: Option<QuickReport>,
}

/// What a quick run (#708) did in place of waiting for the whole resident set.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct QuickReport {
    /// The radius of the near ground that a wait ends at ([`QUICK_NEAR_RADIUS_M`]).
    pub near_radius_m: u16,
    /// The most that a wait goes on for, seconds.
    pub wait_limit_s: f64,
    /// Bricks that the loader still had to make when the first path after the cold start began:
    /// how far from complete the set was.
    pub loader_pending_at_first_path: usize,
    /// The waits between the paths, in order.
    pub waits: Vec<BetweenWait>,
}

/// One wait of a quick run at the Spawn, between two paths.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct BetweenWait {
    /// What came before it.
    pub after: &'static str,
    pub seconds: f64,
    pub ended: WaitEnded,
}

/// What ended a wait of a quick run. Reaching the limit is not an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum WaitEnded {
    /// The scene was at the camera and the ground within [`QUICK_NEAR_RADIUS_M`] at its band's
    /// level.
    #[serde(rename = "near ground in")]
    NearGroundIn,
    #[serde(rename = "limit")]
    Limit,
}

/// A measure against what it is held to.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Limit {
    /// The worst over the runs (and the paths).
    pub worst: f64,
    pub limit: f64,
}

impl Limit {
    pub(crate) fn over(&self) -> bool {
        self.worst > self.limit
    }
}

/// The low-end process-RAM target (MiB) beside the 5120 MiB gate (#439): above this is warned,
/// not over. It is the issue's 4.5 GiB goal.
pub const LOW_END_PROCESS_RAM_WARN_MIB: f64 = 4608.0;

/// The gates of the real-time mode (the budgets' `[streaming]`), each held to the worst run.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Gates {
    /// The 99th percentile of frame time, of the worst path of the worst run.
    pub frame_time_p99_ms: Limit,
    pub frame_cpu_p99_ms: Limit,
    /// Holes at publishes over each whole run, summed over the runs.
    pub holes: Limit,
    /// The fewest publishes of any run and of any path of any run. The holes gate fails on 0 in
    /// a run; the fewest in a path is reported (a wedged scene thread that pauses during a path
    /// shows here and in the summary).
    pub publishes_fewest_in_a_run: u64,
    pub publishes_fewest_in_a_path: u64,
    /// The memory gate has two measures: the scene's buffers in use (not what the GPU reserves) and
    /// the store.
    /// Null in a quick run (#708), where the set is not complete: see `not_measured`.
    pub scene_mib: Option<Limit>,
    pub store_bricks: Option<Limit>,
    /// The whole process's resident peak, in MiB, on a low-end run (#439): checked only when
    /// [`machine::Profile::is_low_end`], and zero on a default run. Checked against
    /// `low_end_process_ram_mib` (5120 MiB); a low-end run whose system reports no peak is over.
    /// Null in a quick run.
    pub process_ram_mib: Option<Limit>,
    /// The low-end target beside the gate (#439): the same peak against 4608 MiB (4.5 GiB). Over
    /// this is a warning (printed with the bench summary), not a gate; zero on a default run.
    pub process_ram_target_mib: Option<Limit>,
    /// Frames on the flights (the flights at 2 m and 50 m, the take-off and the turn) in which the
    /// ground below the frame's camera was drawn coarser than the speed-scaled bands ask
    /// ([`PathReport::camera_soft_miss_frames`]), at the most of a run. The speed-scaled level is
    /// not a soft miss (#168).
    pub camera_soft_miss_frames: Limit,
    /// The scene thread's own soft-miss frames on the same flights (against the scene's camera,
    /// which lags the frame's), at the most of a run: **reported, not gated**.
    pub scene_soft_miss_frames: u64,
    /// The drawn scene's lag behind the camera, in `d0`, at the most over the four flights of the
    /// worst run. Main's value plus a margin for now; it tightens once the follow fixes land.
    pub scene_lag_d0_max: Limit,
    /// The spawn ring's generation (ADR 0009), at the most of the runs.
    pub spawn_ring_s: Limit,
    /// From the world map being ready to the window opening (the ring and the Guard), at the most
    /// of the runs.
    pub time_to_control_s: Limit,
    /// The settle time after the stop, at the most of the runs (the cap's if one did not settle,
    /// which is over whatever the limit): the scene at the camera, no soft miss, nothing waiting.
    /// Null in a quick run.
    pub settle_s: Option<Limit>,
    /// The `gi` pass's GPU time (#54), mean and 99th percentile, of the worst path of the worst run:
    /// the pass's own 1.5 ms in the run on the full-size Planet.
    pub gi_mean_ms: Limit,
    pub gi_p99_ms: Limit,
    /// How many paths of the runs had a time for the `gi` pass. **0 is over**: a gate that looked at
    /// nothing has not passed (a GPU with no timers has no pass times).
    pub gi_paths_timed: u64,
    /// The gates that are over: `frame_time`, `frame_cpu`, `holes`, `memory`, `process_ram`,
    /// `soft_misses`, `scene_lag`, `spawn_ring`, `time_to_control`, `settle`, `gi`, and
    /// `starting_bias`: a full-size run of the default profile that did not start at the default
    /// LOD bias ([`ProfileReport`]).
    pub over: Vec<&'static str>,
    /// What this run could not judge and no gate reads (#708): empty, and left out of the JSON,
    /// for a full run. A gate listed here is null above, which is not a pass of it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_measured: Vec<&'static str>,
}

/// What a quick run (#708) cannot judge, by name: the gates that are null in it, and the other
/// numbers that need the whole set.
pub const NOT_MEASURED_IN_QUICK: [&str; 7] = [
    "scene_mib",
    "store_bricks",
    "process_ram",
    "settle",
    "sizing",
    "fill_time",
    "catch_up_after_still",
];

impl Gates {
    /// A quick run (#708) never has the resident set complete, so the gates that read it are null,
    /// not over, and listed in `not_measured` with the other numbers that need it.
    fn leave_out_what_a_quick_run_cannot_judge(&mut self) {
        self.scene_mib = None;
        self.store_bricks = None;
        self.process_ram_mib = None;
        self.process_ram_target_mib = None;
        self.settle_s = None;
        self.over
            .retain(|&gate| !matches!(gate, "memory" | "process_ram" | "settle"));
        self.not_measured = NOT_MEASURED_IN_QUICK.to_vec();
    }
}

/// Holds `runs` to `budgets`: the worst of the runs for each gate.
///
/// `low_end` is whether the runs were on the low-end profile ([`machine::Profile::is_low_end`]):
/// they are held to `low_end_time_to_control_s` where the others are held to `time_to_control_s`
/// (#247), to `low_end_spawn_ring_s` where the others are held to `spawn_ring_s` (#287), and to
/// `low_end_scene_mib` where the others are held to `scene_mib`, and every other gate is the same.
pub fn gates(runs: &[RunReport], budgets: &StreamingBudgets, low_end: bool) -> Gates {
    let paths = || runs.iter().flat_map(|r| &r.paths);
    let worst = |values: &mut dyn Iterator<Item = f64>| values.fold(0.0, f64::max);
    let frame_time_p99_ms = Limit {
        worst: worst(&mut paths().map(|p| p.frame_time.p99_ms)),
        limit: budgets.frame_time_p99_ms,
    };
    let frame_cpu_p99_ms = Limit {
        worst: worst(&mut paths().map(|p| p.frame_cpu.p99_ms)),
        limit: budgets.frame_cpu_p99_ms,
    };
    let holes = Limit {
        worst: runs
            .iter()
            .map(|r| {
                r.holes
                    .max(r.holes_cross_check.incremental)
                    .max(r.holes_cross_check.full)
            })
            .sum::<u64>() as f64,
        limit: budgets.holes as f64,
    };
    let publishes_fewest_in_a_run = runs.iter().map(|r| r.publishes).min().unwrap_or(0);
    let publishes_fewest_in_a_path = paths().map(|p| p.publishes).min().unwrap_or(0);
    // No run at all (the first failed) is an error of the report, not a pass or a failure of this.
    let checked = runs.is_empty() || publishes_fewest_in_a_run > 0;
    let cross_checked = runs.is_empty()
        || runs.iter().all(|r| {
            r.holes_cross_check.incremental == r.holes_cross_check.full
                && r.holes_cross_check.incremental == 0
        });
    let scene_mib = Limit {
        worst: worst(&mut runs.iter().map(|r| r.memory.scene_used_peak_mib)),
        limit: if low_end {
            budgets.low_end_scene_mib
        } else {
            budgets.scene_mib
        },
    };
    let store_bricks = Limit {
        worst: worst(&mut runs.iter().map(|r| r.memory.store_peak_bricks as f64)),
        limit: runs
            .iter()
            .map(|r| r.memory.store_limit_bricks as f64)
            .reduce(f64::min)
            .unwrap_or(0.0),
    };
    let process_ram_missing = low_end
        && runs
            .iter()
            .any(|r| r.memory.whole_process_peak_mib.is_none());
    let process_ram_mib = Limit {
        worst: if low_end {
            worst(
                &mut runs
                    .iter()
                    .map(|r| r.memory.whole_process_peak_mib.unwrap_or(0.0)),
            )
        } else {
            0.0
        },
        limit: budgets.low_end_process_ram_mib,
    };
    let process_ram_target_mib = Limit {
        worst: process_ram_mib.worst,
        limit: LOW_END_PROCESS_RAM_WARN_MIB,
    };
    let camera_soft_miss_frames = Limit {
        worst: worst(&mut runs.iter().map(|r| {
            r.paths
                .iter()
                .filter(|p| FLIGHTS.contains(&p.name))
                .map(|p| p.camera_soft_miss_frames as f64)
                .sum::<f64>()
        })),
        limit: budgets.camera_soft_miss_frames as f64,
    };
    let scene_soft_miss_frames = runs
        .iter()
        .map(|r| {
            r.paths
                .iter()
                .filter(|p| FLIGHTS.contains(&p.name))
                .map(|p| p.soft_misses.frames_with as u64)
                .sum::<u64>()
        })
        .max()
        .unwrap_or(0);
    let scene_lag_d0_max = Limit {
        worst: worst(
            &mut paths()
                .filter(|p| FLIGHTS.contains(&p.name))
                .map(|p| p.scene_lag_d0_max),
        ),
        limit: budgets.scene_lag_d0_max,
    };
    let spawn_ring_s = Limit {
        worst: worst(&mut runs.iter().map(|r| r.cold_start.spawn_ring_s)),
        limit: if low_end {
            budgets.low_end_spawn_ring_s
        } else {
            budgets.spawn_ring_s
        },
    };
    let time_to_control_s = Limit {
        worst: worst(&mut runs.iter().map(|r| r.cold_start.time_to_control_s)),
        limit: if low_end {
            budgets.low_end_time_to_control_s
        } else {
            budgets.time_to_control_s
        },
    };
    let unsettled = paths().any(|p| p.settle.is_some_and(|s| !s.settled));
    let settle_s = Limit {
        worst: worst(&mut paths().filter_map(|p| p.settle.map(|s| s.seconds))),
        limit: budgets.settle_s,
    };
    let gi_times: Vec<&Spread> = paths()
        .filter_map(|p| p.gpu_passes.get("gi"))
        .filter(|s| s.samples > 0)
        .collect();
    let gi_paths_timed = gi_times.len() as u64;
    let gi_mean_ms = Limit {
        worst: worst(&mut gi_times.iter().map(|s| s.mean_ms)),
        limit: budgets.gi_mean_ms,
    };
    let gi_p99_ms = Limit {
        worst: worst(&mut gi_times.iter().map(|s| s.p99_ms)),
        limit: budgets.gi_p99_ms,
    };
    let over = [
        ("frame_time", frame_time_p99_ms.over()),
        ("frame_cpu", frame_cpu_p99_ms.over()),
        ("holes", holes.over() || !checked || !cross_checked),
        ("memory", scene_mib.over() || store_bricks.over()),
        (
            "process_ram",
            low_end && (process_ram_mib.over() || process_ram_missing),
        ),
        ("soft_misses", camera_soft_miss_frames.over()),
        ("scene_lag", scene_lag_d0_max.over()),
        ("spawn_ring", spawn_ring_s.over()),
        ("time_to_control", time_to_control_s.over()),
        // A run that was still unsettled at the cap is over, whatever the cap is.
        ("settle", settle_s.over() || unsettled),
        (
            "gi",
            gi_mean_ms.over() || gi_p99_ms.over() || (!runs.is_empty() && gi_paths_timed == 0),
        ),
    ]
    .into_iter()
    .filter_map(|(name, over)| over.then_some(name))
    .collect();
    let mut gates = Gates {
        frame_time_p99_ms,
        frame_cpu_p99_ms,
        holes,
        publishes_fewest_in_a_run,
        publishes_fewest_in_a_path,
        scene_mib: Some(scene_mib),
        store_bricks: Some(store_bricks),
        process_ram_mib: Some(process_ram_mib),
        process_ram_target_mib: Some(process_ram_target_mib),
        camera_soft_miss_frames,
        scene_soft_miss_frames,
        scene_lag_d0_max,
        spawn_ring_s,
        time_to_control_s,
        settle_s: Some(settle_s),
        gi_mean_ms,
        gi_p99_ms,
        gi_paths_timed,
        over,
        not_measured: Vec::new(),
    };
    if runs.iter().any(|r| r.quick.is_some()) {
        gates.leave_out_what_a_quick_run_cannot_judge();
    }
    gates
}

/// Why the mode stopped before its last run was done.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Failure {
    /// The run (from 1) that was going.
    pub run: u32,
    /// What it was doing: building the world, a path, a catch-up between paths, the sizing, the
    /// Edit.
    pub step: String,
    pub message: String,
}

/// The report of the real-time mode. Everything in it is made by that mode and is not
/// deterministic.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RealTimeReport {
    /// `real-time`, as opposed to the stepped mode that `streaming` is.
    pub mode: &'static str,
    /// Only in a quick run (#708), and then true: the paths ran with the set part-loaded, and
    /// [`Gates::not_measured`] says what that cannot judge.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub quick: bool,
    pub deterministic: bool,
    pub planet: String,
    pub d0: f64,
    /// The runs that finished.
    pub runs: Vec<RunReport>,
    /// Every number of a run (the same shape as one of `runs`), at its least and its most over the
    /// runs. A boolean is the least (all) and the most (any) of the runs'; what is not a number
    /// or a boolean is kept if the runs agree, and null if they do not. Null when no run finished.
    pub min: Value,
    pub max: Value,
    pub gates: Gates,
    /// Set when a run did not finish: the runs above are those that did (and the gates are held to
    /// those only), and the exit status is 1.
    pub error: Option<Failure>,
    /// Which way rays found the Planet in the runs (`--rt-backend`, #236), and what their
    /// acceleration structures did; null for a report that was not made by [`run`].
    pub rt: Option<RtRealTime>,
    /// `--gen-extra-us` (#242): the artificial CPU cost of each generated brick that the runs were
    /// asked for, in µs; 0 with no hook. The hook charges every brick the generator is asked for,
    /// at every level, as `planet_gen::cost` says.
    pub gen_extra_us_asked: u32,
    /// What a charge really took, in µs, wall clock, over every charge of the runs that finished:
    /// a little over `gen_extra_us_asked` when the machine is busy (a worker preempted in the
    /// middle of a charge). 0 when 0 was asked; null with no hook.
    pub gen_extra_us_measured: Option<f64>,
    /// How many bricks the hook was asked to charge, over the runs: every brick generated, the spawn
    /// ring's and the Guard's included (not deterministic: the loader generates what the machine's
    /// clock lets it). Null with no hook.
    pub gen_extra_bricks: Option<u64>,
    /// `--peak-m` and `--trench-m` (#242): the ground the runs were on.
    pub relief: ReliefReport,
    /// The machine the runs were on and what it was held to (#264). In the report's `machine.profile`
    /// and not repeated here; it is what holds the full-size runs to the default LOD bias.
    #[serde(skip)]
    pub profile: ProfileReport,
}

/// What the machine had, what the run was held to, and the bias it started at (#264). Without
/// this a report cannot say whether the gates were passed at the bias they are budgeted for: a
/// machine with under 9 GiB free starts coarser (`bias_for`), which makes the gates easier.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProfileReport {
    /// The profile the run used: threads, free memory (MiB), video memory (MiB, null if not
    /// known; no budget reads it yet) and whether ray queries were allowed.
    pub threads: usize,
    pub memory_mib: u64,
    pub video_memory_mib: Option<u64>,
    pub ray_queries: bool,
    /// What the machine had before a flag or the environment held the profile down.
    pub found_threads: usize,
    pub found_memory_mib: u64,
    /// Whether the profile is different from the machine (`--profile low-end` and the rest, and
    /// `--no-ray-queries` and `--video-memory-mib`), and whether it has fewer threads or less memory
    /// than the machine has (`lowered`: only that makes the gates not apply).
    pub constrained: bool,
    pub lowered: bool,
    /// What pinning the process to the profile's processors did, as a sentence; and the processors
    /// (empty when it was not pinned).
    pub pinning: String,
    pub pinned_cpus: Vec<usize>,
    /// The LOD bias that the client starts at on this machine (`bias_for` the profile's memory) and
    /// the default's. **The gates are the default's: a default-profile run of the full-size mode
    /// that starts coarser has `starting_bias` in `gates.over`.** A finer start (a strong machine,
    /// #534) draws more than the gates are budgeted for, and is not over by name.
    pub starting_bias: f64,
    pub default_bias: f64,
    /// The depth, in levels, that ADR 0009's speed ramp ends at on this profile (#312): 3 on the
    /// 4090 (16 threads and over), the low end's on 4 threads. It is what the flights were drawn at
    /// at 50 m/s, so a report says which curve it measured.
    pub speed_ramp_depth: f64,
}

impl ProfileReport {
    /// This process's machine, profile and starting bias.
    pub fn now() -> ProfileReport {
        let (profile, found) = (machine::profile(), machine::found());
        let pinning = machine::pinning();
        ProfileReport {
            threads: profile.threads,
            memory_mib: profile.memory >> 20,
            video_memory_mib: profile.video_memory.map(|v| v >> 20),
            ray_queries: profile.ray_queries,
            found_threads: found.threads,
            found_memory_mib: found.memory >> 20,
            constrained: machine::constrained(),
            lowered: machine::lowered(),
            pinning: pinning.describe(),
            pinned_cpus: match pinning {
                machine::Pinning::Pinned(cpus) => cpus,
                _ => Vec::new(),
            },
            starting_bias: f64::from(crate::default_bias()),
            default_bias: f64::from(crate::DEFAULT_BIAS),
            speed_ramp_depth: render::lod::most_depth(),
        }
    }

    /// Whether the gates of a full-size run on this machine are not at the bias they are budgeted
    /// for: the run is not on a smaller machine on purpose (fewer threads or less memory than the
    /// machine has, which is for finding out what the low end does, and says so) and the free memory
    /// makes the client start coarser. `--no-ray-queries` or a video memory limit alone leave the
    /// machine as it is and do not exempt a run.
    pub fn bias_is_not_the_gates(&self) -> bool {
        !self.lowered && self.starting_bias > self.default_bias
    }
}

/// The ray backend of the real-time mode's runs (#236): the report's `rt` block, for the mode.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RtRealTime {
    /// What `--rt-backend` asked for the runs: `compute`, `hw`, `hw-nearest`.
    pub requested: String,
    /// What ran: `hw` only if asked for and the adapter has ray queries; else `compute`.
    pub active: String,
    /// Why not what was asked for, if it did not run.
    pub fallback: Option<String>,
    /// Each run's updates of the hardware backend's acceleration structures, over the whole run
    /// (the cold start, the paths, the catching up between them and the Edit): `updates` the ones
    /// that built something, `pending_max` the most groups that waited for a later frame's budget,
    /// `prepare_ms` and `build_ms` what the frame thread spent (`build_ms` is recording and
    /// submitting: nothing waits for the GPU). Null for a run on `compute`.
    pub accel: Vec<Option<AccelSummary>>,
    /// What `--hw-group-regions` said (`4` if nothing did): see [`super::rt::RtReport`].
    pub hw_group_regions: String,
}

impl RealTimeReport {
    pub fn new(planet: String, d0: f64, runs: Vec<RunReport>, budgets: &StreamingBudgets) -> Self {
        let values: Vec<Value> = runs
            .iter()
            .map(|r| serde_json::to_value(r).expect("a run serializes"))
            .collect();
        let (min, max) = if values.is_empty() {
            (Value::Null, Value::Null)
        } else {
            envelope(&values.iter().collect::<Vec<_>>())
        };
        Self {
            mode: "real-time",
            quick: runs.iter().any(|r| r.quick.is_some()),
            deterministic: false,
            planet,
            d0,
            gates: gates(&runs, budgets, machine::profile().is_low_end()),
            runs,
            min,
            max,
            error: None,
            rt: None,
            gen_extra_us_asked: 0,
            gen_extra_us_measured: None,
            gen_extra_bricks: None,
            relief: GenHooks::default().report(crate::tool_planet().radius),
            profile: ProfileReport::now(),
        }
    }

    /// This report, with the ray backend the runs were on.
    pub fn with_rt(mut self, rt: RtRealTime) -> Self {
        self.rt = Some(rt);
        self
    }

    /// The report of a mode that stopped on `failure`.
    pub fn failed(mut self, failure: Failure) -> Self {
        self.error = Some(failure);
        self
    }
}

/// The members that have no least and most over the runs, and are in the runs only: a list of the
/// places of frames (`over_limit_at`) is a different list in each run, and the i-th place of one
/// run is not comparable with the i-th of another.
const NOT_IN_THE_ENVELOPE: &[&str] = &["over_limit_at"];

/// Each number of `values`, which are of one shape, at its least and its most. Objects and arrays
/// of one length are done member by member. A boolean is least when every run's is true and most
/// when any is (false below true), so a flag that says "over" says it for the worst run. Anything
/// else is kept if the runs agree and is null if they do not, so that nothing reads as one run's.
fn envelope(values: &[&Value]) -> (Value, Value) {
    let first = values[0];
    match first {
        Value::Object(fields) if values.iter().all(|v| v.is_object()) => {
            let (mut least, mut most) = (serde_json::Map::new(), serde_json::Map::new());
            for name in fields.keys() {
                if NOT_IN_THE_ENVELOPE.contains(&name.as_str()) {
                    continue;
                }
                let members: Option<Vec<&Value>> = values.iter().map(|v| v.get(name)).collect();
                let (low, high) = members.map_or((Value::Null, Value::Null), |m| envelope(&m));
                least.insert(name.clone(), low);
                most.insert(name.clone(), high);
            }
            (Value::Object(least), Value::Object(most))
        }
        Value::Array(items)
            if values
                .iter()
                .all(|v| v.as_array().is_some_and(|a| a.len() == items.len())) =>
        {
            let (mut least, mut most) = (Vec::new(), Vec::new());
            for i in 0..items.len() {
                let members: Vec<&Value> = values.iter().map(|v| &v[i]).collect();
                let (low, high) = envelope(&members);
                least.push(low);
                most.push(high);
            }
            (Value::Array(least), Value::Array(most))
        }
        Value::Number(_) if values.iter().all(|v| v.is_number()) => {
            let by_value = |a: &&&Value, b: &&&Value| {
                a.as_f64()
                    .unwrap_or(f64::NAN)
                    .total_cmp(&b.as_f64().unwrap_or(f64::NAN))
            };
            let low = values.iter().min_by(by_value).expect("there is a value");
            let high = values.iter().max_by(by_value).expect("there is a value");
            ((**low).clone(), (**high).clone())
        }
        Value::Bool(_) if values.iter().all(|v| v.is_boolean()) => {
            let flags = || values.iter().filter_map(|v| v.as_bool());
            (
                Value::Bool(flags().all(|f| f)),
                Value::Bool(flags().any(|f| f)),
            )
        }
        _ if values.iter().all(|v| *v == first) => (first.clone(), first.clone()),
        _ => (Value::Null, Value::Null),
    }
}

/// The exit status of the mode: 1 if it stopped on an error (whatever `no_fail` says),
/// [`EXIT_OVER_BUDGET`] if a gate is over, unless `no_fail`.
pub fn exit_code(report: &RealTimeReport, no_fail: bool) -> u8 {
    if report.error.is_some() {
        1
    } else if report.gates.over.is_empty() || no_fail {
        0
    } else {
        EXIT_OVER_BUDGET
    }
}

/// A world right after the spawn: the Guard held and the rest waiting for the loader, with real
/// workers and a real scene thread, and what is known of it.
pub(crate) struct Built {
    pub(crate) world: World,
    /// The server's end of the world's link: held so that it stays connected, and never read.
    _server: ServerEnd,
    pub(crate) setup: Setup,
    /// The generator's artificial cost of a brick, if the run has one (`--gen-extra-us`, #242): the
    /// run reads what it charged from it at the end.
    extra: Option<Arc<ExtraCost>>,
    /// The GPU maker of ground and its Planet, not yet started ([`Built::start_maker`], #562).
    gpu_regions: Option<(Planet, Maker)>,
    /// The maker once started: the run's frames are told to it.
    pub(crate) maker: Option<Maker>,
}

impl Built {
    /// Starts the GPU maker of ground on `gpu`'s adapter, as the window does at "planet ready"
    /// (#562): the device first, the fill after it on a thread of its own, so that the processor
    /// makes the ground until it is there. Nothing where the processor makes the ground.
    pub(crate) fn start_maker(&mut self, gpu: &Offscreen) {
        if let Some((planet, maker)) = self.gpu_regions.take() {
            let device = gpu.side_device_maker()();
            maker.start_in_background(move || device, planet);
            self.maker = Some(maker);
        }
    }
}

/// What a run needs to know of the world it is on.
pub(crate) struct Setup {
    pub(crate) spawn: Camera,
    pub(crate) d0: f64,
    start: Start,
    /// What the store may hold before eviction starts.
    store_limit: usize,
    /// Sea level's distance from the centre, in Voxels: the horizon cap's sphere.
    sea: f64,
    constants: Constants,
    world_map_s: Option<f64>,
    load: Duration,
    /// The spawn ring and the Guard's visible part, in `load` ([`ColdStart::spawn_ring_s`]); 0 for
    /// the test Planet's. And the Guard's cells: in all, and made before the window opened.
    ring: Duration,
    guard: Duration,
    guard_cells: (usize, usize),
    /// The world map of the run, with its relief, for the report of its ground.
    pub(crate) map: Arc<WorldMap>,
}

impl Setup {
    /// How long `load` took: the client has control when it returns.
    pub(crate) fn load(&self) -> Duration {
        self.load
    }
}

/// The Planet of the client, at full size: made as `main.rs` makes it.
pub(crate) fn build_full(hooks: &GenHooks) -> Result<Built, Box<dyn Error>> {
    build_full_at(hooks, Planet::spawn)
}

/// [`build_full`] with the player on the ground that `at` picks of the Planet.
fn build_full_at(hooks: &GenHooks, at: fn(&Planet) -> [f64; 3]) -> Result<Built, Box<dyn Error>> {
    eprintln!("real time: making the world map (read from the cache if it is there)...");
    let (map, world_map) = crate::world_map();
    let map = hooks.relief(map);
    eprintln!("real time: loading the Planet...");
    let extra = hooks.extra();
    let began = Instant::now();
    let loaded = crate::load(
        map,
        crate::SPAWN_REACH,
        extra.clone(),
        crate::bench_tier(),
        at,
    )
    .map_err(|_| "the ground around the spawn does not fit the scene's buffers")?;
    let load = began.elapsed();
    let start = Start::of(&loaded.store);
    let d0 = loaded.scene.bands().ok_or("the scene has no bands")?.d0();
    let store_limit = loaded
        .store
        .budget()
        .ok_or("the client's store has no budget")?
        .limit();
    let (client, server) = loopback();
    let world =
        World::new(loaded.scene, Predictor::new(loaded.store), client).with_loader(loaded.loader);
    Ok(Built {
        world,
        gpu_regions: loaded.gpu_regions,
        maker: None,
        _server: server,
        extra,
        setup: Setup {
            spawn: loaded.camera,
            d0,
            start,
            store_limit,
            sea: loaded.sea,
            // Level 0 beyond the spawn ring is in what is measured here, so none of it is taken
            // out.
            constants: Constants {
                streamed_level_0_beyond_the_ring_per_d0_squared: 0.0,
                ..Constants::of_the_client()
            },
            world_map_s: Some(world_map.as_secs_f64()),
            load,
            ring: loaded.ring_took,
            guard: loaded.guard_took,
            guard_cells: (
                loaded.guard_cells.0 + loaded.guard_cells.1,
                loaded.guard_cells.0,
            ),
            map: loaded.map,
        },
    })
}

/// The test Planet, with threads: what `--short` runs, as a smoke test of the mode.
pub(crate) fn build_test(hooks: &GenHooks) -> Result<Built, Box<dyn Error>> {
    let began = Instant::now();
    let extra = hooks.extra();
    let planet = test_planet_with(hooks.asked_relief(), extra.clone());
    build_on(planet, extra, began, false)
}

/// The test Planet as it is right after the spawn, made once for a test that runs several stepped
/// worlds (#714): each [`Self::build_stepped`] is [`build_test`] on a copy of its own, with the
/// loader and the scene thread stepped (no threads, no sleeps, a clock that only the caller moves:
/// see [`World::with_stepped_loader`]). The copies share the store's source, which remembers
/// nothing but its own pure answers.
#[cfg(test)]
pub(crate) struct UntouchedTestPlanet(TestPlanet);

#[cfg(test)]
impl UntouchedTestPlanet {
    pub(crate) fn new() -> Self {
        Self(test_planet_with(None, None))
    }

    pub(crate) fn build_stepped(&self) -> Result<Built, Box<dyn Error>> {
        let began = Instant::now();
        let planet = &self.0;
        let copy = TestPlanet {
            store: planet.store.clone(),
            scene: planet.scene.clone(),
            spawn: planet.spawn,
            bands: planet.bands,
            start: planet.start,
            sea: planet.sea,
            map: planet.map.clone(),
        };
        build_on(copy, None, began, true)
    }

    /// A hash of the bricks of every level and of the scene that a copy is made from, for a test
    /// to see that no run changed them.
    pub(crate) fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let TestPlanet { store, scene, .. } = &self.0;
        let mut hasher = std::hash::DefaultHasher::new();
        for level in (0..store.level_count()).filter_map(|level| store.level(level)) {
            (level.len(), level.content_hash()).hash(&mut hasher);
        }
        store.streamed_len().hash(&mut hasher);
        (
            &scene.table,
            &scene.regions,
            &scene.brick_refs,
            &scene.bricks,
        )
            .hash(&mut hasher);
        hasher.finish()
    }
}

/// The world of the client on `planet`, whose building `began` then.
fn build_on(
    planet: TestPlanet,
    extra: Option<Arc<ExtraCost>>,
    began: Instant,
    stepped: bool,
) -> Result<Built, Box<dyn Error>> {
    let TestPlanet {
        mut store,
        scene,
        spawn,
        bands,
        start,
        sea,
        map,
    } = planet;
    // The budget of the client's constants, for this `d0`, over the spawn ring that is held as well
    // (it is not scaled with `d0`).
    let budget = Budget {
        bricks: (crate::STREAMED_PER_D0_SQUARED * bands.d0() * bands.d0()) as usize
            + start.streamed,
        overflow: crate::BUDGET_OVERFLOW,
    };
    store.set_budget(budget);
    let source = store
        .source()
        .ok_or("the test Planet's store has a source")?;
    let (client, server) = loopback();
    let world = World::new(scene, Predictor::new(store), client);
    let world = if stepped {
        world.with_stepped_loader(Loader::stepped(source, spawn.position, bands))
    } else {
        let loader = Loader::new(
            source,
            spawn.position,
            bands,
            workers_for(machine::threads()),
        );
        world.with_loader(loader)
    };
    Ok(Built {
        world,
        gpu_regions: None,
        maker: None,
        _server: server,
        extra,
        setup: Setup {
            spawn,
            d0: bands.d0(),
            start,
            store_limit: budget.limit(),
            sea,
            constants: Constants::of_the_test_planet(),
            world_map_s: None,
            load: began.elapsed(),
            ring: Duration::ZERO,
            guard: Duration::ZERO,
            guard_cells: (0, 0),
            map,
        },
    })
}

/// The largest of the `lags` (Voxels) and the 99th percentile, nearest rank; 0 for none.
fn lag_spread(lags: &[f64]) -> (f64, f64) {
    let mut sorted = lags.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = (sorted.len() * 99).div_ceil(100);
    (
        sorted.last().copied().unwrap_or(0.0),
        rank.checked_sub(1).map_or(0.0, |at| sorted[at]),
    )
}

/// The frame thread's peak while a buffer grew: `peak`, or if `grown` bytes of old buffers were
/// copied in this frame, the larger of it and what the copy reserves now (`reserved`) plus them.
/// A frame with no growth is not a peak of one: 0 stays 0.
fn host_growth_peak(peak: u64, reserved: u64, grown: u64) -> u64 {
    if grown > 0 {
        peak.max(reserved + grown)
    } else {
        peak
    }
}

/// What one frame cost, and the soft misses it reported.
struct Frame {
    /// When the frame started.
    began: Instant,
    time_ms: f64,
    cpu_ms: f64,
    /// The parts of the frame; its `index` and `at_ms` are set by the path that takes it in.
    parts: SlowFrame,
    /// The GPU's time of each of the frame's passes, by name.
    pass_ms: Vec<(String, f64)>,
    soft_misses: usize,
    /// The level of the ground below the frame's camera if it is drawn coarser than the bands ask
    /// ([`PathReport::camera_soft_miss_frames`]), the level that is drawn whole.
    camera_miss_level: Option<usize>,
    /// Whether the drawn scene's lag was over what level 0 reaches (see
    /// [`PathReport::lag_over_floor_frames`]); false when nothing is scored.
    lag_over_floor: bool,
    /// The hardware backend's cost in the frame, by part (None on the compute backend).
    hw: Option<HwFrame>,
    /// Whether the frame's update was the scene made again for a depth that was given back
    /// ([`Rebuild::Release`]).
    release_rebuild: bool,
    /// Whether the scene the frame draws is at the frame's camera ([`Settle`]).
    at_camera: bool,
    /// The words of the scene in use at the end of the frame, in bytes.
    scene_used_bytes: u64,
    /// Whether the scene thread held work back in this frame for the upload budget.
    throttled: bool,
    /// The bricks the loader had been asked for and not yet taken in, as of the frame's look at the
    /// scene (the loader's queue and what its workers have, see [`PathReport::loader_queue_max`]).
    loader_queue: usize,
    /// The jobs that the loader's workers had taken and the scene thread had not taken in, as of
    /// the frame's look at the scene ([`PathReport::loader_ahead_max`]).
    loader_ahead: usize,
    /// The bricks the scene thread had taken in, and its time by part, as of the look (for a
    /// flight's [`SecondReport`]s).
    arrived: u64,
    spent: Spent,
    /// The drawn scene's lag behind the camera in Voxels (see [`PathReport::scene_lag_voxels_max`]).
    lag: f64,
    /// Whether the look at the scene in this frame has the newest Edit in it (from this frame or an
    /// earlier one), and when it was done.
    edit_taken: bool,
    taken_at: Instant,
}

/// What a path has seen so far.
struct Capture {
    name: &'static str,
    began: Instant,
    /// How long the path went on for, set when its frames are done.
    seconds: Option<f64>,
    spent: Spent,
    publishes: u64,
    hole_publishes: u64,
    holes: u64,
    /// The bricks the generator had been asked for and the arrivals the scene thread had taken in
    /// when the path began.
    generated: u64,
    arrived: u64,
    /// The loader's workers' time (generating, held back, in microseconds) and the scene thread's
    /// calls to take in, when the path began.
    busy: (u64, u64),
    streams: (u64, u64),
    /// The loader's queue at each frame: the most and the sum, for the mean.
    queue_max: usize,
    queue_sum: u64,
    /// The jobs ahead of the scene thread at each frame: the most, the sum, and the frames at
    /// `MAX_AHEAD`.
    ahead_max: usize,
    ahead_sum: u64,
    ahead_full_frames: usize,
    /// What the loader's jobs had waited when the path began ([`PathReport::loader_latency`]).
    latency: crate::loader::Latency,
    /// A flight's seconds, summed ([`PathReport::by_second`]).
    seconds_sum: Vec<SecondSum>,
    /// The most the scene's buffers in use were, in bytes.
    /// The scene thread's follow rounds and budget cuts when the path began.
    follow: (u64, u64, u64),
    /// Frames with a camera soft miss, by second of the path.
    miss_seconds: Vec<u32>,
    /// What the scene thread had spent when the path's frames were done.
    frames_done: Option<Spent>,
    /// The scene thread's longest round in the path's frames, taken when they were done.
    longest: Longest,
    /// The most bytes of the scene in use at the end of one of the path's frames.
    scene_used_peak_bytes: u64,
    frame_ms: Vec<f64>,
    cpu_ms: Vec<f64>,
    /// The parts of every frame, and the GPU's time of every pass.
    recentre_ms: Vec<f64>,
    update_all_ms: Vec<f64>,
    /// Each frame's update and its hardware parts, for a path on the hardware backend.
    hardware: Vec<(f64, HwFrame)>,
    encode_ms: Vec<f64>,
    submit_ms: Vec<f64>,
    wait_ms: Vec<f64>,
    gpu_total_ms: Vec<f64>,
    wait_not_passes_ms: Vec<f64>,
    pass_series: std::collections::BTreeMap<String, Vec<f64>>,
    /// The start of each frame, to work the cycles out from, and the overshoot of the sleeps.
    started: Vec<Instant>,
    /// The cycle from the start of each frame to the next's, less what the harness did between
    /// them (the look at a stop).
    cycles: Vec<f64>,
    sleep_over_ms: Vec<f64>,
    soft_misses: Series,
    camera_soft_miss_frames: usize,
    camera_soft_miss_lag_side: usize,
    /// Frames with a camera miss by the level drawn whole (see [`PathReport::camera_soft_miss_by_level`]).
    miss_levels: Vec<u32>,
    lag_over_floor_frames: usize,
    release_frame_ms: f64,
    release_update_ms: f64,
    /// The update of each frame that had one: its time, bytes and copies.
    update_ms: Vec<f64>,
    update_bytes: Vec<u64>,
    update_writes: Vec<u64>,
    /// Frames cut by the budget, the run of them that is going on (when it began, and how many),
    /// and the longest so far.
    cut_frames: usize,
    backlog: Option<(Instant, usize)>,
    longest_backlog: (usize, f64),
    /// Frames over the limit, and the slowest few.
    limit_ms: f64,
    over_limit: usize,
    over_by_update: UpdateKinds,
    over_budget: OverBudget,
    growth_frames: usize,
    grown_bytes: u64,
    lengthen_ms_max: f64,
    grow_ms_max: f64,
    worst: Worst,
    /// The frames with the longest turn.
    longest_turns: Worst,
    /// The frames over the limit, by place, as far as the report keeps them.
    over_limit_at: Vec<usize>,
    /// The updates with the most bytes.
    largest: Worst,
    /// The lag of the drawn scene behind the camera at each frame, in Voxels.
    lags: Vec<f64>,
    /// [`PathReport::held_to_guard_frames`]: set by the path, in a quick run.
    held_to_guard_frames: Option<usize>,
}

impl Capture {
    fn start(name: &'static str, world: &World, limit_ms: f64) -> Self {
        let work = world.stats().work;
        // What an earlier round left is not this path's.
        world.take_longest();
        Self {
            name,
            held_to_guard_frames: None,
            began: Instant::now(),
            seconds: None,
            frames_done: None,
            longest: Longest::default(),
            scene_used_peak_bytes: 0,
            limit_ms,
            over_limit: 0,
            over_by_update: UpdateKinds::default(),
            over_budget: OverBudget::default(),
            growth_frames: 0,
            grown_bytes: 0,
            lengthen_ms_max: 0.0,
            grow_ms_max: 0.0,
            worst: Worst::new(),
            longest_turns: Worst::by(|f| f.before_ms + f.cycle_ms),
            over_limit_at: Vec::new(),
            largest: Worst::by(|f| f.upload_bytes as f64),
            lags: Vec::new(),
            spent: world.scene_thread_time(),
            publishes: work.publishes,
            hole_publishes: work.hole_publishes,
            holes: work.holes_at_publish,
            generated: world.stats().loader.generated,
            arrived: work.arrived_bricks,
            busy: (
                world.stats().loader.generating_us,
                world.stats().loader.held_back_us,
            ),
            streams: (work.stream_calls, work.stream_slices_used),
            queue_max: 0,
            queue_sum: 0,
            ahead_max: 0,
            ahead_sum: 0,
            ahead_full_frames: 0,
            latency: world.stats().loader.latency,
            seconds_sum: Vec::new(),
            follow: (work.follow_steps, work.budget_cuts, work.release_rebuilds),
            miss_seconds: Vec::new(),
            frame_ms: Vec::new(),
            recentre_ms: Vec::new(),
            update_all_ms: Vec::new(),
            hardware: Vec::new(),
            encode_ms: Vec::new(),
            submit_ms: Vec::new(),
            wait_ms: Vec::new(),
            gpu_total_ms: Vec::new(),
            wait_not_passes_ms: Vec::new(),
            pass_series: Default::default(),
            cpu_ms: Vec::new(),
            started: Vec::new(),
            cycles: Vec::new(),
            sleep_over_ms: Vec::new(),
            soft_misses: Series::default(),
            camera_soft_miss_frames: 0,
            camera_soft_miss_lag_side: 0,
            miss_levels: Vec::new(),
            lag_over_floor_frames: 0,
            release_frame_ms: 0.0,
            release_update_ms: 0.0,
            update_ms: Vec::new(),
            update_bytes: Vec::new(),
            update_writes: Vec::new(),
            cut_frames: 0,
            backlog: None,
            longest_backlog: (0, 0.0),
        }
    }

    fn add(&mut self, frame: &Frame) {
        self.scene_used_peak_bytes = self.scene_used_peak_bytes.max(frame.scene_used_bytes);
        if frame.time_ms > self.limit_ms {
            if self.over_limit_at.len() < OVER_LIMIT_INDEXES {
                self.over_limit_at.push(self.frame_ms.len());
            }
            self.over_limit += 1;
            self.over_by_update.add(frame.parts.update);
        }
        self.lags.push(frame.lag);
        self.queue_max = self.queue_max.max(frame.loader_queue);
        self.queue_sum += frame.loader_queue as u64;
        self.ahead_max = self.ahead_max.max(frame.loader_ahead);
        self.ahead_sum += frame.loader_ahead as u64;
        self.ahead_full_frames += usize::from(frame.loader_ahead >= crate::loader::MAX_AHEAD);
        if FLIGHTS.contains(&self.name) {
            self.add_to_second(frame);
        }
        self.over_budget.add(frame.parts.over_budget);
        if frame.parts.grown_bytes > 0 {
            self.growth_frames += 1;
            self.grown_bytes += frame.parts.grown_bytes;
        }
        self.lengthen_ms_max = self.lengthen_ms_max.max(frame.parts.lengthen_ms);
        self.grow_ms_max = self.grow_ms_max.max(frame.parts.grow_ms);
        let slow = SlowFrame {
            index: self.frame_ms.len(),
            at_ms: frame
                .began
                .saturating_duration_since(self.began)
                .as_secs_f64()
                * 1e3,
            ..frame.parts
        };
        self.worst.offer(slow);
        self.longest_turns.offer(slow);
        if frame.parts.update != "none" {
            self.largest.offer(slow);
        }
        self.frame_ms.push(frame.time_ms);
        self.cpu_ms.push(frame.cpu_ms);
        self.recentre_ms.push(frame.parts.recentre_ms);
        self.update_all_ms.push(frame.parts.update_ms);
        if let Some(hw) = frame.hw {
            let hw = HwFrame {
                wait_not_passes: frame.parts.wait_not_passes_ms.unwrap_or(0.0),
                ..hw
            };
            self.hardware.push((frame.parts.update_ms, hw));
        }
        self.encode_ms.push(frame.parts.encode_ms);
        self.submit_ms.push(frame.parts.submit_ms);
        self.wait_ms.push(frame.parts.wait_ms);
        self.gpu_total_ms.extend(frame.parts.gpu_total_ms);
        self.wait_not_passes_ms
            .extend(frame.parts.wait_not_passes_ms);
        for (name, ms) in &frame.pass_ms {
            self.pass_series.entry(name.clone()).or_default().push(*ms);
        }
        if let Some(before) = self.started.last() {
            // The harness's own look between frames is not the frame's pacing.
            let turn = frame.began.duration_since(*before).as_secs_f64() * 1e3;
            self.cycles.push((turn - frame.parts.harness_ms).max(0.0));
        }
        self.started.push(frame.began);
        if frame.parts.sleep_asked_ms > 0.0 {
            self.sleep_over_ms.push(frame.parts.sleep_over_ms);
        }
        self.soft_misses.add(frame.soft_misses as u64);
        self.camera_soft_miss_frames += usize::from(frame.camera_miss_level.is_some());
        self.camera_soft_miss_lag_side +=
            usize::from(frame.camera_miss_level.is_some() && frame.lag_over_floor);
        self.lag_over_floor_frames += usize::from(frame.lag_over_floor);
        if let Some(level) = frame.camera_miss_level {
            if self.miss_levels.len() <= level {
                self.miss_levels.resize(level + 1, 0);
            }
            self.miss_levels[level] += 1;
        }
        if frame.release_rebuild {
            self.release_frame_ms = self.release_frame_ms.max(frame.time_ms);
            self.release_update_ms = self.release_update_ms.max(frame.parts.update_ms);
        }
        if frame.camera_miss_level.is_some() {
            let second = frame.began.saturating_duration_since(self.began).as_secs() as usize;
            if self.miss_seconds.len() <= second {
                self.miss_seconds.resize(second + 1, 0);
            }
            self.miss_seconds[second] += 1;
        }
        if frame.parts.update != "none" {
            self.update_ms.push(frame.parts.update_ms);
            self.update_bytes.push(frame.parts.upload_bytes);
            self.update_writes.push(u64::from(frame.parts.writes));
        }
        if frame.throttled {
            self.cut_frames += 1;
            let (began, frames) = self.backlog.get_or_insert((frame.began, 0));
            *frames += 1;
            let ms = frame.began.duration_since(*began).as_secs_f64() * 1e3 + frame.time_ms;
            if *frames > self.longest_backlog.0 {
                self.longest_backlog = (*frames, ms);
            }
        } else {
            self.backlog = None;
        }
    }

    /// Sums `frame` into the second it began in ([`PathReport::by_second`]).
    fn add_to_second(&mut self, frame: &Frame) {
        let second = frame.began.saturating_duration_since(self.began).as_secs() as usize;
        if self.seconds_sum.len() <= second {
            // A second that no frame began in carries what the one before it had counted.
            let carried = self.seconds_sum.last().map(|s| (s.arrived, s.spent));
            let (arrived, spent) = carried.unwrap_or((self.arrived, self.spent));
            self.seconds_sum.resize(
                second + 1,
                SecondSum {
                    arrived,
                    spent,
                    ..SecondSum::default()
                },
            );
        }
        let sum = &mut self.seconds_sum[second];
        sum.frames += 1;
        sum.misses += u32::from(frame.camera_miss_level.is_some());
        sum.queue_sum += frame.loader_queue as u64;
        sum.queue_max = sum.queue_max.max(frame.loader_queue);
        sum.ahead_sum += frame.loader_ahead as u64;
        sum.lag_max = sum.lag_max.max(frame.lag);
        sum.arrived = frame.arrived;
        sum.spent = frame.spent;
    }

    /// [`PathReport::by_second`]: each second's sums as a report, the work of a second being what
    /// was counted by its last frame less what was by the one before's.
    fn by_second(&self, d0: Option<f64>) -> Vec<SecondReport> {
        let ms = |now: Duration, then: Duration| now.saturating_sub(then).as_secs_f64() * 1e3;
        let mut before = (self.arrived, self.spent);
        self.seconds_sum
            .iter()
            .enumerate()
            .map(|(second, sum)| {
                let frames = f64::from(sum.frames.max(1));
                let report = SecondReport {
                    second,
                    frames: sum.frames,
                    camera_soft_misses: sum.misses,
                    loader_queue_mean: sum.queue_sum as f64 / frames,
                    loader_queue_max: sum.queue_max,
                    loader_ahead_mean: sum.ahead_sum as f64 / frames,
                    arrived_bricks: sum.arrived.saturating_sub(before.0),
                    scene_follow_ms: ms(sum.spent.follow, before.1.follow),
                    scene_pack_ms: ms(sum.spent.pack, before.1.pack),
                    scene_reband_ms: ms(sum.spent.reband, before.1.reband),
                    lag_d0_max: d0.map_or(0.0, |d0| sum.lag_max / d0),
                };
                before = (sum.arrived, sum.spent);
                report
            })
            .collect()
    }

    /// The path's frames are done: what the scene thread has spent so far is the frames'.
    fn frames_done(&mut self, world: &World) {
        self.seconds = Some(self.began.elapsed().as_secs_f64());
        self.frames_done = Some(world.scene_thread_time());
        self.longest = world.take_longest();
    }

    fn finish(
        self,
        world: &World,
        settle: Option<Settle>,
        still_cuts: Option<StillCutsReport>,
    ) -> PathReport {
        let work = world.stats().work;
        let now = world.scene_thread_time();
        let frames_end = self.frames_done.unwrap_or(now);
        let frames = self.frame_ms.len();
        let per_frame = |count: u64| count as f64 / frames.max(1) as f64;
        let publishes = work.publishes - self.publishes;
        let hole_publishes = work.hole_publishes - self.hole_publishes;
        let holes = work.holes_at_publish - self.holes;
        let holes_per_publish = if publishes > 0 {
            holes as f64 / publishes as f64
        } else {
            0.0
        };
        let d0 = world.stats().bands.map(|bands| bands.d0());
        let (lag_max, lag_p99) = lag_spread(&self.lags);
        let by_second = self.by_second(d0);
        PathReport {
            name: self.name,
            frames,
            seconds: self
                .seconds
                .unwrap_or_else(|| self.began.elapsed().as_secs_f64()),
            frame_time: Spread::of(&self.frame_ms),
            frame_cpu: Spread::of(&self.cpu_ms),
            frame_parts: FrameParts {
                recentre: Spread::of(&self.recentre_ms),
                update: Spread::of(&self.update_all_ms),
                encode: Spread::of(&self.encode_ms),
                submit: Spread::of(&self.submit_ms),
                wait: Spread::of(&self.wait_ms),
                gpu_total: Spread::of(&self.gpu_total_ms),
                wait_not_passes: Spread::of(&self.wait_not_passes_ms),
            },
            hardware: (!self.hardware.is_empty()).then(|| PathHardware::of(&self.hardware)),
            gpu_passes: self
                .pass_series
                .iter()
                .map(|(name, ms)| (name.clone(), Spread::of(ms)))
                .collect(),
            frame_cycle: Spread::of(&self.cycles),
            sleep_overshoot: Spread::of(&self.sleep_over_ms),
            frames_over_limit: self.over_limit,
            frames_over_limit_by_update: self.over_by_update,
            slowest: self.worst.sorted(),
            slowest_cycles: self.longest_turns.sorted(),
            over_limit_at: self.over_limit_at,
            largest_updates: self.largest.sorted(),
            scene_lag_voxels_max: lag_max,
            scene_lag_d0_max: d0.map_or(0.0, |d0| lag_max / d0),
            scene_lag_voxels_p99: lag_p99,
            scene_lag_d0_p99: d0.map_or(0.0, |d0| lag_p99 / d0),
            scene_lag_d0_mean: d0.map_or(0.0, |d0| {
                self.lags.iter().sum::<f64>() / self.lags.len().max(1) as f64 / d0
            }),
            scene_follow_steps: work.follow_steps - self.follow.0,
            scene_budget_cuts: work.budget_cuts - self.follow.1,
            scene_release_rebuilds: work.release_rebuilds - self.follow.2,
            release_frame_ms_max: self.release_frame_ms,
            release_update_ms_max: self.release_update_ms,
            camera_soft_miss_per_second: misses_by_second(
                &self.miss_seconds,
                self.started.last().copied(),
                self.began,
            ),
            camera_soft_miss_lag_side: self.camera_soft_miss_lag_side,
            camera_soft_miss_loader_side: self.camera_soft_miss_frames
                - self.camera_soft_miss_lag_side,
            camera_soft_miss_by_level: self.miss_levels,
            lag_over_floor_frames: self.lag_over_floor_frames,
            scene_used_end_mib: world.used_bytes() as f64 / MIB,
            scene_level_bricks_end: (0..render::lod::LEVELS)
                .map(|l| world.level_bricks(l))
                .collect(),
            upload: PathUpload {
                updates: self.update_ms.len(),
                time: Spread::of(&self.update_ms),
                bytes_p99: percentile_99(&self.update_bytes),
                bytes_max: self.update_bytes.iter().copied().max().unwrap_or(0),
                writes_p99: percentile_99(&self.update_writes),
                writes_max: self.update_writes.iter().copied().max().unwrap_or(0),
                cut_frames: self.cut_frames,
                longest_backlog_frames: self.longest_backlog.0,
                longest_backlog_ms: self.longest_backlog.1,
                over_budget: self.over_budget,
                growth_frames: self.growth_frames,
                grown_bytes: self.grown_bytes,
                lengthen_ms_max: self.lengthen_ms_max,
                grow_ms_max: self.grow_ms_max,
            },
            soft_misses_per_frame: per_frame(self.soft_misses.total),
            soft_misses: self.soft_misses,
            camera_soft_miss_frames: self.camera_soft_miss_frames,
            generated_bricks: world
                .stats()
                .loader
                .generated
                .saturating_sub(self.generated),
            arrived_bricks: work.arrived_bricks - self.arrived,
            loader_queue_max: self.queue_max,
            loader_queue_mean: self.queue_sum as f64 / frames.max(1) as f64,
            loader_latency: LoaderLatency::of(&world.stats().loader.latency.since(&self.latency)),
            loader_ahead_mean: self.ahead_sum as f64 / frames.max(1) as f64,
            loader_ahead_max: self.ahead_max,
            loader_frames_at_max_ahead: self.ahead_full_frames,
            by_second,
            loader_generating_s: world
                .stats()
                .loader
                .generating_us
                .saturating_sub(self.busy.0) as f64
                * 1e-6,
            loader_held_back_s: world
                .stats()
                .loader
                .held_back_us
                .saturating_sub(self.busy.1) as f64
                * 1e-6,
            stream_calls: work.stream_calls - self.streams.0,
            stream_slices_used: work.stream_slices_used - self.streams.1,
            publishes,
            hole_publishes,
            holes,
            holes_per_publish,
            scene_thread: SceneThread::between(self.spent, frames_end),
            scene_round_max_ms: self.longest.round.as_secs_f64() * 1e3,
            scene_update_max_ms: self.longest.update.as_secs_f64() * 1e3,
            cap_flips: self.longest.flips,
            cap_flip_max_ms: self.longest.flip.as_secs_f64() * 1e3,
            scene_used_peak_mib: self.scene_used_peak_bytes as f64 / (1024.0 * 1024.0),
            backlog_peak: self.longest.backlog_peak,
            absorb_updates: self.longest.absorb_updates,
            absorb_ms: self.longest.absorb.as_secs_f64() * 1e3,
            settle,
            still_cuts,
            held_to_guard_frames: self.held_to_guard_frames,
        }
    }
}

/// The paths' geometry: the Spawn, and the directions the flights go in.
struct Course {
    spawn: Camera,
    ahead: [f64; 3],
    right: [f64; 3],
    radius: f64,
}

/// The CPU time the process's threads have used, ended ones included, in seconds: from
/// `/proc/self/stat` on Linux, whose ticks are a hundredth of a second; 0 elsewhere.
fn process_cpu_s() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    // The fields after the command's name, which may hold spaces: the 12th and 13th of them are
    // the user and system ticks.
    let after = stat.rsplit_once(')').map_or("", |(_, rest)| rest);
    let ticks = after.split_whitespace().skip(11).take(2);
    ticks.filter_map(|t| t.parse::<f64>().ok()).sum::<f64>() / 100.0
}

fn norm(v: [f64; 3]) -> f64 {
    v.iter().map(|c| c * c).sum::<f64>().sqrt()
}

impl Course {
    fn of(spawn: &Camera) -> Self {
        let (ahead, right) = tangents(spawn.horizon_up);
        Self {
            spawn: *spawn,
            ahead,
            right,
            radius: norm(spawn.position),
        }
    }

    /// The ground of the paths (#309): the Spawn and, for each of [`FLIGHTS`], what it flies over,
    /// a point a metre along the flights that go anywhere (`flight` long, at
    /// [`FLIGHT_METRES_PER_SECOND`]); the take-off and the turn stay over the Spawn.
    fn ground(&self, map: &WorldMap, flight: Duration) -> GroundReport {
        let metres = (FLIGHT_METRES_PER_SECOND * flight.as_secs_f64()).floor() as usize;
        let along = |direction: [f64; 3]| -> Vec<[f64; 3]> {
            (0..=metres)
                .map(|m| self.on_sphere(direction, m as f64))
                .collect()
        };
        let over_the_spawn = || vec![self.spawn.position];
        GroundReport::of(
            map,
            self.spawn.position,
            &[
                (FLIGHTS[0], along(self.ahead)),
                (FLIGHTS[1], along(self.right)),
                (FLIGHTS[2], over_the_spawn()),
                (FLIGHTS[3], over_the_spawn()),
            ],
        )
    }

    /// The point `metres` along `direction` from the Spawn, over the sphere the Spawn is on.
    fn on_sphere(&self, direction: [f64; 3], metres: f64) -> [f64; 3] {
        let flat: [f64; 3] = std::array::from_fn(|a| {
            self.spawn.position[a] + direction[a] * metres * VOXELS_PER_METRE
        });
        flat.map(|c| c / norm(flat) * self.radius)
    }

    /// The camera `metres` along `direction` from the Spawn, over the sphere the Spawn is on, at
    /// the height of a 2 m flight and `extra` Voxels above that.
    fn along(&self, world: &World, direction: [f64; 3], metres: f64, extra: f64) -> Camera {
        let on = self.on_sphere(direction, metres);
        let at = over_the_ground(&world.store(), on);
        let length = norm(at);
        Camera {
            position: std::array::from_fn(|a| at[a] + at[a] / length * extra),
            ..self.spawn
        }
    }
}

/// The camera going ahead from the Spawn for a while after control, and then stopping (#544): the
/// near radii are timed from the stop.
#[derive(Clone, Copy, Debug)]
struct Wander {
    metres_per_second: f64,
    seconds: f64,
    /// Round a circle of this radius in metres beside the Spawn, turning all the way, and never
    /// stopping; without it straight ahead for `seconds`.
    circle: Option<f64>,
}

/// Whether the ground straight below `camera` is drawn at level 0.
fn level_0_under(scene: &Scene, camera: &Camera) -> bool {
    let (cell, origin) = camera::split(camera.position);
    let dir = camera.horizon_up.map(|c| -(c as f32));
    trace(scene, &Ray { cell, origin, dir }).is_some_and(|hit| scene.level_at(hit.voxel) == Some(0))
}

// The paths that are flown at speed, whose scene is drawn at the level the speed asks for.
pub const FLIGHTS: [&str; 4] = [
    "flight at 2 m",
    "flight at 50 m",
    "vertical take-off",
    "180 degree turn",
];

/// Whether the ground straight below `camera` is drawn coarser than `bands` ask for it: the brick
/// that one ray down hits is of a level whose band has not begun at the brick's distance (less
/// the hysteresis, which is how far in a brick is kept whole). This is a soft miss of what the
/// frame shows, the speed-scaled level and the camera's own place in it: the scene thread counts
/// against the scene's camera, which is behind the frame's when the scene lags.
///
/// The alternative, re-scoring every brick at the frame's camera, is the same count for what is
/// under the player and a pass over every node a frame; a ray is the player's view of what they
/// stand on, which is what the ticket's "no soft miss" is for. The level of the brick that is
/// drawn whole, if it is a miss (#251: which levels the misses are of).
fn soft_miss_under(
    scene: &Scene,
    camera: &Camera,
    bands: Option<render::lod::Bands>,
) -> Option<usize> {
    let bands = bands?;
    let (cell, origin) = camera::split(camera.position);
    let dir = camera.horizon_up.map(|c| -(c as f32));
    let hit = trace(scene, &Ray { cell, origin, dir })?;
    let level = scene.level_at(hit.voxel)?;
    let size = 8i64 << level;
    let distance = (0..3)
        .map(|a| {
            let low = i64::from(hit.voxel[a]).div_euclid(size) * size;
            let (c, low, high) = (camera.position[a], low as f64, (low + size) as f64);
            (low - c).max(c - high).max(0.0).powi(2)
        })
        .sum::<f64>()
        .sqrt();
    (level > 0 && distance < bands.floor(level) * (1.0 - render::lod::HYSTERESIS)).then_some(level)
}

/// Watches the scene thread's measure of the near ground ([`QUICK_NEAR_RADIUS_M`]) in a quick run.
struct NearGround {
    since: Option<Instant>,
}

impl NearGround {
    fn new() -> Self {
        Self { since: None }
    }

    /// Whether the scene has been at the camera and the near ground at its band's level for
    /// [`NEAR_HELD`], as of this frame.
    fn seen(&mut self, world: &World, at_camera: bool) -> bool {
        if at_camera && world.stats().near_pass == Some((QUICK_NEAR_RADIUS_M, true)) {
            self.since.get_or_insert_with(Instant::now).elapsed() >= NEAR_HELD
        } else {
            self.since = None;
            false
        }
    }
}

/// What the frame thread has on the world and the GPU, and the peaks over the frames.
struct Session<'a> {
    /// The GPU maker of ground, told of every frame as the window tells it, so that the fill takes
    /// the same share of the GPU here as in the game (#562); and when it was last told.
    maker: Option<(Maker, Option<Instant>)>,
    /// A walk or flight that the cold start makes before it measures the near radii (#544), and
    /// whether it ends as soon as they are all measured: a test's.
    wander: Option<Wander>,
    near_stop: Option<usize>,
    /// `--load-near --look`: which way the camera looks is told to the loader, and this is what
    /// has been seen of the ground in view (#562).
    looking: Option<Looking>,
    /// The load measure's time to the near ground within [`LOAD_NEAREST_M`] (#768), which it
    /// waits for before the radii of [`NEAR_RADII_M`].
    nearest_s: Option<f64>,
    /// The frames that took a publish of the scene thread and were over [`SLOW_TAKE`] at it, and
    /// the longest any frame was at it, in ms (#577): taking it in, and writing it to the GPU.
    slow_takes: u64,
    longest_take_ms: f64,
    /// The load measure's frames: how many, and their sums of the wait for the GPU and of the
    /// GPU time of the draw's own passes, in ms. The wait has the fill's work in it, the passes
    /// do not.
    draws: (u64, f64, f64),
    /// The seconds after control at which how coarse the ground near the camera is gets said
    /// (#544); the cold start stops after the last.
    series: Vec<f64>,
    world: World,
    gpu: &'a mut dyn Gpu,
    /// What the run was doing when it last started on something: for the error of a run that stops.
    step: String,
    /// Whether [`Frame::camera_soft_miss`] is scored: on the flights, where the scene is drawn at
    /// the speed-scaled level (a ray a frame, not worth it on a fill of 19 000 frames).
    score_camera: bool,
    /// What the scene thread had done when the measuring began.
    work_before: Done,
    scene_used_peak_bytes: u64,
    /// What the run was doing when that was reached.
    scene_used_peak_in: String,
    scene_used_peak_levels: Vec<usize>,
    scene_reserved_bytes: u64,
    /// The most the frame thread's copy of the scene reserved, with the old words of a buffer
    /// that grew in that frame added (see [`Memory::scene_host_peak_growth_mib`]).
    scene_host_peak_bytes: u64,
    resident_peak: Option<u64>,
    whole_process_peak: Option<u64>,
    whole_process_commit_peak: Option<u64>,
    resident_peak_in: String,
    whole_process_peak_in: String,
    store_peak: usize,
    frames: u64,
    /// The World map's memory, for the breakdown (set by `one_run`; zero in tests).
    map_memory: planet_gen::world_map::MapMemory,
    /// The largest upload staging the GPU held, in bytes.
    staging_peak: u64,
    /// What was resident when `resident_peak` was reached.
    breakdown: MemoryBreakdown,
    /// The frame-time limit, for counting the frames over it.
    limit_ms: f64,
    /// How long working out the camera of the next frame took (a flight reads the store).
    camera_wait: Duration,
    /// What the harness did between frames (a look), which the next frame says.
    harness_wait: Duration,
    /// When the frame before ended, its sleep done (none before the first).
    last_ended: Option<Instant>,
    /// Whether a frame sleeps out the rest of its 60th of a second (false only in the unpaced
    /// control, [`RunReport::unpaced_control`]).
    paced: bool,
    /// The quick run's wait limit ([`Script::quick`]); `None` in a full run.
    quick: Option<Duration>,
    /// The waits of a quick run so far.
    waits: Vec<BetweenWait>,
    /// When a frame first found the Guard complete, in a quick run, which keeps watching for it
    /// after the cold start.
    guard_seen: Option<Instant>,
}

/// The frames of the unpaced control.
const UNPACED_FRAMES: usize = 180;

/// What an update copies to the GPU: its kind, the bytes in all and those of a patch's words.
fn uploaded(scene: &Scene, update: Option<&SceneUpdate>) -> (&'static str, u64, u64) {
    match update {
        None => ("none", 0, 0),
        Some(update) => {
            let bytes = render::tracer::upload_bytes(scene, update);
            match update {
                SceneUpdate::Rebuilt => ("rebuild", bytes, 0),
                SceneUpdate::Rings(patch) => ("patch", bytes, patch.words() as u64 * 4),
                SceneUpdate::Patched { .. } => ("patch", bytes, bytes),
            }
        }
    }
}

impl<'a> Session<'a> {
    fn new(world: World, gpu: &'a mut dyn Gpu, limit_ms: f64) -> Self {
        let work_before = world.stats().work;
        let mut session = Self {
            world,
            gpu,
            limit_ms,
            camera_wait: Duration::ZERO,
            harness_wait: Duration::ZERO,
            last_ended: None,
            paced: true,
            quick: None,
            waits: Vec::new(),
            guard_seen: None,
            maker: None,
            step: "starting".to_string(),
            work_before,
            score_camera: false,
            wander: None,
            near_stop: None,
            looking: None,
            nearest_s: None,
            slow_takes: 0,
            longest_take_ms: 0.0,
            draws: (0, 0.0, 0.0),
            series: Vec::new(),
            scene_used_peak_bytes: 0,
            scene_used_peak_in: String::new(),
            scene_used_peak_levels: Vec::new(),
            scene_reserved_bytes: 0,
            scene_host_peak_bytes: 0,
            resident_peak: None,
            whole_process_peak: None,
            whole_process_commit_peak: None,
            resident_peak_in: String::new(),
            whole_process_peak_in: String::new(),
            store_peak: 0,
            frames: 0,
            map_memory: planet_gen::world_map::MapMemory::default(),
            staging_peak: 0,
            breakdown: MemoryBreakdown::default(),
        };
        session.look_at_resident_memory();
        session
    }

    /// One frame, paced to 60 a second: the camera is told (with its velocity measured, as the
    /// game's is, if `lead`), what the scene thread made is taken, copied to the GPU and drawn.
    fn frame(&mut self, camera: &Camera, lead: bool) -> Result<Frame, Box<dyn Error>> {
        if self.looking.is_some() {
            self.world.look(camera.forward());
        }
        let camera_wait = std::mem::take(&mut self.camera_wait);
        let harness_wait = std::mem::take(&mut self.harness_wait);
        let began = Instant::now();
        let before = self
            .last_ended
            .map_or(Duration::ZERO, |ended| began - ended);
        let edit_before = self.world.edit_taken();
        // Only the load measure prints its slow publishes, so only it reads the thread's times.
        let thread_before = self.near_stop.and_then(|_| thread_times());
        let update = if lead {
            self.world.recentre(camera.position)?
        } else {
            self.world.recentre_moving(camera.position, [0.0; 3])?
        };
        let taken_at = Instant::now();
        let edit_taken = self.world.edit_taken();
        let took_edit = edit_taken && !edit_before;
        let lengthened = self.world.take_lengthened();
        let followed = taken_at - began;
        let gpu = self
            .gpu
            .frame(camera, self.world.scene(), update.as_ref())?;
        let time = began.elapsed();
        if let Some((maker, told)) = &mut self.maker {
            let now = Instant::now();
            let frame_ms = told
                .replace(now)
                .map_or(1e3 / 60.0, |told| (now - told).as_secs_f64() * 1e3);
            maker.frame(frame_ms, gpu.passes.and_then(|p| p.total_ms), false);
        }
        if self.near_stop.is_some() {
            self.draws.0 += 1;
            self.draws.1 += gpu.wait.as_secs_f64() * 1e3;
            self.draws.2 += gpu.passes.and_then(|p| p.total_ms).unwrap_or(0.0);
        }
        if update.is_some() {
            let take = followed + gpu.write + gpu.flush + gpu.hardware;
            self.slow_takes += u64::from(take > SLOW_TAKE);
            self.longest_take_ms = self.longest_take_ms.max(take.as_secs_f64() * 1e3);
            if take > SLOW_TAKE && self.near_stop.is_some() {
                let ms = |d: Duration| d.as_secs_f64() * 1e3;
                let (kind, upload_bytes, _) = uploaded(self.world.scene(), update.as_ref());
                // On the CPU, and ready to run but without one: what is left of the take is
                // the thread asleep, at a lock or in the driver.
                let thread = thread_before.zip(thread_times()).map_or_else(
                    String::new,
                    |((ran, queued), (ran_after, queued_after))| {
                        format!(
                            "; thread on a CPU {:.1} ms, waiting for one {:.1} ms (whole frame)",
                            ran_after.saturating_sub(ran) as f64 / 1e6,
                            queued_after.saturating_sub(queued) as f64 / 1e6,
                        )
                    },
                );
                println!(
                    "LOAD slow publish: {:.1} ms = recentre {:.1} + writes {:.1} + flush {:.1} + \
                     hardware {:.1}; {} writes, {} {} bytes, grow {:.1} ms{thread}",
                    ms(take),
                    ms(followed),
                    ms(gpu.write),
                    ms(gpu.flush),
                    ms(gpu.hardware),
                    gpu.writes,
                    kind,
                    upload_bytes,
                    ms(gpu.grow),
                );
            }
        }
        let lock_wait = self.look_at_memory();
        if self.quick.is_some() && self.guard_seen.is_none() && self.world.guard_complete() {
            self.guard_seen = Some(Instant::now());
        }
        let after_end = began.elapsed();
        let after = after_end - time;
        let (kind, upload_bytes, patch_bytes) = uploaded(self.world.scene(), update.as_ref());
        self.scene_host_peak_bytes = host_growth_peak(
            self.scene_host_peak_bytes,
            self.world.reserved_bytes(),
            gpu.grown_bytes,
        );
        let over_budget = over_budget_cause(
            kind,
            upload_bytes,
            gpu.writes,
            self.world.scene().rebuild_reason(),
            took_edit,
            gpu.grown_bytes > 0,
        );
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        let parts = SlowFrame {
            index: 0,
            at_ms: 0.0,
            time_ms: ms(time),
            cpu_ms: ms(followed + gpu.cpu()),
            camera_ms: ms(camera_wait),
            recentre_ms: ms(followed),
            update_ms: ms(gpu.write + gpu.flush + gpu.hardware),
            update_write_ms: ms(gpu.write),
            update_flush_ms: ms(gpu.flush),
            writes: gpu.writes,
            encode_ms: ms(gpu.encode),
            submit_ms: ms(gpu.submit),
            wait_ms: ms(gpu.wait),
            gpu_primary_ms: gpu.passes.and_then(|p| p.primary_ms),
            gpu_upscale_ms: gpu.passes.and_then(|p| p.upscale_ms),
            gpu_total_ms: gpu.passes.and_then(|p| p.total_ms),
            wait_not_passes_ms: gpu
                .passes
                .and_then(|p| p.total_ms)
                .map(|t| ms(gpu.wait) - t),
            other_ms: ms(time.saturating_sub(followed + gpu.cpu() + gpu.wait)),
            after_ms: ms(after),
            after_lock_ms: ms(lock_wait),
            harness_ms: ms(harness_wait),
            before_ms: ms(before),
            between_ms: 0.0,
            sleep_asked_ms: 0.0,
            sleep_over_ms: 0.0,
            cycle_ms: 0.0,
            update: kind,
            upload_bytes,
            patch_bytes,
            lengthen_ms: ms(lengthened),
            grow_ms: ms(gpu.grow),
            grown_bytes: gpu.grown_bytes,
            over_budget,
            hw_blas: gpu.accel.map(|h| h.blas),
            hw_blas_urgent: gpu.accel.map(|h| h.blas_urgent),
            hw_boxes: gpu.accel.map(|h| h.boxes),
            hw_submits: gpu.accel.map(|h| h.submits),
            hw_created: gpu.accel.map(|h| h.blas_created),
            hw_pool_grew: gpu.accel.map(|h| h.pool_grew),
            hw_tlas_made: gpu.accel.map(|h| h.tlas_made),
            hw_gpu_blas_ms: gpu.accel.map(|h| h.gpu_blas),
            hw_gpu_tlas_ms: gpu.accel.map(|h| h.gpu_tlas),
            hw_gpu_gap_ms: gpu.accel.map(|h| h.gpu_gap),
            hw_blocks_made: gpu.accel.map(|h| h.blocks_made),
            hw_reserved_grew: gpu.accel.map(|h| h.reserved_grew),
            hw_scratch_bytes: gpu.accel.map(|h| h.scratch_bytes),
            hw_finish_ms: gpu.accel.map(|h| h.finish),
            hw_submit_ms: gpu.accel.map(|h| h.submit),
        };
        let slept = Instant::now();
        let asked = FRAME.saturating_sub(slept - began);
        if self.paced {
            std::thread::sleep(asked);
        }
        let ended = Instant::now();
        self.last_ended = Some(ended);
        let parts = SlowFrame {
            between_ms: ms((slept - began).saturating_sub(after_end)),
            sleep_asked_ms: ms(asked),
            sleep_over_ms: ms((ended - slept).saturating_sub(asked)),
            cycle_ms: ms(ended - began),
            ..parts
        };
        Ok(Frame {
            began,
            time_ms: parts.time_ms,
            cpu_ms: parts.cpu_ms,
            parts,
            pass_ms: self.gpu.pass_times(),
            soft_misses: self.world.stats().soft_misses,
            camera_miss_level: self
                .score_camera
                .then(|| soft_miss_under(self.world.scene(), camera, self.world.bands()))
                .flatten(),
            hw: gpu.accel,
            release_rebuild: kind == "rebuild"
                && self.world.scene().rebuild_reason() == Some(Rebuild::Release),
            lag_over_floor: self.score_camera
                && self.world.bands().is_some_and(|bands| {
                    self.world.lag(camera.position)
                        > bands.floor(1) * (1.0 - render::lod::HYSTERESIS)
                }),
            at_camera: self.world.lag(camera.position) == 0.0,
            scene_used_bytes: self.world.used_bytes(),
            throttled: self.world.stats().throttled,
            loader_queue: {
                let loader = self.world.stats().loader;
                loader.pending - loader.guard_pending
            },
            loader_ahead: self.world.stats().loader.ahead,
            arrived: self.world.stats().work.arrived_bricks,
            spent: self.world.scene_thread_time(),
            lag: self.world.lag(camera.position),
            edit_taken,
            taken_at,
        })
    }

    /// Looks at the memory, and returns how long the store's read lock took to get (zero in a frame
    /// that did not take it).
    fn look_at_memory(&mut self) -> Duration {
        let mut lock_wait = Duration::ZERO;
        let used = self.world.used_bytes();
        if used > self.scene_used_peak_bytes {
            self.scene_used_peak_bytes = used;
            self.scene_used_peak_in.clone_from(&self.step);
            self.scene_used_peak_levels = (0..render::lod::LEVELS)
                .map(|l| self.world.level_bricks(l))
                .collect();
        }
        self.scene_reserved_bytes = self.scene_reserved_bytes.max(self.world.reserved_bytes());
        self.frames += 1;
        if self.frames.is_multiple_of(STORE_EVERY) {
            let asked = Instant::now();
            let store = self.world.store();
            lock_wait = asked.elapsed();
            self.store_peak = self.store_peak.max(store.streamed_len());
        }
        if self.frames.is_multiple_of(RESIDENT_EVERY) {
            self.look_at_resident_memory();
        }
        lock_wait
    }

    fn look_at_resident_memory(&mut self) {
        self.staging_peak = self.staging_peak.max(self.gpu.staging_bytes());
        let mut grew = false;
        if let Some(resident) = process::resident() {
            let before = self.resident_peak;
            self.resident_peak = self.resident_peak.max(Some(resident.now));
            grew = self.resident_peak != before;
            if grew {
                self.resident_peak_in.clone_from(&self.step);
            }
            // The OS's peaks only rise, but the largest of what was read is kept in case a reading lags.
            let before_whole = self.whole_process_peak;
            self.whole_process_peak = self.whole_process_peak.max(Some(resident.peak_since_start));
            if self.whole_process_peak != before_whole {
                self.whole_process_peak_in.clone_from(&self.step);
            }
            self.whole_process_commit_peak = self
                .whole_process_commit_peak
                .max(Some(resident.commit_peak_since_start));
        }
        if grew || self.breakdown.parts_total_mib == 0.0 {
            self.breakdown = MemoryBreakdown::measure(
                &self.world,
                self.map_memory,
                self.staging_peak,
                self.resident_peak,
                self.scene_host_peak_bytes,
            );
        }
    }

    /// A look of the scene thread at every split brick for a hole now (if `holes`), and a count of
    /// the soft misses now, with what the camera has told it, which is copied to the GPU like any
    /// update (and drawn, but that is no frame of a path).
    fn look(&mut self, camera: &Camera, holes: bool) -> Result<(), Box<dyn Error>> {
        if let Some(update) = self.world.look_now(holes)? {
            self.gpu.frame(camera, self.world.scene(), Some(&update))?;
        }
        // Not a frame of a path: what it took to lengthen the copy is not any frame's.
        self.world.take_lengthened();
        Ok(())
    }

    /// Ends a path: its report (the hole count is at every publish, so no forced look is needed).
    fn end_path(
        &mut self,
        mut capture: Capture,
        _camera: &Camera,
        settle: Option<Settle>,
        still_cuts: Option<StillCutsReport>,
    ) -> Result<PathReport, Box<dyn Error>> {
        capture.frames_done(&self.world);
        Ok(capture.finish(&self.world, settle, still_cuts))
    }

    /// Whether the resident set is complete: nothing waits, and the loader has nothing out.
    fn idle(&self) -> bool {
        self.world.waiting() == 0 && self.world.loader().is_some_and(|l| l.pending == 0)
    }

    /// Whether the resident set is complete and the drawn scene is at `camera`.
    fn at_rest_at(&self, camera: &Camera) -> bool {
        self.idle() && self.world.lag(camera.position) == 0.0
    }

    /// Frames at `camera`, not recorded, until the loader has caught up **and the scene is at the
    /// camera**, and then a count of the soft misses now (no hole look: holes are counted at every
    /// publish). The camera's jump to it is not a flight: the scene thread is told it is not
    /// moving. `after` names what came before, for an error.
    ///
    /// The scene's camera is read as well as `idle`, which reads the stats of the last publish: the
    /// scene thread has not learnt that the camera is back at the Spawn until a frame has been run
    /// at it, so `idle` can be true from the stats of the path before (the 180 degree turn was
    /// left about 300 m up).
    fn settle(
        &mut self,
        camera: &Camera,
        cap: Duration,
        after: &str,
    ) -> Result<(), Box<dyn Error>> {
        self.step = format!("the loader's catch-up after {after}");
        let began = Instant::now();
        // At least one frame, at the target camera, before the stats are believed.
        loop {
            self.frame(camera, false)?;
            if self.at_rest_at(camera) {
                break;
            }
            if began.elapsed() > cap {
                // What the workers did says whether they had the machine (#510).
                let loader = self.world.stats().loader;
                return Err(format!(
                    "the loader has not caught up after {:.0?}: {} bricks wait ({} asked of the \
                     generator, {:.0} s of the workers' time generating, {:.0} s held back)",
                    cap,
                    self.world.waiting(),
                    loader.generated,
                    loader.generating_us as f64 / 1e6,
                    loader.held_back_us as f64 / 1e6,
                )
                .into());
            }
        }
        self.look(camera, false)
    }

    /// Between two paths, with the camera back at `camera`: a full run waits until the resident
    /// set is complete ([`Session::settle`], an error at its cap), a quick run for the near
    /// ground, or its limit ([`Session::near_wait`]).
    fn between(
        &mut self,
        camera: &Camera,
        cap: Duration,
        after: &'static str,
    ) -> Result<(), Box<dyn Error>> {
        match self.quick {
            None => self.settle(camera, cap, after),
            Some(limit) => self.near_wait(camera, limit, after),
        }
    }

    /// Frames at `camera`, not recorded, until the scene is at it and the ground near it is at its
    /// band's level, or `limit`; which of the two, and how long, goes in the report (#708).
    fn near_wait(
        &mut self,
        camera: &Camera,
        limit: Duration,
        after: &'static str,
    ) -> Result<(), Box<dyn Error>> {
        self.step = format!("the near ground's wait after {after}");
        self.last_ended = None;
        let began = Instant::now();
        let mut near = NearGround::new();
        self.world.measure_near(Some(QUICK_NEAR_RADIUS_M));
        let ended = loop {
            let frame = self.frame(camera, false)?;
            if near.seen(&self.world, frame.at_camera) {
                break WaitEnded::NearGroundIn;
            }
            if began.elapsed() >= limit {
                break WaitEnded::Limit;
            }
        };
        // Off between the waits, so that the next one starts from a measure of its own.
        self.world.measure_near(None);
        self.waits.push(BetweenWait {
            after,
            seconds: began.elapsed().as_secs_f64(),
            ended,
        });
        self.look(camera, false)
    }

    /// `camera` as the game would fly it: held to the ball that the Guard made so far covers,
    /// while the Guard is not complete (`main.rs`). Only a quick run's world has a Guard hold.
    fn held(&self, mut camera: Camera) -> (Camera, bool) {
        let held = self.world.hold_to_guard(camera.position);
        let moved = held != camera.position;
        if moved {
            camera.position = held;
            camera.carry_up(held);
        }
        (camera, moved)
    }

    /// The cold start: frames at the Spawn from the first until the resident set is complete, or in
    /// a quick run until the player has control.
    fn cold_start(
        &mut self,
        setup: &Setup,
        script: &Script,
    ) -> Result<(ColdStart, PathReport), Box<dyn Error>> {
        let cpu_from = process_cpu_s();
        self.step = "cold start".to_string();
        let began = Instant::now();
        // A path's first frame has no frame before it, so its `before_ms` is 0.
        self.last_ended = None;
        let mut capture = Capture::start("cold start", &self.world, self.limit_ms);
        // At the Spawn, where nothing is held.
        capture.held_to_guard_frames = self.quick.map(|_| 0);
        let mut control = None;
        let mut guard_complete = None;
        let mut far_ring_within_1 = None;
        let mut far_ring_within_2 = None;
        let mut edit_during_fill = None;
        let mut edit_pending = 0;
        let mut near = [None; NEAR_RADII_M.len()];
        let mut near_next = 0;
        let mut series_next = 0;
        let course = Course::of(&setup.spawn);
        // When the near radii are timed from: the load's start, or the end of the wandering.
        let mut near_from = self.wander.is_none().then_some(Duration::ZERO);
        let mut camera = setup.spawn;
        let first_radius = if self.near_stop.is_some() {
            LOAD_NEAREST_M
        } else {
            NEAR_RADII_M[0]
        };
        self.world.measure_near(Some(first_radius));
        // The view is asked about from the frame after the one that told the loader of it.
        let mut ask_view = self.looking.is_some();
        let mut blocks_look = 0;
        while (self.quick.is_none() && !self.idle())
            || control.is_none()
            || (near_from.is_none() && self.wander.is_some())
        {
            if let (Some(wander), Some(control), None) = (self.wander, control, near_from) {
                let now = setup.load + began.elapsed();
                let t = (now.saturating_sub(control)).as_secs_f64();
                let metres = wander.metres_per_second * t.min(wander.seconds);
                camera = match wander.circle {
                    Some(radius) => {
                        let turned = metres / radius;
                        let (x, y) = (radius * turned.sin(), radius * (1.0 - turned.cos()));
                        let out = x.hypot(y);
                        let direction = if out > 0.0 {
                            std::array::from_fn(|a| {
                                (course.ahead[a] * x + course.right[a] * y) / out
                            })
                        } else {
                            course.ahead
                        };
                        course.along(&self.world, direction, out, 0.0)
                    }
                    None => course.along(&self.world, course.ahead, metres, 0.0),
                };
                if t >= wander.seconds {
                    near_from = Some(now);
                }
            }
            let frame = self.frame(&camera, true)?;
            capture.add(&frame);
            if let Some(from) = near_from
                && frame.at_camera
                && self.near_stop.is_some()
                && self.world.stats().near_pass == Some((LOAD_NEAREST_M, true))
            {
                self.nearest_s = Some((setup.load + began.elapsed() - from).as_secs_f64());
                self.world.measure_near(Some(NEAR_RADII_M[0]));
            }
            if let Some(from) = near_from
                && near_next < NEAR_RADII_M.len()
                && frame.at_camera
                && self.world.stats().near_pass == Some((NEAR_RADII_M[near_next], true))
            {
                near[near_next] = Some((setup.load + began.elapsed() - from).as_secs_f64());
                eprintln!(
                    "near {} m complete at {:.1} s ({:.0} CPU s of the process since control)",
                    NEAR_RADII_M[near_next],
                    near[near_next].unwrap_or_default(),
                    process_cpu_s() - cpu_from
                );
                near_next += 1;
                self.world
                    .measure_near(NEAR_RADII_M.get(near_next).copied());
            }
            if let Some(blocks) = self.world.stats().blocks
                && blocks.look != blocks_look
            {
                blocks_look = blocks.look;
                eprintln!(
                    "blocks at {:.0} s: {}",
                    (setup.load + began.elapsed()).as_secs_f64(),
                    blocks_text(&blocks)
                );
            }
            if let Some(from) = near_from
                && frame.at_camera
                && let Some(looking) = &mut self.looking
            {
                let at = (setup.load + began.elapsed() - from).as_secs_f64();
                let mut turns = looking.turns_at(at);
                if !turns && let Some(radius) = looking.radius() {
                    if ask_view {
                        self.world.measure_view(Some(radius));
                        ask_view = false;
                    } else if self.world.stats().view_pass == Some((radius, true)) {
                        eprintln!("view {radius} m complete at {at:.1} s");
                        turns = looking.complete(at);
                        if !turns {
                            self.world.measure_view(looking.radius());
                        }
                    }
                }
                if turns {
                    camera.turn(std::f64::consts::PI, 0.0);
                    self.world.look(camera.forward());
                    self.world.measure_view(None);
                    ask_view = true;
                }
            }
            if let (Some(control), Some(&at)) = (control, self.series.get(series_next)) {
                let after = (setup.load + began.elapsed()).saturating_sub(control);
                if after.as_secs_f64() >= at
                    && let Some(levels) = self.world.stats().near_levels
                {
                    let pending = self.world.loader().map_or(0, |l| l.pending);
                    let text: Vec<String> = crate::scene_worker::LEVEL_RADII_M
                        .iter()
                        .zip(levels)
                        .map(|(m, (over, bricks))| format!("{m} m: {over} over, {bricks} bricks"))
                        .collect();
                    eprintln!(
                        "LEVELS at {at:.0} s: {}; loader pending {pending}; {:.0} CPU s",
                        text.join("; "),
                        process_cpu_s() - cpu_from
                    );
                    series_next += 1;
                    if series_next == self.series.len() {
                        break;
                    }
                }
            }
            let all_round = self.near_stop.is_some_and(|n| near_next >= n);
            let done = match (&mut self.looking, near_from) {
                (Some(looking), Some(from)) => {
                    let at = (setup.load + began.elapsed() - from).as_secs_f64();
                    looking.stopped_s = at;
                    looking.done(at)
                }
                _ => all_round,
            };
            if done && control.is_some() {
                break;
            }
            if control.is_none() && level_0_under(self.world.scene(), &setup.spawn) {
                control = Some(setup.load + began.elapsed());
                self.world.measure_far_ring(Some(2));
            }
            if guard_complete.is_none() && self.world.guard_complete() {
                guard_complete = Some(setup.load + began.elapsed());
            }
            if let Some(control) = control {
                let after = (setup.load + began.elapsed()).saturating_sub(control);
                if far_ring_within_2.is_none()
                    && let Some((2, true)) = self.world.stats().far_ring_pass
                {
                    far_ring_within_2 = Some(after.as_secs_f64());
                    self.world.measure_far_ring(Some(1));
                } else if far_ring_within_1.is_none()
                    && let Some((1, true)) = self.world.stats().far_ring_pass
                {
                    far_ring_within_1 = Some(after.as_secs_f64());
                    self.world.measure_far_ring(None);
                }
            }
            // One Edit, in the fill, once the loader has a queue (its workers are ahead, and the
            // scene thread takes in for a long slice): its time is not the next frame's wait.
            // The streaming's bricks, not the cells of the Guard that are made beside them (#220).
            let pending = self
                .world
                .loader()
                .map_or(0, |l| l.pending - l.guard_pending);
            if self.wander.is_none()
                && control.is_some()
                && edit_during_fill.is_none()
                && pending > 0
            {
                if let Edit::Taken(latency) = self.edit(&setup.spawn)? {
                    edit_during_fill = Some(latency);
                    edit_pending = pending;
                }
                self.last_ended = None;
                self.step = "cold start".to_string();
            }
            if began.elapsed() > script.fill_cap {
                return Err(format!(
                    "the resident set is not complete after {:.0?}",
                    script.fill_cap
                )
                .into());
            }
        }
        self.world.measure_far_ring(None);
        self.world.measure_near(None);
        self.world.measure_view(None);
        let control = control.expect("the loop ends with control");
        // A quick run stops at control, with the set part-loaded unless it was quick to make.
        let fill = (self.quick.is_none() || self.idle()).then(|| setup.load + began.elapsed());
        let cold = ColdStart {
            world_map_s: setup.world_map_s,
            load_s: setup.load.as_secs_f64(),
            spawn_ring_s: setup.ring.as_secs_f64(),
            guard_s: setup.guard.as_secs_f64(),
            guard_cells: setup.guard_cells.0 as u32,
            guard_cells_at_control: setup.guard_cells.1 as u32,
            time_to_control_s: setup.load.as_secs_f64(),
            time_to_level_0_under_camera_s: control.as_secs_f64(),
            // A run that stops at the near radii may stop with the Guard still being made.
            guard_complete_s: guard_complete
                .or_else(|| self.near_stop.map(|_| Duration::ZERO))
                .or_else(|| {
                    assert!(
                        self.quick.is_some(),
                        "the loop ends with the Guard complete"
                    );
                    None
                })
                .map(|d| d.as_secs_f64()),
            fill_s: fill.map(|d| d.as_secs_f64()),
            far_ring_within_1_s: far_ring_within_1,
            far_ring_within_2_s: far_ring_within_2,
            near_complete_s: near,
            edit_during_fill,
            edit_during_fill_pending: edit_pending,
        };
        Ok((cold, self.end_path(capture, &setup.spawn, None, None)?))
    }

    /// The camera at `at(world, t)` for `seconds`, `t` the seconds since the path began.
    fn path(
        &mut self,
        name: &'static str,
        seconds: Duration,
        at: impl FnMut(&World, f64) -> Camera,
    ) -> Result<PathReport, Box<dyn Error>> {
        self.path_until(name, at, |_, t| t >= seconds.as_secs_f64())
    }

    /// The camera at `at(world, t)` until `done(world, t)` says so after a frame, `t` the seconds
    /// since the path began.
    fn path_until(
        &mut self,
        name: &'static str,
        mut at: impl FnMut(&World, f64) -> Camera,
        mut done: impl FnMut(&World, f64) -> bool,
    ) -> Result<PathReport, Box<dyn Error>> {
        self.step = name.to_string();
        // A path's first frame has no frame before it, so its `before_ms` is 0.
        self.last_ended = None;
        let mut capture = Capture::start(name, &self.world, self.limit_ms);
        let began = Instant::now();
        self.score_camera = FLIGHTS.contains(&name);
        let mut held_frames = 0;
        let camera = loop {
            let t = began.elapsed().as_secs_f64();
            let (camera, held) = self.held(at(&self.world, t));
            held_frames += usize::from(held);
            self.camera_wait = began.elapsed() - Duration::from_secs_f64(t);
            let frame = self.frame(&camera, true)?;
            capture.add(&frame);
            if done(&self.world, began.elapsed().as_secs_f64()) {
                break camera;
            }
        };
        self.score_camera = false;
        capture.held_to_guard_frames = self.quick.map(|_| held_frames);
        self.end_path(capture, &camera, None, None)
    }

    /// The sea-level crossing (#213): straight down from the Spawn to [`CROSSING_UNDER_METRES`] under
    /// sea level, held there until the scene has come to the camera (or [`CROSSING_HOLD_CAP`]),
    /// up to [`CROSSING_OVER_METRES`] over it, and held there the same way, along the Spawn's
    /// radial up at the flights' speed. The horizon cap goes off when the scene's raised camera is
    /// under the sea's sphere and comes back on 50 m over it (`select::CAP_ON`), so this path has
    /// both flips of the cap, the update that looks at every node again being the one it is for.
    /// The scene follows a camera that goes through the ground much slower than the camera moves
    /// (at full size, about a step of 0.8 m for each update of 100 to 500 ms), so a path that
    /// does not wait for it never brings the scene to the flip: the holds do.
    fn sea_level_crossing(
        &mut self,
        spawn: &Camera,
        sea: f64,
    ) -> Result<PathReport, Box<dyn Error>> {
        #[derive(Clone, Copy, PartialEq)]
        enum Leg {
            Down,
            HoldBottom,
            Up,
            HoldTop,
            Done,
        }
        let speed = FLIGHT_METRES_PER_SECOND * VOXELS_PER_METRE;
        let start = norm(spawn.position);
        let bottom = sea - CROSSING_UNDER_METRES * VOXELS_PER_METRE;
        let top = sea + CROSSING_OVER_METRES * VOXELS_PER_METRE;
        let spawn = *spawn;
        let at = |radius: f64| Camera {
            position: std::array::from_fn(|a| {
                spawn.position[a] + spawn.horizon_up[a] * (radius - start)
            }),
            ..spawn
        };
        // The leg, and the time it began.
        let state = std::cell::Cell::new((Leg::Down, 0.0));
        let done = std::cell::Cell::new(false);
        let cap = CROSSING_HOLD_CAP.as_secs_f64();
        self.path_until(
            "sea-level crossing",
            |world, t| {
                let (leg, since) = state.get();
                // Held until the scene is at the camera, and at the top until the flip is absorbed too
                // (`World::caught_up`): so the path ends with nothing left to absorb, which would
                // spill into the next path. At the bottom the flip is *not* waited for: the scene a
                // cap that is off builds when it is waited for is the wide one (544 to 557 MiB at
                // 30 m under the sea, 567 at the top, over the 512 MiB gate then (704 since 2026-12-11,
                // 4096 since 2026-12-16); see `measurements.md`),
                // and what the path is for is the flip's update.
                let held = |camera: Camera, next: Leg, absorbed: bool| {
                    let flown = world.hold_to_guard(camera.position);
                    let at_camera = world.lag(flown) < crate::world::CAUGHT_UP_LAG;
                    if (at_camera && (!absorbed || world.caught_up(flown))) || t - since > cap {
                        state.set((next, t));
                    }
                    camera
                };
                match leg {
                    Leg::Down => {
                        let radius = (start - t * speed).max(bottom);
                        if radius <= bottom {
                            state.set((Leg::HoldBottom, t));
                        }
                        at(radius)
                    }
                    Leg::HoldBottom => held(at(bottom), Leg::Up, false),
                    Leg::Up => {
                        let radius = (bottom + (t - since) * speed).min(top);
                        if radius >= top {
                            state.set((Leg::HoldTop, t));
                        }
                        at(radius)
                    }
                    Leg::HoldTop => held(at(top), Leg::Done, true),
                    Leg::Done => {
                        done.set(true);
                        at(top)
                    }
                }
            },
            |_, _| done.get(),
        )
    }

    /// The camera held under the sea (#226): straight down from the Spawn to [`CROSSING_UNDER_METRES`]
    /// under sea level at [`HELD_DIVE_METRES_PER_SECOND`], and held there until the scene has
    /// settled (or [`HELD_HOLD_CAP`]). The horizon cap goes off on the way down and stays off, so
    /// the scene the hold builds is the one a camera in a cave or a pit under the sea has: the
    /// sea-level crossing leaves before it is built (its hold ends when the scene is at the camera,
    /// and the climb brings the cap back).
    fn held_under_the_sea(
        &mut self,
        spawn: &Camera,
        sea: f64,
    ) -> Result<PathReport, Box<dyn Error>> {
        let speed = HELD_DIVE_METRES_PER_SECOND * VOXELS_PER_METRE;
        let start = norm(spawn.position);
        let bottom = sea - CROSSING_UNDER_METRES * VOXELS_PER_METRE;
        let spawn = *spawn;
        let at = |radius: f64| Camera {
            position: std::array::from_fn(|a| {
                spawn.position[a] + spawn.horizon_up[a] * (radius - start)
            }),
            ..spawn
        };
        // The time the camera reached the bottom, once it has.
        let reached = std::cell::Cell::new(None::<f64>);
        let done = std::cell::Cell::new(false);
        // A quick run does not wait for the whole set: the near ground of the Spawn under the sea,
        // or the limit of its waits.
        let quick = self.quick;
        let cap = quick.unwrap_or(HELD_HOLD_CAP).as_secs_f64();
        let mut near = NearGround::new();
        if quick.is_some() {
            self.world.measure_near(Some(QUICK_NEAR_RADIUS_M));
        }
        let report = self.path_until(
            "held under the sea",
            |world, t| {
                let radius = (start - t * speed).max(bottom);
                let camera = at(radius);
                if radius <= bottom {
                    let since = reached.get().unwrap_or(t);
                    reached.set(Some(since));
                    let flown = world.hold_to_guard(camera.position);
                    let settled = world.lag(flown) < crate::world::CAUGHT_UP_LAG
                        && world.caught_up(flown)
                        && match quick {
                            None => {
                                world.waiting() == 0
                                    && world.loader().is_some_and(|l| l.pending == 0)
                            }
                            Some(_) => near.seen(world, true),
                        };
                    if settled || t - since > cap {
                        done.set(true);
                    }
                }
                camera
            },
            |_, _| done.get(),
        );
        if quick.is_some() {
            self.world.measure_near(None);
        }
        report
    }

    /// A flight, and then the camera standing where it stopped until no brick is drawn coarser than
    /// the bands ask (the **settle time**), or the cap.
    ///
    /// The soft misses are counted by the scene thread a few times a second, and not at all while it
    /// sleeps, so the count a frame sees can be from before the stop: a stale 0 would read as
    /// settled at once. So the stop is followed by a count made **now** ([`Session::look`], with no
    /// sampled hole look, which would be in the time), and the camera is settled when that count
    /// or a later one is 0 and `waiting() == 0`. `waiting` (the bricks the scene still waits for the
    /// loader's to split) is the right "nothing left to arrive" for a view: the loader's `pending`
    /// also holds jobs ahead of the view, which the view does not wait for. A later count is not
    /// stale: the thread counts again at once when nothing waits any more, and every 100 ms while
    /// it works.
    fn stop_after_a_flight(
        &mut self,
        course: &Course,
        script: &Script,
    ) -> Result<PathReport, Box<dyn Error>> {
        self.step = "stop after a flight".to_string();
        // A path's first frame has no frame before it, so its `before_ms` is 0.
        self.last_ended = None;
        let mut capture = Capture::start("stop after a flight", &self.world, self.limit_ms);
        let began = Instant::now();
        let mut held_frames = 0;
        let camera = loop {
            let t = began.elapsed().as_secs_f64();
            let camera = course.along(&self.world, course.ahead, FLIGHT_METRES_PER_SECOND * t, 0.0);
            let (camera, held) = self.held(camera);
            held_frames += usize::from(held);
            self.camera_wait = began.elapsed() - Duration::from_secs_f64(t);
            let frame = self.frame(&camera, true)?;
            capture.add(&frame);
            if began.elapsed() >= script.flight_before_stop {
                break camera;
            }
        };
        let stopped = Instant::now();
        // The harness's own look at the stop: a wait for the scene thread to count, and a copy of
        // what that made to the GPU. It sits between two frames, and the next one says so
        // (`harness_ms`), so it is not taken for a slow frame cycle.
        self.look(&camera, false)?;
        self.harness_wait = stopped.elapsed();
        // The scene has to be at the camera too: a count made while it is still walking to where the
        // camera stopped, with the bands as they were for the flight, is a count for another place.
        let mut walked = None;
        let mut rebanded = None;
        // The view is Still from the frame the camera has stood for STILL_FRAMES frames. That is
        // only marked: nothing is held back here, the settle time is of the scene thread at work.
        let mut stillness = Stillness::default();
        let cuts_before = self.world.still_cuts();
        // A quick run stands until the near ground is in, or its limit, and has no settle time:
        // the soft misses are of the whole set, which is not waited for.
        let quick = self.quick;
        let mut near = NearGround::new();
        if quick.is_some() {
            self.world.measure_near(Some(QUICK_NEAR_RADIUS_M));
        }
        let settle = loop {
            let standing = stillness.observe(camera);
            self.world.mark_still(standing >= STILL_FRAMES);
            let frame = self.frame(&camera, true)?;
            capture.add(&frame);
            if frame.at_camera && walked.is_none() {
                walked = Some(stopped.elapsed().as_secs_f64());
            }
            // The last frame that still has nodes to look at for the bands (the release of the depth
            // comes half a second after the stop, so the first frames have none yet).
            if walked.is_some() && self.world.rebanding() > 0 {
                rebanded = Some(stopped.elapsed().as_secs_f64());
            }
            let seconds = stopped.elapsed().as_secs_f64();
            if let Some(limit) = quick {
                if near.seen(&self.world, frame.at_camera) || stopped.elapsed() >= limit {
                    break None;
                }
                continue;
            }
            let settled = frame.at_camera && frame.soft_misses == 0 && self.world.waiting() == 0;
            if settled || stopped.elapsed() >= script.settle_cap {
                let walk_s = walked.unwrap_or(seconds);
                let reband_s = (rebanded.unwrap_or(walk_s) - walk_s)
                    .max(0.0)
                    .min(seconds - walk_s);
                break Some(Settle {
                    seconds,
                    settled,
                    walk_s,
                    reband_s,
                    fill_s: seconds - walk_s - reband_s,
                });
            }
        };
        if quick.is_some() {
            self.world.measure_near(None);
        }
        self.world.mark_still(false);
        let still_cuts = StillCutsReport::from(self.world.still_cuts().since(cuts_before));
        capture.held_to_guard_frames = quick.map(|_| held_frames);
        self.end_path(capture, &camera, settle, Some(still_cuts))
    }

    /// A flight, and then the camera held where it stopped with the game's policy for a Still view
    /// in Reference mode (#217): once the camera has stood for [`STILL_FRAMES`] frames the scene
    /// catches up with the camera (loading goes on), and then loading is paused for
    /// [`Script::still_hold`], as `Main::stream` does through [`World::hold_still`]; and the scene
    /// thread holds back what it may. The updates the frame thread takes while it is held are the
    /// cuts of the Reference view, counted by their cause. Then the view changes: loading goes on,
    /// and the time to catch up (no soft misses, nothing waiting, the scene at the camera) and the
    /// holes the look finds after it are reported. The frames are not those of a path.
    fn still_after_a_flight(
        &mut self,
        course: &Course,
        script: &Script,
    ) -> Result<StillAfterFlight, Box<dyn Error>> {
        self.step = "still after a flight".to_string();
        self.last_ended = None;
        let began = Instant::now();
        let camera = loop {
            let t = began.elapsed().as_secs_f64();
            let camera = course.along(&self.world, course.ahead, FLIGHT_METRES_PER_SECOND * t, 0.0);
            let (camera, _) = self.held(camera);
            self.frame(&camera, true)?;
            if began.elapsed() >= script.flight_before_stop {
                break camera;
            }
        };
        // The harness's own count at the stop, as the other stop's: not a frame of the hold.
        self.look(&camera, false)?;
        self.harness_wait = Duration::ZERO;
        let mut stillness = Stillness::default();
        // The wait for the scene to reach the camera is the world's (it ends at the cap at the
        // latest); the frames in it are Primary's, with loading going on.
        let hold_began = loop {
            let standing = stillness.observe(camera);
            let hold = self
                .world
                .hold_still(Mode::Reference, standing, camera.position);
            self.frame(&camera, true)?;
            if hold == Hold::Held {
                break self
                    .world
                    .still_hold()
                    .began()
                    .expect("a hold that has begun says how");
            }
        };
        let before = self.world.still_cuts();
        let held = Instant::now();
        while held.elapsed() < script.still_hold {
            let standing = stillness.observe(camera);
            self.world
                .hold_still(Mode::Reference, standing, camera.position);
            self.frame(&camera, true)?;
        }
        let hold_s = held.elapsed().as_secs_f64();
        let cuts = StillCutsReport::from(self.world.still_cuts().since(before));
        // The view changes (the player moves the mouse): loading goes on, and what was held back
        // is caught up.
        self.world.hold_still(Mode::Reference, 0, camera.position);
        let holes_before = self.world.stats().work.holes_at_publish;
        let left = Instant::now();
        // A quick run waits for the near ground here too, and reports no time for it.
        let quick = self.quick;
        let mut near = NearGround::new();
        if quick.is_some() {
            self.world.measure_near(Some(QUICK_NEAR_RADIUS_M));
        }
        let catch_up = loop {
            let frame = self.frame(&camera, false)?;
            if let Some(limit) = quick {
                if near.seen(&self.world, frame.at_camera) || left.elapsed() >= limit {
                    break None;
                }
                continue;
            }
            if frame.soft_misses == 0
                && self.world.waiting() == 0
                && self.world.caught_up(camera.position)
            {
                break Some(CatchUp {
                    seconds: left.elapsed().as_secs_f64(),
                    settled: true,
                });
            }
            if left.elapsed() >= script.settle_cap {
                break Some(CatchUp {
                    seconds: left.elapsed().as_secs_f64(),
                    settled: false,
                });
            }
        };
        if quick.is_some() {
            self.world.measure_near(None);
        }
        Ok(StillAfterFlight {
            before_hold: BeforeHold {
                lag_when_still_voxels: hold_began.lag_when_still,
                lag_when_held_voxels: hold_began.lag_when_held,
                waited_s: hold_began.waited.as_secs_f64(),
                hit_cap: hold_began.capped,
            },
            hold_s,
            cuts,
            catch_up,
            holes_after_catch_up: self.world.stats().work.holes_at_publish - holes_before,
        })
    }

    /// One dig at the Spawn, made before the frame's look at the scene as the game makes it, and
    /// the frames after it until one has taken it in (ADR 0006's bound, which a stepped scene
    /// thread cannot show). The camera is at the Spawn and the loader has caught up. The frames are
    /// not those of a path.
    fn edit(&mut self, spawn: &Camera) -> Result<Edit, Box<dyn Error>> {
        self.step = "edit latency".to_string();
        // A dig that cannot happen is not an error of the run: there is nothing to time.
        let tool = Tool::default();
        let Some(aim) = within_reach(&self.world, spawn) else {
            return Ok(Edit::NotMade("nothing in reach"));
        };
        if self.world.aim(&aim, &tool).is_none() {
            return Ok(Edit::NotMade("nothing in reach"));
        }
        let made_before = self.world.edits_made();
        let began = Instant::now();
        let update = self.world.edit(&aim, &tool)?;
        let call = began.elapsed();
        // With something aimed at, an Edit that is not made is one that the client knows the server
        // would turn down.
        if self.world.edits_made() == made_before {
            return Ok(Edit::NotMade("refused"));
        }
        if let Some(update) = update {
            self.gpu.frame(spawn, self.world.scene(), Some(&update))?;
        }
        for frames in 0..EDIT_FRAMES_CAP {
            let frame = self.frame(spawn, true)?;
            if frame.edit_taken {
                return Ok(Edit::Taken(EditLatency {
                    frames,
                    ms: (frame.taken_at - began).as_secs_f64() * 1e3,
                    call_ms: call.as_secs_f64() * 1e3,
                }));
            }
        }
        Err(format!("the Edit was not taken in after {EDIT_FRAMES_CAP} frames").into())
    }

    /// The client's sizing constants against what the complete resident set measures: the scene
    /// thread counts exactly once, here, and not in every publish (see
    /// [`World::count_once_exactly`]). Its publish also carries the scene's incremental hole
    /// count into the run's.
    fn sizing(&mut self, setup: &Setup) -> Result<Sizing, Box<dyn Error>> {
        self.step = "sizing".to_string();
        let update = self.world.count_once_exactly()?;
        // What the count published is copied to the GPU like any update.
        self.gpu
            .frame(&setup.spawn, self.world.scene(), update.as_ref())?;
        let streamed = self.world.store().streamed_len();
        let measured = measure_sizes(&self.world, setup.start, setup.d0, streamed)?;
        Ok(Sizing::check(measured, &setup.constants))
    }

    /// The paths, in order, and what they and the run cost.
    fn paths(&mut self, setup: &Setup, script: &Script) -> Result<RunReport, Box<dyn Error>> {
        let course = Course::of(&setup.spawn);
        let ground = course.ground(&setup.map, script.flight);
        eprintln!("real time: {}", ground.summary());
        self.quick = script.quick;
        let began = Instant::now();
        let (mut cold_start, cold) = self.cold_start(setup, script)?;
        let mut paths = vec![cold];
        // Sizing measures the complete set, which a quick run does not have.
        let sizing = match self.quick {
            None => Some(self.sizing(setup)?),
            Some(_) => None,
        };
        let flight = |height: f64, direction: [f64; 3]| {
            let course = &course;
            move |world: &World, t: f64| {
                course.along(world, direction, FLIGHT_METRES_PER_SECOND * t, height)
            }
        };
        let speed = FLIGHT_METRES_PER_SECOND * VOXELS_PER_METRE;
        let spawn = setup.spawn;
        let cap = script.between_cap;
        self.between(&spawn, cap, "the cold start")?;
        let loader_pending_at_first_path = self.world.loader().map_or(0, |l| l.pending);
        paths.push(self.path("flight at 2 m", script.flight, flight(0.0, course.ahead))?);
        // Throwaway: print this path and stop (never merged).
        if let Some(low) = paths.last() {
            println!("{}", serde_json::to_string(low)?);
            std::process::exit(0);
        }
        self.between(&spawn, cap, "the flight at 2 m")?;
        paths.push(self.path(
            "flight at 50 m",
            script.flight,
            flight(HIGH_METRES * VOXELS_PER_METRE, course.right),
        )?);
        self.between(&spawn, cap, "the flight at 50 m")?;
        paths.push(
            self.path("vertical take-off", script.take_off, |_, t| Camera {
                position: std::array::from_fn(|a| {
                    spawn.position[a] + spawn.horizon_up[a] * speed * t
                }),
                ..spawn
            })?,
        );
        self.between(&spawn, cap, "the vertical take-off")?;
        // A half turn in the first half of the path and the view still for the second.
        let half = script.turn.as_secs_f64() / 2.0;
        paths.push(self.path("180 degree turn", script.turn, |_, t| {
            let mut turned = spawn;
            turned.turn(std::f64::consts::PI * (t / half).min(1.0), 0.0);
            turned
        })?);
        self.between(&spawn, cap, "the 180 degree turn")?;
        paths.push(self.sea_level_crossing(&spawn, setup.sea)?);
        self.between(&spawn, cap, "the sea-level crossing")?;
        paths.push(self.held_under_the_sea(&spawn, setup.sea)?);
        self.between(&spawn, cap, "the camera held under the sea")?;
        paths.push(self.stop_after_a_flight(&course, script)?);
        self.between(&spawn, cap, "the stop after a flight")?;
        let still_after_flight = self.still_after_a_flight(&course, script)?;
        self.between(&spawn, cap, "the still after a flight")?;
        let unpaced_control = self.unpaced_control(&spawn)?;
        self.between(&spawn, cap, "the unpaced control")?;
        let (edit_latency, edit_not_made) = match self.edit(&spawn)? {
            Edit::Taken(latency) => (Some(latency), None),
            Edit::NotMade(why) => (None, Some(why)),
        };
        // Take the publishes the scene thread made since the last frame was taken, then make one
        // full look at the end of the run as a cross-check of the incremental count, outside the
        // measured frames. The sampled look is on only for this one job.
        self.step = "the last look".to_string();
        self.look(&spawn, false)?;
        let holes_found_before = self.world.stats().work.holes_found;
        let scan_before = self.world.scene_thread_time().hole_scan;
        self.world.count_holes();
        self.look(&spawn, true)?;
        let full_holes = self.world.stats().work.holes_found - holes_found_before;
        let incremental_holes = self.world.stats().holes as u64;
        let look_ms = self
            .world
            .scene_thread_time()
            .hole_scan
            .saturating_sub(scan_before)
            .as_secs_f64()
            * 1e3;
        self.look_at_resident_memory();

        let work = self.world.stats().work;
        let mib = |bytes: u64| bytes as f64 / MIB;
        let device = self.gpu.device_memory();
        let memory = Memory {
            resident_peak_mib: self.resident_peak.map(mib),
            whole_process_peak_mib: self.whole_process_peak.map(mib),
            whole_process_commit_peak_mib: self.whole_process_commit_peak.map(mib),
            resident_peak_in: self.resident_peak_in.clone(),
            whole_process_peak_in: self.whole_process_peak_in.clone(),
            scene_used_peak_mib: mib(self.scene_used_peak_bytes),
            scene_used_peak_in: self.scene_used_peak_in.clone(),
            scene_used_peak_level_bricks: self.scene_used_peak_levels.clone(),
            scene_reserved_mib: mib(self.scene_reserved_bytes),
            device_blocks: device.map(|d| d.blocks as u64),
            device_reserved_mib: device.map(|d| mib(d.reserved_bytes)),
            device_allocated_mib: device.map(|d| mib(d.allocated_bytes)),
            device_empty_blocks: device.map(|d| d.empty_blocks as u64),
            device_empty_mib: device.map(|d| mib(d.empty_bytes)),
            scene_gpu_peak_growth_mib: mib(self.gpu.peak_growth_bytes()),
            scene_gpu_peak_rebuild_mib: mib(self.gpu.peak_rebuild_bytes()),
            scene_host_peak_growth_mib: mib(self.scene_host_peak_bytes),
            store_peak_bricks: self.store_peak as u64,
            store_limit_bricks: setup.store_limit as u64,
            breakdown: self.breakdown.clone(),
            note: self.quick.map(|_| SET_NOT_COMPLETE),
        };
        // The Guard may have been completed by a path.
        cold_start.guard_complete_s = cold_start.guard_complete_s.or_else(|| {
            self.guard_seen
                .map(|at| (setup.load + at.saturating_duration_since(began)).as_secs_f64())
        });
        let quick = self.quick.map(|limit| QuickReport {
            near_radius_m: QUICK_NEAR_RADIUS_M,
            wait_limit_s: limit.as_secs_f64(),
            loader_pending_at_first_path,
            waits: std::mem::take(&mut self.waits),
        });
        let publishes = work.publishes - self.work_before.publishes;
        let hole_publishes = work.hole_publishes - self.work_before.hole_publishes;
        let holes = work.holes_at_publish - self.work_before.holes_at_publish;
        Ok(RunReport {
            cold_start,
            paths,
            scene_thread: SceneThread::between(Spent::default(), self.world.scene_thread_time()),
            publishes,
            hole_publishes,
            holes,
            holes_per_publish: if publishes > 0 {
                holes as f64 / publishes as f64
            } else {
                0.0
            },
            holes_cross_check: HolesCrossCheck {
                incremental: incremental_holes,
                full: full_holes,
                look_ms,
            },
            edit_latency,
            edit_not_made,
            memory,
            sizing,
            still_after_flight,
            unpaced_control,
            ground,
            quick,
        })
    }

    /// [`UNPACED_FRAMES`] frames with the camera standing at `spawn` and no sleep between them, as
    /// the GPU bench draws, to set beside the paths' paced frames.
    fn unpaced_control(&mut self, spawn: &Camera) -> Result<PathReport, Box<dyn Error>> {
        self.paced = false;
        let spawn = *spawn;
        let mut frames = 0;
        let report = self.path_until(
            "unpaced control",
            |_, _| spawn,
            |_, _| {
                frames += 1;
                frames >= UNPACED_FRAMES
            },
        );
        self.paced = true;
        report
    }
}

/// A run that stopped: what it was doing, and why.
struct Stopped {
    step: String,
    error: Box<dyn Error>,
}

/// One run of the paths on `built`, drawing with `gpu`.
fn one_run(
    built: Built,
    gpu: &mut dyn Gpu,
    script: &Script,
    limit_ms: f64,
) -> Result<RunReport, Stopped> {
    let Built {
        mut world,
        setup,
        maker,
        ..
    } = built;
    // The game holds a flying camera to the Guard while it is being made. The full run starts
    // its paths with the Guard complete, so only a quick run has the hold.
    if script.quick.is_some() {
        world = world.with_guard_hold(setup.spawn.position, crate::GUARD_REACH);
    }
    world.set_backed_up_slice(script.stream_slice);
    world.count_soft_misses();
    world.time_scene_thread();
    // The work the scene thread had done before it was told to measure is the run's baseline.
    let mut session = Session::new(world, gpu, limit_ms);
    session.map_memory = setup.map.memory_bytes();
    session.maker = maker.map(|maker| (maker, None));
    // A panic in the paths is the run's error too, with the step it was at, and the report is kept.
    let report = catching(|| session.paths(&setup, script)).map_err(|error| Stopped {
        step: session.step.clone(),
        error,
    });
    // Its threads and device are not the next run's. Stopped once the World whose loader holds
    // it is gone, as in the game.
    let maker = session.maker.take();
    drop(session);
    if let Some((maker, _)) = maker {
        maker.stop();
    }
    report
}

/// The radius the load measure waits for first: the ground at the player's feet (#768's trial).
const LOAD_NEAREST_M: u16 = 20;
/// The frame thread's time on one publish of the scene thread that the load measure counts as
/// long (#577).
const SLOW_TAKE: Duration = Duration::from_millis(4);

/// The calling thread's time on a CPU and its time ready to run but waiting for one, in
/// nanoseconds, where the OS says (Linux).
fn thread_times() -> Option<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    let mut fields = text.split_ascii_whitespace();
    Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
}

/// How many of [`NEAR_RADII_M`] the load measure waits for: 25, 50 and 100 m.
const LOAD_NEAR_RADII: usize = 3;

/// The radius in metres to which the view is complete when `--turn` turns the player round: what
/// the loader makes sharp before the far ground (#587).
const TURN_AT_M: u16 = 200;

/// What `bench --load-near --look` has seen of the ground in view (#562), in seconds from the
/// load's start but for what follows a turn.
struct Looking {
    look: LoadLook,
    /// When the ground in view within each of [`NEAR_RADII_M`] was complete, before any turn.
    view_s: [Option<f64>; NEAR_RADII_M.len()],
    turned_s: Option<f64>,
    /// How long after the turn the ground then in view took, to the load measure's radii.
    after_s: [Option<f64>; LOAD_NEAR_RADII],
    /// Which of [`NEAR_RADII_M`] is waited for.
    next: usize,
    stopped_s: f64,
}

impl Looking {
    fn new(look: LoadLook) -> Self {
        Looking {
            look,
            view_s: [None; NEAR_RADII_M.len()],
            turned_s: None,
            after_s: [None; LOAD_NEAR_RADII],
            next: 0,
            stopped_s: 0.0,
        }
    }

    /// The radius in metres to which the view is waited for now, if any is left.
    fn radius(&self) -> Option<u16> {
        let radii = match self.turned_s {
            Some(_) => LOAD_NEAR_RADII,
            None => NEAR_RADII_M.len(),
        };
        NEAR_RADII_M[..radii].get(self.next).copied()
    }

    /// The view is complete to [`Looking::radius`] at `at`. True if the player turns round now.
    fn complete(&mut self, at: f64) -> bool {
        let turns = match self.turned_s {
            Some(turned) => {
                self.after_s[self.next] = Some(at - turned);
                false
            }
            None => {
                self.view_s[self.next] = Some(at);
                self.look == LoadLook::ThenTurn && NEAR_RADII_M[self.next] == TURN_AT_M
            }
        };
        self.next += 1;
        if turns {
            self.turned_s = Some(at);
            self.next = 0;
        }
        turns
    }

    /// Whether the player turns round at `at` because the time asked for has come.
    fn turns_at(&mut self, at: f64) -> bool {
        let due = matches!(self.look, LoadLook::TurnAt(s) if at >= f64::from(s));
        if !due || self.turned_s.is_some() {
            return false;
        }
        self.turned_s = Some(at);
        self.next = 0;
        true
    }

    /// Whether the run has all it wants at `at`. Ground behind the player may never be
    /// complete, and the far ground goes on looking better long after the view to 800 m is, so a
    /// run without a turn stops at twice the time that took.
    fn done(&self, at: f64) -> bool {
        if self.look != LoadLook::Ahead {
            self.turned_s.is_some() && self.radius().is_none()
        } else {
            self.view_s[NEAR_RADII_M.len() - 1].is_some_and(|view| at >= 2.0 * view)
        }
    }

    fn report(&self, place: &str) -> Vec<String> {
        let times = |radii: &[u16], seconds: &[Option<f64>]| {
            let at: Vec<String> = radii
                .iter()
                .zip(seconds)
                .map(|(m, s)| match s {
                    Some(s) => format!("{m} m {s:.2} s"),
                    None => format!("{m} m not reached"),
                })
                .collect();
            at.join(", ")
        };
        let before = NEAR_RADII_M
            .iter()
            .take_while(|&&m| self.look != LoadLook::ThenTurn || m <= TURN_AT_M)
            .count();
        let mut lines = vec![format!(
            "LOAD {place}: looking ahead, ground in view complete (from the load's start) {}; \
             stopped at {:.1} s",
            times(&NEAR_RADII_M[..before], &self.view_s),
            self.stopped_s
        )];
        if self.look != LoadLook::Ahead {
            lines.push(match self.turned_s {
                Some(turned) => format!(
                    "LOAD {place}: turned round at {turned:.2} s, ground then in view complete \
                     (from the turn) {}",
                    times(&NEAR_RADII_M[..LOAD_NEAR_RADII], &self.after_s)
                ),
                None => format!("LOAD {place}: did not turn round"),
            });
        }
        lines
    }
}

/// [`Blocks`] as the load measure prints them: each ring's largest drawn Voxel and 95th
/// percentile, in screen pixels.
fn blocks_text(blocks: &Blocks) -> String {
    let far = |m: Option<&u16>| m.map_or_else(|| "beyond".to_string(), |m| format!("to {m} m"));
    let rings: Vec<String> = blocks
        .rings
        .iter()
        .enumerate()
        .map(|(i, (most, p95))| {
            format!("{} {most:.1} px (p95 {p95:.1})", far(BLOCK_RINGS_M.get(i)))
        })
        .collect();
    rings.join(", ")
}

/// The load measure (`bench --load-near`, #577): the full-size Planet loaded with the player at
/// `place`, and frames on the GPU until every drawn brick within 25, 50 and 100 m is at its band's
/// level, at the game's own settings. It prints the times and the scene thread's, and gates
/// nothing. One place a process, so that nothing of one load is warm in the next.
pub fn load_near(
    place: LoadPlace,
    resolution: Resolution,
    limit_ms: f64,
    asked: Asked,
    look: Option<LoadLook>,
) -> Result<(), Box<dyn Error>> {
    let at = match place {
        LoadPlace::Spawn => Planet::spawn,
        LoadPlace::Coast => coast_ground,
    };
    eprintln!("load measure: machine {}", machine::profile().describe());
    let mut built = build_full_at(&asked.hooks, at)?;
    let mut script = Script::full();
    script.stream_slice = crate::scene_worker::BACKED_UP_SLICE;
    let mut offscreen = Offscreen::with_backend(resolution, built.world.scene(), asked.backend)?;
    ran_as_asked(asked.backend, offscreen.rt(), asked.may_fall_back)?;
    offscreen.set_denoise(render::Denoise::Full);
    offscreen.set_sharpening(render::SHARPENING);
    offscreen.pin_gi_rays_to_machine();
    offscreen.set_planet_radius(f64::from(crate::tool_planet().radius));
    built.start_maker(&offscreen);
    let Built {
        world,
        setup,
        maker,
        ..
    } = built;
    world.set_scene_paging(offscreen.scene_paging());
    world.set_backed_up_slice(script.stream_slice);
    world.count_soft_misses();
    world.time_scene_thread();
    let mut gpu = OffscreenGpu::new(&mut offscreen);
    let mut session = Session::new(world, &mut gpu, limit_ms);
    session.near_stop = Some(LOAD_NEAR_RADII);
    session.looking = look.map(Looking::new);
    session.maker = maker.map(|maker| (maker, None));
    let began = Instant::now();
    let (cold, path) = session.cold_start(&setup, &script)?;
    let took = began.elapsed().as_secs_f64();
    let loader = session.world.stats().loader;
    let at_radius: Vec<String> = [(&LOAD_NEAREST_M, session.nearest_s)]
        .into_iter()
        .chain(NEAR_RADII_M.iter().zip(cold.near_complete_s))
        .take(1 + LOAD_NEAR_RADII)
        .map(|(m, s)| match s {
            Some(s) => format!("{m} m {s:.2} s"),
            None => format!("{m} m not reached"),
        })
        .collect();
    let place = place.name();
    println!(
        "LOAD {place}: near ground complete (from the load's start) {}; load {:.1} s",
        at_radius.join(", "),
        cold.load_s
    );
    for line in session.looking.iter().flat_map(|l| l.report(place)) {
        println!("{line}");
    }
    let t = &path.scene_thread;
    println!(
        "LOAD {place}: scene thread pack_ms {:.0} (request {:.0}, receive {:.0}, hold {:.0}, take {:.0}, arrive {:.0} of which tree {:.0}, rest {:.0}), follow {:.0}, upload {:.0}",
        t.pack_ms,
        t.pack_request_ms,
        t.pack_receive_ms,
        t.pack_hold_ms,
        t.pack_take_ms,
        t.pack_arrive_ms,
        t.pack_select_ms,
        t.pack_ms
            - t.pack_request_ms
            - t.pack_receive_ms
            - t.pack_hold_ms
            - t.pack_take_ms
            - t.pack_arrive_ms,
        t.follow_ms,
        t.upload_ms
    );
    println!(
        "LOAD {place}: bricks arrived {}, generated {}; frames {}, publishes {}; loader generating {:.1} worker-s, held back {:.1} worker-s",
        path.arrived_bricks,
        path.generated_bricks,
        path.frames,
        path.publishes,
        path.loader_generating_s,
        path.loader_held_back_s
    );
    let regions = loader.regions.regions;
    println!(
        "LOAD {place}: region jobs {}: {regions} regions, {:.0} regions/s, {:.0} bricks/s, {:.1} CPU-µs of the loader per kept brick",
        if regions > 0 { "on" } else { "off" },
        regions as f64 / took,
        path.arrived_bricks as f64 / took,
        path.loader_generating_s * 1e6 / path.arrived_bricks.max(1) as f64
    );
    let work = session.world.stats().work;
    let share = |part: u64| 100.0 * part as f64 / work.tree_batches.max(1) as f64;
    println!(
        "LOAD {place}: tree batches {}, parents a batch {:.1}, batches of 32 or more {:.1}%",
        work.tree_batches,
        work.tree_parents as f64 / work.tree_batches.max(1) as f64,
        share(work.tree_batches_of_32)
    );
    println!(
        "LOAD {place}: arrivals: families {} ({} held already), Plant passes {}, dropped {}; families taken into the tree {}, still asked for or waiting {}",
        work.arrived_families,
        work.arrived_again,
        work.arrived_plants,
        work.arrived_dropped,
        work.tree_parents,
        loader.pending
    );
    let ready = work.regions_made_ready;
    println!(
        "LOAD {place}: loading regions made ready by the last arrival {}, by the near rule {}, by a job handed over {}, by the hold {}",
        ready.complete, ready.near, ready.whole, ready.held
    );
    let a_brick = |ms: f64| 1e3 * ms / path.arrived_bricks.max(1) as f64;
    println!(
        "LOAD {place}: scene thread µs a brick arrived {:.1}, of which tree {:.1}, packing (the rest of arrive) {:.1}",
        a_brick(t.pack_ms),
        a_brick(t.pack_select_ms),
        a_brick(t.pack_arrive_ms - t.pack_select_ms)
    );
    let (draws, waited, passes) = session.draws;
    println!(
        "LOAD {place}: frames {draws}, each waited {:.0} ms for the GPU, its own passes {:.0} ms",
        waited / draws.max(1) as f64,
        passes / draws.max(1) as f64,
    );
    println!(
        "LOAD {place}: frame-thread publishes over {} ms: {}, longest {:.1} ms",
        SLOW_TAKE.as_millis(),
        session.slow_takes,
        session.longest_take_ms
    );
    let frames = &path.frame_time;
    println!(
        "LOAD {place}: {} frames after planet ready: mean {:.1}, p99 {:.1}, worst {:.1} ms; over \
         {limit_ms:.1} ms: {}",
        frames.samples, frames.mean_ms, frames.p99_ms, frames.worst_ms, path.frames_over_limit
    );
    let cpu_families = crate::loader::CPU_FAMILIES.load(std::sync::atomic::Ordering::Relaxed);
    let cpu_ns = crate::loader::CPU_MAKE_NS.load(std::sync::atomic::Ordering::Relaxed);
    println!(
        "LOAD {place}: CPU workers' families of level 0: {cpu_families}, {:.1} µs each \
         ({:.2} worker-s); regions made outside {}, refused {}, taken back by idle workers {}",
        cpu_ns as f64 / 1e3 / cpu_families.max(1) as f64,
        cpu_ns as f64 / 1e9,
        loader.regions.made_outside,
        loader.regions.refused,
        loader.regions.taken_back
    );
    let maker = session.maker.take();
    // The World first, as the game does: its loader holds the maker.
    drop(session);
    if let Some((maker, _)) = maker {
        for line in maker.report(place) {
            println!("{line}");
        }
        maker.stop();
    }
    Ok(())
}

/// The load measure's coast: the ground of the middle one of the world map's dry texels that have
/// the sea beside them, in the map's own order (as the trials of #562 and #577 picked it).
fn coast_ground(planet: &Planet) -> [f64; 3] {
    use planet_gen::world_map::SEA_LEVEL;
    let map = planet.map();
    let size = map.size();
    let mut coast = Vec::new();
    for face in 0..6 {
        for j in 1..size - 1 {
            for i in 1..size - 1 {
                if map.texel(face, i, j).elevation >= SEA_LEVEL
                    && [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)]
                        .into_iter()
                        .any(|(a, b)| map.texel(face, a, b).elevation < SEA_LEVEL)
                {
                    coast.push((face, i, j));
                }
            }
        }
    }
    let (face, i, j) = coast[coast.len() / 2];
    let through = map.texel_direction(face, i, j);
    let length = through.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = through.map(|d| d / length);
    let radius = planet.sea_radius() + planet.ground_height(up);
    up.map(|u| u * radius)
}

/// What a panic said.
fn panic_message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|m| (*m).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "no message".to_string())
}

/// `work`'s result, or if it panics an error that says so: a panic would end the process with status
/// 101 and no report. The panic's own message is still printed by the hook.
pub(super) fn catching<T>(
    work: impl FnOnce() -> Result<T, Box<dyn Error>>,
) -> Result<T, Box<dyn Error>> {
    match catch_unwind(AssertUnwindSafe(work)) {
        Ok(result) => result,
        Err(payload) => Err(format!("panicked: {}", panic_message(&*payload)).into()),
    }
}

/// The bench-only hooks of the generator that the real-time mode can be run with (#242): neither
/// is in the game, and with neither the run is what it always was.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GenHooks {
    /// `--gen-extra-us`: the artificial CPU cost of each brick generated, in µs. `Some(0)` has the
    /// hook count the bricks and charge nothing.
    pub extra_us: Option<u32>,
    /// `--peak-m` and `--trench-m`: the ground stretched to peaks and trenches of this many
    /// metres, if either was said.
    pub relief_m: Option<(f64, f64)>,
}

impl GenHooks {
    /// The cost of each brick, to share between the Planet that is made and the report.
    pub fn extra(&self) -> Option<Arc<ExtraCost>> {
        self.extra_us.map(ExtraCost::new)
    }

    /// The relief the run asked for, if it is not the map's own.
    pub fn asked_relief(&self) -> Option<Relief> {
        self.relief_m
            .map(|(peak, trench)| Relief::of_metres(peak, trench))
            .filter(|&relief| relief != Relief::DEFAULT)
    }

    /// `map` with its ground stretched to the relief asked for; as it was if none was.
    pub fn relief(&self, map: WorldMap) -> WorldMap {
        match self.asked_relief() {
            Some(relief) => map.with_relief(relief),
            None => map,
        }
    }

    /// What the report says of the ground the run was on, for a Planet of `radius` Voxels.
    fn report(&self, radius: i32) -> ReliefReport {
        let relief = self.asked_relief().unwrap_or(Relief::DEFAULT);
        let metres = |voxels: i32| f64::from(voxels) / VOXELS_PER_METRE;
        ReliefReport {
            stretched: self.asked_relief().is_some(),
            peak_m: metres(relief.peak),
            trench_m: metres(relief.trench),
            column_m: metres(relief.peak + relief.trench),
            max_radius_above_sea_m: metres(max_radius_for(radius, relief) - radius),
            interior_below_sea_m: metres(radius - interior_radius_for(radius, relief)),
        }
    }
}

/// The ground's extent that the real-time mode ran on (#242): the report's `relief`. Everything
/// derived from the range follows it (the Planet's highest and lowest radius, which set the Guard's
/// cells, the bands' and the horizon's reach and the bounds of the shortcuts); `peak_m` and
/// `trench_m` are what `--peak-m` and `--trench-m` made of the heights of the world map, which are
/// stretched linearly about sea level and nothing else is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ReliefReport {
    /// Whether `--peak-m` or `--trench-m` stretched the ground; false is today's 2 km and 1 km.
    pub stretched: bool,
    /// The highest the ground goes above sea level and the lowest below it, in metres.
    pub peak_m: f64,
    pub trench_m: f64,
    /// `peak_m` and `trench_m` together: the ground column's height.
    pub column_m: f64,
    /// The Planet's highest radius over sea level (`Planet::max_radius`: the peak, the detail's
    /// reach and the crystals' on it), and its interior's (deep rock whatever the map says) under
    /// it, in metres. The first is what the Guard's box and the bands' and horizon's top are made
    /// from.
    pub max_radius_above_sea_m: f64,
    pub interior_below_sea_m: f64,
}

/// What the generator's extra cost did over the runs of the mode: the report's `gen_extra_us_*`
/// fields (#242).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GenExtraTotals {
    pub asked_us: u32,
    pub bricks: u64,
    pub spent: Duration,
}

impl GenExtraTotals {
    fn add(&mut self, stats: &ExtraCostStats) {
        self.asked_us = stats.asked_us;
        self.bricks += stats.bricks;
        self.spent += stats.spent;
    }

    /// The mean a charge really took, in µs.
    fn measured_us(&self) -> f64 {
        if self.asked_us == 0 || self.bricks == 0 {
            0.0
        } else {
            self.spent.as_secs_f64() * 1e6 / self.bricks as f64
        }
    }
}

/// The backend a run asks for, and whether it may go on as compute where the adapter has no ray
/// queries (the bench's default, which asks for the game's own choice: #50), and the hooks of the
/// generator (#242).
#[derive(Clone, Copy, Debug)]
pub struct Asked {
    pub backend: RtBackend,
    pub may_fall_back: bool,
    pub hooks: GenHooks,
}

/// What a run gave: its report, the Planet's `d0`, the ray backend it was on, the hardware
/// backend's acceleration structures if it had them, and what the generator's extra cost charged.
type RunDone = (
    RunReport,
    f64,
    RtChoice,
    Option<AccelSummary>,
    Option<ExtraCostStats>,
);

/// The `run`th run: its world, its GPU, and the paths. Also the Planet's `d0`.
fn whole_run(
    full: bool,
    run: u32,
    resolution: Resolution,
    flat_ambient: bool,
    script: &Script,
    limit_ms: f64,
    asked: Asked,
) -> Result<RunDone, Failure> {
    // What the paths do is caught where the step is known; this catches the rest (making the
    // world, the GPU, and ending the run, which drops them).
    catch_unwind(AssertUnwindSafe(|| {
        run_once(full, run, resolution, flat_ambient, script, limit_ms, asked)
    }))
    .unwrap_or_else(|payload| {
        Err(Failure {
            run,
            step: "building the world, making the GPU context, or ending the run".to_string(),
            message: format!("panicked: {}", panic_message(&*payload)),
        })
    })
}

/// Whether the GPU context is on the backend that the run asked for. The hardware backend with no
/// ray queries on the adapter would run on compute, and its gates would pass for the wrong thing:
/// that is an error, and the reason is the adapter's. **Unless the run asked for no backend in
/// particular** (`may_fall_back`, the bench's default: the game's own choice, #50): the run goes on
/// as compute, with a warning, and the report's `rt.active` and `rt.fallback` say so.
fn ran_as_asked(asked: RtBackend, choice: &RtChoice, may_fall_back: bool) -> Result<(), String> {
    if asked.is_hardware() && !choice.active.is_hardware() {
        if may_fall_back {
            eprintln!(
                "warning: the adapter cannot do ray queries ({}): this run is on the compute backend",
                choice.fallback.as_deref().unwrap_or("no reason given")
            );
            return Ok(());
        }
        return Err(format!(
            "--rt-backend {} was asked for, and the adapter cannot do it ({}): this would be a \
             compute run, and its gates would say nothing of the hardware backend",
            backend_name(asked),
            choice.fallback.as_deref().unwrap_or("no reason given")
        ));
    }
    Ok(())
}

fn run_once(
    full: bool,
    run: u32,
    resolution: Resolution,
    flat_ambient: bool,
    script: &Script,
    limit_ms: f64,
    asked: Asked,
) -> Result<RunDone, Failure> {
    let failed = |step: &str, error: Box<dyn Error>| Failure {
        run,
        step: step.to_string(),
        message: error.to_string(),
    };
    let mut built = if full {
        build_full(&asked.hooks)
    } else {
        build_test(&asked.hooks)
    }
    .map_err(|e| failed("building the world", e))?;
    let d0 = built.setup.d0;
    let extra = built.extra.clone();
    let mut gpu = Offscreen::with_backend(resolution, built.world.scene(), asked.backend)
        .map_err(|e| failed("making the GPU context", e))?;
    let choice = gpu.rt().clone();
    // A run that was asked to be on the hardware backend and is not has gates that say nothing of
    // it: it stops here, with the reason, and the mode exits with an error (status 1).
    ran_as_asked(asked.backend, &choice, asked.may_fall_back)
        .map_err(|why| failed("making the GPU context", why.into()))?;
    // The first build is the world's, not the run's: the log is of what the run did.
    gpu.take_hardware_updates();
    gpu.set_flat_ambient(flat_ambient);
    // The flight times the player's frame, which has the denoiser (#55; the flat ambient of
    // before #54 had none).
    gpu.set_denoise(if flat_ambient {
        render::Denoise::Off
    } else {
        render::Denoise::Full
    });
    gpu.set_sharpening(if flat_ambient {
        0.0
    } else {
        render::SHARPENING
    });
    gpu.pin_gi_rays_to_machine();
    // The atmosphere measures the camera's height from the Planet's sea level.
    gpu.set_planet_radius(f64::from(if full {
        crate::tool_planet().radius
    } else {
        TEST_RADIUS
    }));
    // A growth is cut to what a buffer of this GPU may hold (see `Scene::set_buffer_limit`).
    built.world.set_scene_paging(gpu.scene_paging());
    // What the context has, not what the flag said (#236).
    let group_regions = gpu.hardware_grouping().describe();
    built.start_maker(&gpu);
    let mut gpu = OffscreenGpu::new(&mut gpu);
    let report = one_run(built, &mut gpu, script, limit_ms)
        .map_err(|stopped| failed(&stopped.step, stopped.error))?;
    let accel = choice.active.is_hardware().then(|| AccelSummary {
        group_regions: group_regions.clone(),
        ..AccelSummary::of(&gpu.accel)
    });
    Ok((report, d0, choice, accel, extra.map(|extra| extra.stats())))
}

/// Runs the real-time mode: `runs` runs of the paths, each on a world of its own and a GPU of its
/// own, at full size or (for `--short`) on the test Planet, and the report of them. A run that
/// stops ends the mode, and the report has the runs that finished and the error.
///
/// With `flat_ambient` Primary is drawn with the flat ambient of before #54 instead of the radiance
/// cache's GI (`--flat-ambient`): a baseline on the same build to read GI's cost against, which the
/// report's `planet` says. The gates are held as ever.
///
/// With `quick` it is the quick run (`--quick`, [`Script::quick`], #708).
#[allow(clippy::too_many_arguments)]
pub fn run(
    full: bool,
    runs: u32,
    resolution: Resolution,
    flat_ambient: bool,
    budgets: &StreamingBudgets,
    stream_slice: Option<Duration>,
    quick: bool,
    asked: Asked,
) -> RealTimeReport {
    let mut script = if full {
        Script::full()
    } else {
        Script::short()
    };
    if quick {
        script = script.quick();
    }
    if let Some(slice) = stream_slice {
        script.stream_slice = slice;
    }
    let mut reports = Vec::new();
    let mut accel = Vec::new();
    let mut choice = None;
    let mut d0 = 0.0;
    let mut failure = None;
    let mut extra = GenExtraTotals::default();
    for run in 1..=runs {
        eprintln!("real time: run {run} of {runs}");
        let began = Instant::now();
        match whole_run(
            full,
            run,
            resolution,
            flat_ambient,
            &script,
            budgets.frame_time_p99_ms,
            asked,
        ) {
            Ok((report, d, rt, summary, charged)) => {
                d0 = d;
                if let Some(charged) = charged {
                    extra.add(&charged);
                }
                eprintln!("real time: run {run} took {:.0?}", began.elapsed());
                reports.push(report);
                accel.push(summary);
                choice = Some(rt);
            }
            Err(f) => {
                eprintln!(
                    "real time: run {run} stopped at `{}` after {:.0?}: {}",
                    f.step,
                    began.elapsed(),
                    f.message
                );
                failure = Some(f);
                break;
            }
        }
    }
    let mut planet = if full {
        "full-size".to_string()
    } else {
        "test".to_string()
    };
    if flat_ambient {
        planet.push_str(", flat ambient");
    }
    if let Some(us) = asked.hooks.extra_us {
        planet.push_str(&format!(", +{us} µs a brick"));
    }
    let relief = asked.hooks.report(if full {
        crate::tool_planet().radius
    } else {
        TEST_RADIUS
    });
    if relief.stretched {
        planet.push_str(&format!(
            ", relief {} m peaks and {} m trenches",
            relief.peak_m, relief.trench_m
        ));
    }
    let rt = RtRealTime {
        requested: backend_name(choice.as_ref().map_or(asked.backend, |c| c.requested)).to_string(),
        active: backend_name(choice.as_ref().map_or(RtBackend::Compute, |c| c.active)).to_string(),
        fallback: choice.and_then(|c| c.fallback),
        accel,
        hw_group_regions: render::hw::process_grouping().describe(),
    };
    planet.push_str(&format!(", rays by {}", rt.active));
    let mut report = RealTimeReport::new(planet, d0, reports, budgets).with_rt(rt);
    // A quick run whose first run stopped has no run to say so, and its gates still judge nothing
    // of the whole set.
    if quick {
        report.quick = true;
        report.gates.leave_out_what_a_quick_run_cannot_judge();
    }
    report.gen_extra_us_asked = asked.hooks.extra_us.unwrap_or(0);
    report.gen_extra_us_measured = asked.hooks.extra_us.map(|_| extra.measured_us());
    report.gen_extra_bricks = asked.hooks.extra_us.map(|_| extra.bricks);
    report.relief = relief;
    hold_to_the_default_bias(full, &mut report);
    match failure {
        Some(failure) => report.failed(failure),
        None => report,
    }
}

/// The gates are budgeted for the default LOD bias. A full-size run of the default profile that
/// started coarser (a machine with under 9 GiB free) did not pass them at it: it is over, with a
/// name that says why, whatever else it measured. (The test Planet of `--short`, which CI runs,
/// does not take its bands from the machine's memory, so it is not held to this; nor is a run of a
/// constrained profile, which is for finding out what the low end does and says so.)
fn hold_to_the_default_bias(full: bool, report: &mut RealTimeReport) {
    if full && report.profile.bias_is_not_the_gates() {
        eprintln!(
            "real time: the client started at LOD bias {} on this machine ({} MiB free), not the {} that the gates are budgeted for: `starting_bias` is over. Run with --profile low-end to measure a constrained machine on purpose",
            report.profile.starting_bias,
            report.profile.found_memory_mib,
            report.profile.default_bias
        );
        report.gates.over.push("starting_bias");
    }
}

/// The name `--rt-backend` gives `backend`.
fn backend_name(backend: RtBackend) -> &'static str {
    match backend {
        RtBackend::Compute => "compute",
        RtBackend::Hardware => "hw",
        RtBackend::HardwareNearest => "hw-nearest",
    }
}

const MIB: f64 = 1024.0 * 1024.0;

/// [`PathReport::camera_soft_miss_per_second`]: the misses by second, with an entry for every
/// second that the path's frames began in (`last` is the start of the last of them).
fn misses_by_second(miss_seconds: &[u32], last: Option<Instant>, began: Instant) -> Vec<u32> {
    let mut seconds = miss_seconds.to_vec();
    if let Some(last) = last {
        let covered = last.saturating_duration_since(began).as_secs() as usize + 1;
        if seconds.len() < covered {
            seconds.resize(covered, 0);
        }
    }
    seconds
}

#[cfg(test)]
mod tests {
    use super::super::stream::Measured;
    use super::*;
    use brick_store::{Brick, BrickCoord, BrickStore, Material};

    const STONE: Material = Material(7);

    /// A tiny scene with no Planet: one stone brick, enough for a copy to have bytes.
    fn tiny_scene() -> Scene {
        let mut store = BrickStore::new();
        store.insert(BrickCoord([0, 0, 0]), Brick::solid(STONE));
        Scene::new(&store, None)
    }

    /// A tiny store, scene and camera with no Planet: a column of stone bricks with the camera high
    /// above it, looking down at the middle of its top brick.
    fn tiny_ground() -> (BrickStore, Scene, Camera) {
        const HEIGHT: i32 = 200;
        let mut store = BrickStore::new();
        for y in 0..HEIGHT {
            store.insert(BrickCoord([0, y, 0]), Brick::solid(STONE));
        }
        let scene = Scene::new(&store, None);
        // The voxel column (4, y, 4) runs through the middle of the bricks; its top face is at
        // HEIGHT * BRICK_SIZE. The camera is 1500 Voxels above it, far above the deepest crater
        // the allowance lets the test dig.
        let top = f64::from(HEIGHT * brick_store::BRICK_SIZE);
        let spawn = Camera::looking_at([4.5, top + 1500.0, 4.5], [4.5, 0.5, 4.5]);
        (store, scene, spawn)
    }

    fn report_at(lowered: bool, starting_bias: f64) -> RealTimeReport {
        let mut report = RealTimeReport::new("test".into(), 1.0, Vec::new(), &BUDGETS);
        report.profile.constrained = lowered;
        report.profile.lowered = lowered;
        report.profile.starting_bias = starting_bias;
        report.profile.default_bias = 1.0;
        report
    }

    #[test]
    fn a_full_size_run_of_the_default_profile_that_started_coarser_is_over_by_name() {
        // A machine with the room: the default bias, nothing over.
        let mut report = report_at(false, 1.0);
        hold_to_the_default_bias(true, &mut report);
        assert!(report.gates.over.is_empty(), "{:?}", report.gates.over);
        // Under 8 GiB free: coarser, and the gates were not passed at the bias they are for.
        let mut report = report_at(false, 1.2);
        hold_to_the_default_bias(true, &mut report);
        assert_eq!(report.gates.over, ["starting_bias"]);
        assert_eq!(exit_code(&report, false), EXIT_OVER_BUDGET);
        assert_eq!(exit_code(&report, true), 0, "--no-fail still says no");
        // A strong machine starts finer (#534): it drew more, so the gates it passed it passed.
        let mut report = report_at(false, 0.8);
        hold_to_the_default_bias(true, &mut report);
        assert!(report.gates.over.is_empty(), "{:?}", report.gates.over);
        // The smoke run on the test Planet (CI's lavapipe) and a run of a constrained profile are
        // not held to it, and the report says what the bias was.
        for (full, lowered) in [(false, false), (true, true), (false, true)] {
            let mut report = report_at(lowered, 1.35);
            hold_to_the_default_bias(full, &mut report);
            assert!(report.gates.over.is_empty(), "{full} {lowered}");
        }
    }

    #[test]
    fn only_fewer_threads_or_less_memory_exempt_a_run_from_the_default_bias() {
        let found = machine::Profile {
            threads: 8,
            memory: 6 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        };
        let lowered = |profile: machine::Profile| {
            profile.threads < found.threads || profile.memory < found.memory
        };
        let over = |profile: machine::Profile| {
            let mut report = report_at(lowered(profile), 1.15);
            report.profile.constrained = profile != found;
            hold_to_the_default_bias(true, &mut report);
            report.gates.over == ["starting_bias"]
        };
        // `--no-ray-queries`, `--video-memory-mib` and `BHAYANAK_RAY_QUERIES=0` change the profile
        // and not the machine: the run is still over.
        assert!(over(machine::Profile {
            ray_queries: false,
            ..found
        }));
        assert!(over(machine::Profile {
            video_memory: Some(2 * machine::GIB),
            ..found
        }));
        assert!(over(found));
        // Fewer threads or less memory is a smaller machine on purpose: exempt.
        assert!(!over(machine::Profile {
            threads: 4,
            ..found
        }));
        assert!(!over(machine::Profile {
            memory: 5 * machine::GIB,
            ..found
        }));
        assert!(!over(machine::Profile::LOW_END.limited_to(found)));
    }

    #[test]
    fn the_report_of_the_machine_says_the_profile_the_pinning_and_the_starting_bias() {
        let json = serde_json::to_value(ProfileReport::now()).unwrap();
        for key in [
            "threads",
            "memory_mib",
            "video_memory_mib",
            "ray_queries",
            "found_threads",
            "found_memory_mib",
            "constrained",
            "pinning",
            "pinned_cpus",
            "starting_bias",
            "default_bias",
            "speed_ramp_depth",
        ] {
            assert!(json.get(key).is_some(), "{key}");
        }
        assert_eq!(json["default_bias"], 1.0);
    }

    #[test]
    fn the_misses_by_second_cover_every_second_the_path_had() {
        let began = Instant::now();
        let at = |s: f64| Some(began + Duration::from_secs_f64(s));
        // A miss in the sixth second of a path of ten: the array is ten long, not six.
        let mut recorded = vec![0; 6];
        recorded[5] = 17;
        let by_second = misses_by_second(&recorded, at(9.99), began);
        assert_eq!(by_second, [0, 0, 0, 0, 0, 17, 0, 0, 0, 0]);
        // No miss at all: a zero for each second.
        assert_eq!(misses_by_second(&[], at(2.5), began), [0, 0, 0]);
        // A path with no frames has no seconds.
        assert!(misses_by_second(&[], None, began).is_empty());
    }

    const BUDGETS: StreamingBudgets = StreamingBudgets {
        frame_time_p99_ms: 16.7,
        frame_cpu_p99_ms: 8.0,
        holes: 0,
        scene_mib: 4096.0,
        low_end_scene_mib: 512.0,
        camera_soft_miss_frames: 0,
        scene_lag_d0_max: 8.0,
        spawn_ring_s: 2.0,
        time_to_control_s: 2.0,
        low_end_time_to_control_s: 6.0,
        low_end_spawn_ring_s: 5.0,
        low_end_process_ram_mib: 5120.0,
        settle_s: 30.0,
        gi_mean_ms: 1.5,
        gi_p99_ms: 3.0,
    };

    fn path(name: &'static str, frame_p99: f64, cpu_p99: f64, holes: u64) -> PathReport {
        PathReport {
            name,
            frames: 600,
            seconds: 10.0,
            frame_time: Spread {
                samples: 600,
                mean_ms: frame_p99 / 2.0,
                p95_ms: frame_p99 * 0.9,
                p99_ms: frame_p99,
                worst_ms: frame_p99 * 2.0,
            },
            frame_cpu: Spread {
                samples: 600,
                mean_ms: cpu_p99 / 2.0,
                p95_ms: cpu_p99 * 0.9,
                p99_ms: cpu_p99,
                worst_ms: cpu_p99 * 2.0,
            },
            frame_parts: FrameParts::default(),
            hardware: None,
            // A `gi` pass well inside its gate.
            gpu_passes: [(
                "gi".to_string(),
                Spread {
                    samples: 600,
                    mean_ms: 1.0,
                    p95_ms: 1.5,
                    p99_ms: 2.0,
                    worst_ms: 3.0,
                },
            )]
            .into(),
            frame_cycle: Spread::default(),
            sleep_overshoot: Spread::default(),
            frames_over_limit: 0,
            frames_over_limit_by_update: UpdateKinds::default(),
            slowest: vec![slow_frame(0, frame_p99 * 2.0)],
            slowest_cycles: Vec::new(),
            over_limit_at: Vec::new(),
            largest_updates: Vec::new(),
            scene_lag_voxels_max: 0.0,
            scene_lag_d0_max: 0.0,
            scene_lag_voxels_p99: 0.0,
            scene_lag_d0_p99: 0.0,
            scene_lag_d0_mean: 0.0,
            scene_used_peak_mib: 0.0,
            scene_follow_steps: 0,
            scene_budget_cuts: 0,
            scene_release_rebuilds: 0,
            release_frame_ms_max: 0.0,
            release_update_ms_max: 0.0,
            camera_soft_miss_per_second: Vec::new(),
            camera_soft_miss_lag_side: 0,
            camera_soft_miss_loader_side: 0,
            camera_soft_miss_by_level: Vec::new(),
            lag_over_floor_frames: 0,
            scene_used_end_mib: 0.0,
            scene_level_bricks_end: Vec::new(),
            upload: PathUpload::default(),
            soft_misses: Series::default(),
            soft_misses_per_frame: 0.0,
            camera_soft_miss_frames: 0,
            generated_bricks: 0,
            arrived_bricks: 0,
            loader_queue_max: 0,
            loader_queue_mean: 0.0,
            loader_latency: LoaderLatency::default(),
            loader_ahead_mean: 0.0,
            loader_ahead_max: 0,
            loader_frames_at_max_ahead: 0,
            by_second: Vec::new(),
            loader_generating_s: 0.0,
            loader_held_back_s: 0.0,
            stream_calls: 0,
            stream_slices_used: 0,
            publishes: 600,
            hole_publishes: 0,
            holes,
            holes_per_publish: 0.0,
            scene_thread: SceneThread::default(),
            scene_round_max_ms: 0.0,
            scene_update_max_ms: 0.0,
            cap_flips: 0,
            cap_flip_max_ms: 0.0,
            backlog_peak: 0,
            absorb_updates: 0,
            absorb_ms: 0.0,
            settle: None,
            still_cuts: None,
            held_to_guard_frames: None,
        }
    }

    /// A slow frame whose parts add up: 1 ms of recentre, 0.5 of update, 0.2 of encode, 0.1 of
    /// submit, the rest the wait.
    fn slow_frame(index: usize, time_ms: f64) -> SlowFrame {
        SlowFrame {
            index,
            at_ms: index as f64 * 16.7,
            time_ms,
            cpu_ms: 1.8,
            camera_ms: 0.0,
            recentre_ms: 1.0,
            update_ms: 0.5,
            update_write_ms: 0.4,
            update_flush_ms: 0.1,
            writes: 12,
            encode_ms: 0.2,
            submit_ms: 0.1,
            wait_ms: time_ms - 1.8,
            gpu_primary_ms: Some(1.0),
            gpu_upscale_ms: Some(0.5),
            gpu_total_ms: Some(1.6),
            wait_not_passes_ms: Some(time_ms - 1.8 - 1.6),
            other_ms: 0.0,
            after_ms: 0.0,
            after_lock_ms: 0.0,
            harness_ms: 0.0,
            between_ms: 0.0,
            before_ms: 0.1,
            sleep_asked_ms: 0.0,
            sleep_over_ms: 0.0,
            cycle_ms: time_ms,
            update: "patch",
            upload_bytes: 4096,
            patch_bytes: 4000,
            lengthen_ms: 0.0,
            grow_ms: 0.0,
            grown_bytes: 0,
            over_budget: None,
            hw_blas: None,
            hw_blas_urgent: None,
            hw_boxes: None,
            hw_submits: None,
            hw_created: None,
            hw_pool_grew: None,
            hw_tlas_made: None,
            hw_gpu_blas_ms: None,
            hw_gpu_tlas_ms: None,
            hw_gpu_gap_ms: None,
            hw_blocks_made: None,
            hw_reserved_grew: None,
            hw_scratch_bytes: None,
            hw_finish_ms: None,
            hw_submit_ms: None,
        }
    }

    fn measured() -> Measured {
        Measured {
            ring_bricks: 0,
            guard_bricks: 0,
            ring_refs_words: 0,
            ring_bricks_words: 0,
            guard_refs_words: 0,
            guard_bricks_words: 0,
            streamed: 0,
            streamed_at_start: 0,
            level_0_bricks_at_start: 0,
            level_0_bricks_when_complete: 0,
            bricks_per_d0_squared: 0.0,
            refs_per_brick: 0.0,
            words_per_brick: 0.0,
            words_per_guard_brick: 0.0,
            streamed_per_d0_squared: 0.0,
        }
    }

    /// A run that is within every gate, but for what `change` does to it.
    fn run_with(change: impl FnOnce(&mut RunReport)) -> RunReport {
        let mut run = RunReport {
            cold_start: ColdStart {
                world_map_s: Some(25.0),
                load_s: 6.0,
                spawn_ring_s: 1.0,
                guard_s: 0.2,
                guard_cells: 600,
                guard_cells_at_control: 30,
                time_to_control_s: 1.5,
                time_to_level_0_under_camera_s: 61.0,
                guard_complete_s: Some(20.0),
                fill_s: Some(200.0),
                far_ring_within_1_s: Some(40.0),
                far_ring_within_2_s: Some(20.0),
                near_complete_s: [Some(8.0); NEAR_RADII_M.len()],
                edit_during_fill: None,
                edit_during_fill_pending: 0,
            },
            paths: vec![
                path("cold start", 12.0, 5.0, 0),
                path("flight at 2 m", 11.0, 6.0, 0),
            ],
            scene_thread: SceneThread::default(),
            publishes: 12_000,
            hole_publishes: 0,
            holes: 0,
            holes_per_publish: 0.0,
            holes_cross_check: HolesCrossCheck {
                incremental: 0,
                full: 0,
                look_ms: 0.0,
            },
            edit_latency: Some(EditLatency {
                frames: 1,
                ms: 21.0,
                call_ms: 3.0,
            }),
            edit_not_made: None,
            memory: Memory {
                resident_peak_mib: Some(4000.0),
                whole_process_peak_mib: Some(5000.0),
                whole_process_commit_peak_mib: Some(5100.0),
                resident_peak_in: String::new(),
                whole_process_peak_in: String::new(),
                scene_used_peak_mib: 474.0,
                scene_used_peak_in: String::new(),
                scene_used_peak_level_bricks: Vec::new(),
                scene_reserved_mib: 560.0,
                device_blocks: None,
                device_reserved_mib: None,
                device_allocated_mib: None,
                device_empty_blocks: None,
                device_empty_mib: None,
                scene_gpu_peak_growth_mib: 600.0,
                scene_gpu_peak_rebuild_mib: 0.0,
                scene_host_peak_growth_mib: 600.0,
                store_peak_bricks: 20_000_000,
                store_limit_bricks: 23_000_000,
                breakdown: MemoryBreakdown::default(),
                note: None,
            },
            sizing: Some(Sizing::check(measured(), &Constants::of_the_client())),
            still_after_flight: StillAfterFlight {
                before_hold: BeforeHold {
                    lag_when_still_voxels: 0.0,
                    lag_when_held_voxels: 0.0,
                    waited_s: 0.0,
                    hit_cap: false,
                },
                hold_s: 3.0,
                cuts: StillCutsReport::default(),
                catch_up: Some(CatchUp {
                    seconds: 0.5,
                    settled: true,
                }),
                holes_after_catch_up: 0,
            },
            unpaced_control: path("unpaced control", 5.0, 3.0, 0),
            ground: GroundReport {
                spawn: SpawnGround {
                    direction: [0.0, 0.0, 1.0],
                    face: 4,
                    texel: [1024, 1024],
                    elevation_m: 60.0,
                    crystal_country: false,
                    rough: 0.5,
                },
                flights: Vec::new(),
            },
            quick: None,
        };
        change(&mut run);
        run
    }

    fn over(runs: &[RunReport]) -> Vec<&'static str> {
        gates(runs, &BUDGETS, false).over
    }

    #[test]
    fn a_run_within_every_gate_passes_with_status_0() {
        let report =
            RealTimeReport::new("full-size".into(), 1028.2, vec![run_with(|_| {})], &BUDGETS);
        assert!(report.gates.over.is_empty(), "{:?}", report.gates);
        assert_eq!(exit_code(&report, false), 0);
    }

    #[test]
    fn the_frame_time_gate_fires_alone_when_a_paths_p99_is_over_16_7_ms() {
        let slow = run_with(|r| r.paths[1].frame_time.p99_ms = 16.8);
        assert_eq!(over(std::slice::from_ref(&slow)), ["frame_time"]);
        // Up to the budget is within it.
        assert!(over(&[run_with(|r| r.paths[1].frame_time.p99_ms = 16.7)]).is_empty());
        let report = RealTimeReport::new("test".into(), 64.0, vec![slow], &BUDGETS);
        assert_eq!(exit_code(&report, false), 2);
        assert_eq!(exit_code(&report, true), 0, "--no-fail");
        assert_eq!(EXIT_OVER_BUDGET, 2);
    }

    #[test]
    fn the_frame_thread_cpu_gate_fires_alone_when_a_paths_p99_is_over_8_ms() {
        let slow = run_with(|r| r.paths[0].frame_cpu.p99_ms = 8.1);
        assert_eq!(over(std::slice::from_ref(&slow)), ["frame_cpu"]);
        assert!(over(&[run_with(|r| r.paths[0].frame_cpu.p99_ms = 8.0)]).is_empty());
        let report = RealTimeReport::new("test".into(), 64.0, vec![slow], &BUDGETS);
        assert_eq!(exit_code(&report, false), 2);
    }

    /// A run with `holes` found by the looks of the whole run, `in_a_path` of them in the path.
    fn holes_found(holes: u64, in_a_path: u64) -> RunReport {
        run_with(|r| {
            r.holes = holes;
            r.paths[1].holes = in_a_path;
        })
    }

    #[test]
    fn the_holes_gate_fires_alone_on_one_hole_in_any_path_of_any_run() {
        let hole = holes_found(1, 1);
        assert_eq!(over(std::slice::from_ref(&hole)), ["holes"]);
        // Three runs, one hole in the last: the holes are summed, and one is too many.
        assert_eq!(
            over(&[run_with(|_| {}), run_with(|_| {}), hole.clone()]),
            ["holes"]
        );
        let report = RealTimeReport::new("test".into(), 64.0, vec![hole], &BUDGETS);
        assert_eq!(exit_code(&report, false), 2);
        assert_eq!(exit_code(&report, true), 0, "--no-fail");
    }

    #[test]
    fn holes_found_outside_any_path_fire_the_gate_too() {
        // Between paths, while the loader catches up or at the sizing: the run's total has the
        // hole, and no path does.
        let outside = holes_found(1, 0);
        assert_eq!(outside.paths.iter().map(|p| p.holes).sum::<u64>(), 0);
        assert_eq!(over(std::slice::from_ref(&outside)), ["holes"]);
        let report = RealTimeReport::new("test".into(), 64.0, vec![outside], &BUDGETS);
        assert_eq!(report.gates.holes.worst, 1.0);
        assert_eq!(exit_code(&report, false), 2);
    }

    #[test]
    fn a_holes_gate_that_looked_at_nothing_has_not_passed() {
        // A run, or a path of one, with no publish at all: no check, so the gate is over, and the
        // report says how few publishes there were.
        let none_in_a_run = run_with(|r| r.publishes = 0);
        assert_eq!(over(std::slice::from_ref(&none_in_a_run)), ["holes"]);
        let g = gates(std::slice::from_ref(&none_in_a_run), &BUDGETS, false);
        assert_eq!(g.publishes_fewest_in_a_run, 0);
        assert_eq!(
            g.holes.worst, 0.0,
            "no hole was found, and the gate is over"
        );
        // A path that published nothing changed nothing: its scene is the one checked at the
        // publish before it, and the gate does not fail for it; the fewest publishes per path is
        // reported.
        let none_in_a_path = run_with(|r| r.paths[1].publishes = 0);
        assert!(over(std::slice::from_ref(&none_in_a_path)).is_empty());
        assert_eq!(
            gates(std::slice::from_ref(&none_in_a_path), &BUDGETS, false)
                .publishes_fewest_in_a_path,
            0
        );
        // One run of three that published nothing is enough.
        assert_eq!(
            over(&[run_with(|_| {}), none_in_a_run, run_with(|_| {})]),
            ["holes"]
        );
        // With a publish in the run, and no holes, it passes.
        let passing = RealTimeReport::new("test".into(), 64.0, vec![run_with(|_| {})], &BUDGETS);
        assert!(passing.gates.over.is_empty());
        assert_eq!(passing.gates.publishes_fewest_in_a_run, 12_000);
        assert_eq!(passing.gates.publishes_fewest_in_a_path, 600);
    }

    #[test]
    fn the_holes_gate_fires_when_the_end_cross_check_disagrees_or_finds_a_hole() {
        let differs = run_with(|r| {
            r.holes_cross_check = HolesCrossCheck {
                incremental: 0,
                full: 1,
                look_ms: 12.5,
            };
        });
        assert_eq!(over(std::slice::from_ref(&differs)), ["holes"]);
        let report = RealTimeReport::new("test".into(), 64.0, vec![differs], &BUDGETS);
        assert_eq!(report.gates.holes.worst, 1.0);
        assert_eq!(exit_code(&report, false), 2);
        // Both above 0 is a hole even when they agree.
        let both = run_with(|r| {
            r.holes_cross_check = HolesCrossCheck {
                incremental: 2,
                full: 2,
                look_ms: 3.0,
            };
        });
        assert_eq!(over(std::slice::from_ref(&both)), ["holes"]);
        // Equal and zero passes.
        let equal = run_with(|r| {
            r.holes_cross_check = HolesCrossCheck {
                incremental: 0,
                full: 0,
                look_ms: 1.0,
            };
        });
        assert!(over(std::slice::from_ref(&equal)).is_empty());
    }

    #[test]
    fn the_memory_gate_fires_alone_for_the_scene_over_its_budget_or_the_store_over_its_limit() {
        let scene = run_with(|r| r.memory.scene_used_peak_mib = 4096.5);
        assert_eq!(over(std::slice::from_ref(&scene)), ["memory"]);
        let store = run_with(|r| r.memory.store_peak_bricks = r.memory.store_limit_bricks + 1);
        assert_eq!(over(std::slice::from_ref(&store)), ["memory"]);
        // At the limit is within it, and the process's peak is reported, not gated.
        assert!(
            over(&[run_with(
                |r| r.memory.store_peak_bricks = r.memory.store_limit_bricks
            )])
            .is_empty()
        );
        // What the GPU reserves, and the process's memory, are reported and not gated.
        assert!(over(&[run_with(|r| r.memory.scene_reserved_mib = 1e6)]).is_empty());
        assert!(over(&[run_with(|r| r.memory.resident_peak_mib = Some(1e9))]).is_empty());
        assert!(over(&[run_with(|r| r.memory.whole_process_peak_mib = Some(1e9))]).is_empty());
        let report = RealTimeReport::new("test".into(), 64.0, vec![store], &BUDGETS);
        assert_eq!(exit_code(&report, false), 2);
    }

    #[test]
    fn the_process_ram_gate_fires_only_on_a_low_end_run_over_its_limit() {
        // A default-profile run reports its whole-process peak and is not held to the low-end gate.
        let run = run_with(|r| r.memory.whole_process_peak_mib = Some(6000.0));
        assert!(over(std::slice::from_ref(&run)).is_empty());
        // On the low end it is over when the whole-process peak is over the limit, and within at it.
        let mut budgets = BUDGETS;
        budgets.low_end_process_ram_mib = 5120.0;
        let over_gate = gates(std::slice::from_ref(&run), &budgets, true);
        assert_eq!(over_gate.over, ["process_ram"]);
        assert_eq!(over_gate.process_ram_mib.unwrap().worst, 6000.0);
        let within = run_with(|r| r.memory.whole_process_peak_mib = Some(5120.0));
        let at_limit = gates(std::slice::from_ref(&within), &budgets, true);
        assert!(at_limit.over.is_empty());
        assert!(
            at_limit.process_ram_target_mib.unwrap().over(),
            "above the 4608 target warns"
        );
        // Between the target and the gate it warns but is not over; at the target it does not warn.
        let target = run_with(|r| r.memory.whole_process_peak_mib = Some(4608.0));
        let at_target = gates(std::slice::from_ref(&target), &budgets, true);
        assert!(at_target.over.is_empty() && !at_target.process_ram_target_mib.unwrap().over());
        // No reported peak on a low-end run is over, as a gate that saw nothing has not passed.
        let none = run_with(|r| r.memory.whole_process_peak_mib = None);
        assert_eq!(
            gates(std::slice::from_ref(&none), &budgets, true).over,
            ["process_ram"]
        );
        // A tiny limit fails a low-end run at 5120.
        budgets.low_end_process_ram_mib = 1.0;
        let tiny = gates(&[within], &budgets, true);
        assert_eq!(tiny.over, ["process_ram"]);
    }

    #[test]
    fn the_gates_use_the_worst_of_the_runs_and_the_report_has_every_gate_at_it() {
        let runs = [
            run_with(|r| r.paths[1].frame_time.p99_ms = 9.0),
            run_with(|r| r.paths[1].frame_time.p99_ms = 20.0),
            run_with(|r| r.paths[1].frame_time.p99_ms = 10.0),
        ];
        let gates = gates(&runs, &BUDGETS, false);
        assert_eq!(gates.frame_time_p99_ms.worst, 20.0);
        assert_eq!(gates.over, ["frame_time"]);
    }

    /// A path of `name` with a soft miss in `frames` of its frames: the scene thread's count, and
    /// the camera's.
    fn soft_misses_in(run: &mut RunReport, name: &str, frames: usize) {
        let path = run.paths.iter_mut().find(|p| p.name == name).unwrap();
        path.soft_misses = Series {
            frames: 100,
            total: frames as u64 * 10,
            max: 10,
            frames_with: frames,
        };
    }

    fn camera_soft_misses_in(run: &mut RunReport, name: &str, frames: usize) {
        let path = run.paths.iter_mut().find(|p| p.name == name).unwrap();
        path.camera_soft_miss_frames = frames;
    }

    #[test]
    fn the_soft_miss_gate_fires_alone_for_one_frame_with_one_under_the_camera_on_a_flight() {
        let one = run_with(|r| camera_soft_misses_in(r, "flight at 2 m", 1));
        assert_eq!(over(std::slice::from_ref(&one)), ["soft_misses"]);
        // Frames are summed over the flights, and the worst run is the one that counts.
        let report = RealTimeReport::new("test".into(), 64.0, vec![one], &BUDGETS);
        assert_eq!(report.gates.camera_soft_miss_frames.worst, 1.0);
        assert_eq!(exit_code(&report, false), 2);
        // The cold start and the stop are not flights: they fill and refine, and have soft misses.
        let cold = run_with(|r| camera_soft_misses_in(r, "cold start", 9000));
        assert!(over(&[cold]).is_empty());
    }

    #[test]
    fn the_scene_threads_own_soft_misses_are_reported_and_not_gated() {
        let run = run_with(|r| soft_misses_in(r, "flight at 2 m", 482));
        assert!(over(std::slice::from_ref(&run)).is_empty());
        let report = RealTimeReport::new("test".into(), 64.0, vec![run], &BUDGETS);
        assert_eq!(report.gates.scene_soft_miss_frames, 482);
        assert_eq!(report.gates.camera_soft_miss_frames.worst, 0.0);
        assert_eq!(exit_code(&report, false), 0);
    }

    #[test]
    fn the_scene_lag_gate_fires_alone_for_a_flight_that_lags_over_its_limit() {
        let lag = |name: &str, d0: f64| {
            run_with(|r| {
                let path = r.paths.iter_mut().find(|p| p.name == name).unwrap();
                path.scene_lag_d0_max = d0;
            })
        };
        assert_eq!(over(&[lag("flight at 2 m", 8.01)]), ["scene_lag"]);
        assert!(over(&[lag("flight at 2 m", 8.0)]).is_empty());
        // Not a flight: the cold start has no camera to lag.
        assert!(over(&[lag("cold start", 50.0)]).is_empty());
        let report = RealTimeReport::new(
            "test".into(),
            64.0,
            vec![lag("flight at 2 m", 9.2)],
            &BUDGETS,
        );
        assert_eq!(report.gates.scene_lag_d0_max.worst, 9.2);
        assert_eq!(exit_code(&report, false), 2);
    }

    #[test]
    fn the_spawn_ring_gate_fires_alone_for_a_ring_over_its_limit() {
        let slow = run_with(|r| r.cold_start.spawn_ring_s = 2.01);
        assert_eq!(over(std::slice::from_ref(&slow)), ["spawn_ring"]);
        assert!(over(&[run_with(|r| r.cold_start.spawn_ring_s = 2.0)]).is_empty());
        // The Guard's visible part after the ring is in the time to control, not in this.
        assert!(over(&[run_with(|r| r.cold_start.guard_s = 1.0)]).is_empty());
    }

    #[test]
    fn a_low_end_run_is_held_to_its_own_spawn_ring_and_the_others_to_the_ring_of_the_4090() {
        let runs = [run_with(|r| r.cold_start.spawn_ring_s = 4.0)];
        let (default, low) = (gates(&runs, &BUDGETS, false), gates(&runs, &BUDGETS, true));
        // The limits are the budgets' own: 2 s for the default profile, 5 s for the low end.
        assert_eq!(default.spawn_ring_s.limit, BUDGETS.spawn_ring_s);
        assert_eq!(low.spawn_ring_s.limit, BUDGETS.low_end_spawn_ring_s);
        assert_ne!(default.spawn_ring_s.limit, low.spawn_ring_s.limit);
        assert_eq!(default.spawn_ring_s.worst, low.spawn_ring_s.worst);
        // 4 s is over the one and within the other, and 5.01 s is over both.
        assert_eq!(default.over, ["spawn_ring"]);
        assert!(low.over.is_empty());
        let slower = [run_with(|r| r.cold_start.spawn_ring_s = 5.01)];
        assert_eq!(gates(&slower, &BUDGETS, true).over, ["spawn_ring"]);
    }

    #[test]
    fn a_low_end_run_is_held_to_its_own_scene_limit() {
        let runs = [run_with(|r| r.memory.scene_used_peak_mib = 1024.0)];
        let (default, low) = (gates(&runs, &BUDGETS, false), gates(&runs, &BUDGETS, true));
        // The limits are the budgets' own: 4096 MiB for the default profile, 512 for the low end.
        assert_eq!(default.scene_mib.unwrap().limit, BUDGETS.scene_mib);
        assert_eq!(low.scene_mib.unwrap().limit, BUDGETS.low_end_scene_mib);
        assert_ne!(
            default.scene_mib.unwrap().limit,
            low.scene_mib.unwrap().limit
        );
        assert_eq!(
            default.scene_mib.unwrap().worst,
            low.scene_mib.unwrap().worst
        );
        // 1024 MiB is within the one and over the other, and 4096.5 is over both.
        assert!(default.over.is_empty());
        assert_eq!(low.over, ["memory"]);
        let larger = [run_with(|r| {
            r.memory.scene_used_peak_mib = BUDGETS.scene_mib + 0.5;
        })];
        assert_eq!(gates(&larger, &BUDGETS, false).over, ["memory"]);
    }

    #[test]
    fn a_low_end_run_is_held_to_its_own_time_to_control_and_to_nothing_else_looser() {
        let slow = run_with(|r| {
            r.cold_start.time_to_control_s = 3.0;
            r.cold_start.spawn_ring_s = 2.5;
            r.paths[0].frame_time.p99_ms = 20.0;
        });
        let runs = std::slice::from_ref(&slow);
        // On the default profile 3 s is over 2 s; on the low end it is within 6 s. The ring's limit,
        // the frame gate and the rest do not move.
        let default = gates(runs, &BUDGETS, false);
        let low = gates(runs, &BUDGETS, true);
        assert_eq!(default.time_to_control_s.limit, 2.0);
        assert_eq!(low.time_to_control_s.limit, 6.0);
        assert!(default.over.contains(&"time_to_control"));
        assert!(!low.over.contains(&"time_to_control"));
        assert!(low.over.contains(&"frame_time"));
        // The ring of 2.5 s is over 2 s on the default profile and within 5 s on the low end.
        assert!(default.over.contains(&"spawn_ring"));
        assert!(!low.over.contains(&"spawn_ring"));
        // And over the low end's limit it fires.
        let slower = run_with(|r| r.cold_start.time_to_control_s = 6.01);
        assert!(
            gates(&[slower], &BUDGETS, true)
                .over
                .contains(&"time_to_control")
        );
    }

    #[test]
    fn the_time_to_control_gate_fires_alone_for_a_load_to_the_window_over_its_limit() {
        let slow = run_with(|r| r.cold_start.time_to_control_s = 2.01);
        assert_eq!(over(std::slice::from_ref(&slow)), ["time_to_control"]);
        assert!(over(&[run_with(|r| r.cold_start.time_to_control_s = 2.0)]).is_empty());
        // The rest of the cold start is reported, not gated.
        assert!(
            over(&[run_with(|r| {
                r.cold_start.load_s = 600.0;
                r.cold_start.time_to_level_0_under_camera_s = 600.0;
            })])
            .is_empty()
        );
    }

    #[test]
    fn the_gi_gate_fires_alone_for_a_pass_over_its_mean_or_its_p99_or_with_no_times() {
        let gi = |mean_ms: f64, p99_ms: f64| {
            run_with(|r| {
                for p in &mut r.paths {
                    p.gpu_passes.insert(
                        "gi".to_string(),
                        Spread {
                            samples: 600,
                            mean_ms,
                            p95_ms: p99_ms * 0.9,
                            p99_ms,
                            worst_ms: p99_ms * 2.0,
                        },
                    );
                }
            })
        };
        assert!(over(&[gi(1.5, 3.0)]).is_empty());
        assert_eq!(over(&[gi(1.51, 2.0)]), ["gi"]);
        assert_eq!(over(&[gi(1.0, 3.01)]), ["gi"]);
        // The worst path counts, and the worst run.
        let mut one_path = gi(1.0, 2.0);
        one_path.paths[1]
            .gpu_passes
            .get_mut("gi")
            .expect("a gi pass")
            .mean_ms = 4.6;
        assert_eq!(over(&[gi(1.0, 2.0), one_path]), ["gi"]);
        // A run with no pass times looked at nothing: over.
        let untimed = run_with(|r| r.paths.iter_mut().for_each(|p| p.gpu_passes.clear()));
        assert_eq!(over(&[untimed]), ["gi"]);
    }

    #[test]
    fn the_settle_gate_fires_alone_for_a_stop_that_takes_longer_than_its_limit_or_never_settles() {
        let settle = |seconds: f64, settled: bool| {
            run_with(|r| {
                let flight = r
                    .paths
                    .iter_mut()
                    .find(|p| p.name == "flight at 2 m")
                    .unwrap();
                flight.settle = Some(Settle {
                    seconds,
                    settled,
                    walk_s: seconds / 3.0,
                    reband_s: seconds / 3.0,
                    fill_s: seconds / 3.0,
                });
            })
        };
        assert_eq!(over(&[settle(30.1, true)]), ["settle"]);
        assert!(over(&[settle(30.0, true)]).is_empty());
        // At the cap: over whatever the limit is.
        assert_eq!(over(&[settle(20.0, false)]), ["settle"]);
        // Reported, and not gated, for any other path: those have no settle.
        let report = RealTimeReport::new("test".into(), 64.0, vec![settle(31.0, true)], &BUDGETS);
        assert_eq!(report.gates.settle_s.unwrap().worst, 31.0);
        assert_eq!(exit_code(&report, false), 2);
    }

    #[test]
    fn the_least_and_the_most_of_every_number_over_the_runs_are_in_the_report() {
        let runs = vec![
            run_with(|r| {
                r.paths[1].frame_time.p99_ms = 9.0;
                r.paths[1].holes = 0;
                r.memory.scene_used_peak_mib = 470.0;
            }),
            run_with(|r| {
                r.paths[1].frame_time.p99_ms = 12.5;
                r.paths[1].holes = 0;
                r.memory.scene_used_peak_mib = 480.0;
            }),
            run_with(|r| {
                r.paths[1].frame_time.p99_ms = 7.0;
                r.paths[1].holes = 0;
                r.memory.scene_used_peak_mib = 475.0;
            }),
        ];
        let report = RealTimeReport::new("full-size".into(), 1028.2, runs, &BUDGETS);
        let p99 = |v: &Value| v["paths"][1]["frame_time"]["p99_ms"].as_f64().unwrap();
        assert_eq!((p99(&report.min), p99(&report.max)), (7.0, 12.5));
        assert_eq!(report.min["memory"]["scene_used_peak_mib"], 470.0);
        assert_eq!(report.max["memory"]["scene_used_peak_mib"], 480.0);
        // Integers stay integers, and what the runs agree on is kept.
        assert_eq!(report.max["paths"][1]["frames"], 600);
        assert_eq!(report.min["paths"][1]["name"], "flight at 2 m");
        // The min and the max have the shape of a run, so a field added to a run is in them.
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        let run = serde_json::to_value(&report.runs[0]).unwrap();
        assert_eq!(keys(&report.min), keys(&run));
        assert_eq!(keys(&report.max), keys(&run));
    }

    #[test]
    fn a_flag_is_the_all_and_the_any_of_the_runs_and_a_word_is_kept_only_if_they_agree() {
        use serde_json::json;
        let one =
            json!({"over": false, "settled": true, "name": "a", "note": "x", "n": 1, "gone": null});
        let two =
            json!({"over": true, "settled": false, "name": "a", "note": "y", "n": 3, "gone": null});
        let (least, most) = envelope(&[&one, &two]);
        // A flag that says "over" says it for the worst run, whichever run it was.
        assert_eq!(
            (&least["over"], &most["over"]),
            (&json!(false), &json!(true))
        );
        assert_eq!(
            (&least["settled"], &most["settled"]),
            (&json!(false), &json!(true))
        );
        assert_eq!((&least["name"], &most["name"]), (&json!("a"), &json!("a")));
        // Runs that disagree on a word do not make one of theirs the report's.
        assert_eq!(
            (&least["note"], &most["note"]),
            (&json!(null), &json!(null))
        );
        assert_eq!((&least["n"], &most["n"]), (&json!(1), &json!(3)));
        let (least, most) = envelope(&[&two, &two]);
        assert_eq!(
            (&least["over"], &most["over"]),
            (&json!(true), &json!(true))
        );
        // The sizing's own checks are in the runs, and a check that one run is over is over in the max.
        let over_in_run_2 = {
            let mut run = serde_json::to_value(run_with(|_| {})).unwrap();
            run["sizing"]["checks"][0]["over"] = json!(true);
            run
        };
        let fine = serde_json::to_value(run_with(|_| {})).unwrap();
        let (least, most) = envelope(&[&fine, &over_in_run_2]);
        assert_eq!(least["sizing"]["checks"][0]["over"], false);
        assert_eq!(most["sizing"]["checks"][0]["over"], true);
    }

    #[test]
    fn a_report_of_a_run_that_stopped_has_the_runs_that_finished_and_the_error_and_exits_1() {
        let stopped = Failure {
            run: 3,
            step: "flight at 50 m".into(),
            message: "the loader has not caught up after 1200s".into(),
        };
        let report = RealTimeReport::new(
            "full-size".into(),
            1028.2,
            vec![run_with(|_| {}), run_with(|_| {})],
            &BUDGETS,
        )
        .failed(stopped.clone());
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["runs"].as_array().unwrap().len(), 2);
        assert_eq!(json["error"]["run"], 3);
        assert_eq!(json["error"]["step"], "flight at 50 m");
        assert!(
            json["error"]["message"]
                .as_str()
                .unwrap()
                .contains("caught up")
        );
        // The min and the max are of the runs that finished.
        assert_eq!(json["min"]["paths"][0]["name"], "cold start");
        // An error is status 1 whatever the gates say, and `--no-fail` does not hide it, and a
        // gate that is over is status 2 and not an error.
        assert_eq!(exit_code(&report, false), 1);
        assert_eq!(exit_code(&report, true), 1);
        let slow = run_with(|r| r.paths[1].frame_time.p99_ms = 20.0);
        let over_only = RealTimeReport::new("test".into(), 64.0, vec![slow], &BUDGETS);
        assert_eq!(exit_code(&over_only, false), 2);
        assert!(serde_json::to_value(&over_only).unwrap()["error"].is_null());
        // No run finished at all: still a report, with no min and max, and the same status.
        let none =
            RealTimeReport::new("full-size".into(), 0.0, Vec::new(), &BUDGETS).failed(stopped);
        let json = serde_json::to_value(&none).unwrap();
        assert!(json["min"].is_null() && json["max"].is_null());
        assert_eq!(exit_code(&none, false), 1);
        assert!(
            none.gates.over.is_empty(),
            "no run is not a run that failed a gate"
        );
    }

    #[test]
    fn the_report_serialises_to_the_documented_shape() {
        let report =
            RealTimeReport::new("full-size".into(), 1028.2, vec![run_with(|_| {})], &BUDGETS);
        let json = serde_json::to_value(&report).unwrap();
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(
            keys(&json),
            [
                "d0",
                "deterministic",
                "error",
                "gates",
                "gen_extra_bricks",
                "gen_extra_us_asked",
                "gen_extra_us_measured",
                "max",
                "min",
                "mode",
                "planet",
                "relief",
                "rt",
                "runs"
            ]
        );
        // No hook (#242): nothing asked, nothing measured, and the map's own 8 km and 4 km (#287).
        assert_eq!(json["gen_extra_us_asked"], 0);
        assert!(json["gen_extra_us_measured"].is_null() && json["gen_extra_bricks"].is_null());
        assert_eq!(
            keys(&json["relief"]),
            [
                "column_m",
                "interior_below_sea_m",
                "max_radius_above_sea_m",
                "peak_m",
                "stretched",
                "trench_m"
            ]
        );
        assert_eq!(json["relief"]["stretched"], false);
        assert_eq!(json["relief"]["peak_m"], 8000.0);
        assert_eq!(json["relief"]["trench_m"], 4000.0);
        assert_eq!(json["relief"]["column_m"], 12000.0);
        // No ray backend was asked for (#236): `rt` is null until `with_rt` says which ran.
        assert!(json["rt"].is_null());
        assert_eq!(json["mode"], "real-time");
        assert_eq!(json["deterministic"], false);
        assert!(json["error"].is_null());
        assert_eq!(
            keys(&json["runs"][0]),
            [
                "cold_start",
                "edit_latency",
                "edit_not_made",
                "ground",
                "hole_publishes",
                "holes",
                "holes_cross_check",
                "holes_per_publish",
                "memory",
                "paths",
                "publishes",
                "scene_thread",
                "sizing",
                "still_after_flight",
                "unpaced_control"
            ]
        );
        assert_eq!(
            keys(&json["runs"][0]["edit_latency"]),
            ["call_ms", "frames", "ms"]
        );
        assert_eq!(
            keys(&json["runs"][0]["holes_cross_check"]),
            ["full", "incremental", "look_ms"]
        );
        assert_eq!(
            keys(&json["runs"][0]["memory"]),
            [
                "breakdown",
                "device_allocated_mib",
                "device_blocks",
                "device_empty_blocks",
                "device_empty_mib",
                "device_reserved_mib",
                "resident_peak_in",
                "resident_peak_mib",
                "scene_gpu_peak_growth_mib",
                "scene_gpu_peak_rebuild_mib",
                "scene_host_peak_growth_mib",
                "scene_reserved_mib",
                "scene_used_peak_in",
                "scene_used_peak_level_bricks",
                "scene_used_peak_mib",
                "store_limit_bricks",
                "store_peak_bricks",
                "whole_process_commit_peak_mib",
                "whole_process_peak_in",
                "whole_process_peak_mib"
            ]
        );
        assert_eq!(
            keys(&json["runs"][0]["paths"][0]),
            [
                "absorb_ms",
                "absorb_updates",
                "arrived_bricks",
                "backlog_peak",
                "by_second",
                "camera_soft_miss_by_level",
                "camera_soft_miss_frames",
                "camera_soft_miss_lag_side",
                "camera_soft_miss_loader_side",
                "camera_soft_miss_per_second",
                "cap_flip_max_ms",
                "cap_flips",
                "frame_cpu",
                "frame_cycle",
                "frame_parts",
                "frame_time",
                "frames",
                "frames_over_limit",
                "frames_over_limit_by_update",
                "generated_bricks",
                "gpu_passes",
                "hardware",
                "hole_publishes",
                "holes",
                "holes_per_publish",
                "lag_over_floor_frames",
                "largest_updates",
                "loader_ahead_max",
                "loader_ahead_mean",
                "loader_frames_at_max_ahead",
                "loader_generating_s",
                "loader_held_back_s",
                "loader_latency",
                "loader_queue_max",
                "loader_queue_mean",
                "name",
                "over_limit_at",
                "publishes",
                "release_frame_ms_max",
                "release_update_ms_max",
                "scene_budget_cuts",
                "scene_follow_steps",
                "scene_lag_d0_max",
                "scene_lag_d0_mean",
                "scene_lag_d0_p99",
                "scene_lag_voxels_max",
                "scene_lag_voxels_p99",
                "scene_level_bricks_end",
                "scene_release_rebuilds",
                "scene_round_max_ms",
                "scene_thread",
                "scene_update_max_ms",
                "scene_used_end_mib",
                "scene_used_peak_mib",
                "seconds",
                "settle",
                "sleep_overshoot",
                "slowest",
                "slowest_cycles",
                "soft_misses",
                "soft_misses_per_frame",
                "still_cuts",
                "stream_calls",
                "stream_slices_used",
                "upload"
            ]
        );
        assert_eq!(
            keys(&json["runs"][0]["paths"][0]["frame_parts"]),
            [
                "encode",
                "gpu_total",
                "recentre",
                "submit",
                "update",
                "wait",
                "wait_not_passes"
            ]
        );
        assert_eq!(
            keys(&json["runs"][0]["paths"][0]["upload"]),
            [
                "bytes_max",
                "bytes_p99",
                "cut_frames",
                "grow_ms_max",
                "grown_bytes",
                "growth_frames",
                "lengthen_ms_max",
                "longest_backlog_frames",
                "longest_backlog_ms",
                "over_budget",
                "time",
                "updates",
                "writes_max",
                "writes_p99"
            ]
        );
        assert_eq!(
            keys(&json["runs"][0]["paths"][0]["slowest"][0]),
            [
                "after_lock_ms",
                "after_ms",
                "at_ms",
                "before_ms",
                "between_ms",
                "camera_ms",
                "cpu_ms",
                "cycle_ms",
                "encode_ms",
                "gpu_primary_ms",
                "gpu_total_ms",
                "gpu_upscale_ms",
                "grow_ms",
                "grown_bytes",
                "harness_ms",
                "hw_blas",
                "hw_blas_urgent",
                "hw_blocks_made",
                "hw_boxes",
                "hw_created",
                "hw_finish_ms",
                "hw_gpu_blas_ms",
                "hw_gpu_gap_ms",
                "hw_gpu_tlas_ms",
                "hw_pool_grew",
                "hw_reserved_grew",
                "hw_scratch_bytes",
                "hw_submit_ms",
                "hw_submits",
                "hw_tlas_made",
                "index",
                "lengthen_ms",
                "other_ms",
                "over_budget",
                "patch_bytes",
                "recentre_ms",
                "sleep_asked_ms",
                "sleep_over_ms",
                "submit_ms",
                "time_ms",
                "update",
                "update_flush_ms",
                "update_ms",
                "update_write_ms",
                "upload_bytes",
                "wait_ms",
                "wait_not_passes_ms",
                "writes"
            ]
        );
        assert_eq!(
            keys(&json["runs"][0]["paths"][0]["frames_over_limit_by_update"]),
            ["none", "patch", "rebuild"]
        );
        assert_eq!(
            keys(&json["runs"][0]["paths"][0]["upload"]["over_budget"]),
            ["bands", "edit", "frames", "growth", "jump", "operation"]
        );
        assert_eq!(
            keys(&json["runs"][0]["paths"][0]["scene_thread"]),
            [
                "coarse_ms",
                "evict_ms",
                "far_ring_ms",
                "follow_ms",
                "hole_scan_ms",
                "hole_scan_share",
                "pack_arrive_ms",
                "pack_hold_ms",
                "pack_ms",
                "pack_receive_ms",
                "pack_request_ms",
                "pack_select_ms",
                "pack_take_ms",
                "reband_ms",
                "release_ms",
                "upload_ms"
            ]
        );
        assert_eq!(
            keys(&json["runs"][0]["cold_start"]),
            [
                "edit_during_fill",
                "edit_during_fill_pending",
                "far_ring_within_1_s",
                "far_ring_within_2_s",
                "fill_s",
                "guard_cells",
                "guard_cells_at_control",
                "guard_complete_s",
                "guard_s",
                "load_s",
                "near_complete_s",
                "spawn_ring_s",
                "time_to_control_s",
                "time_to_level_0_under_camera_s",
                "world_map_s"
            ]
        );
        assert_eq!(
            keys(&json["gates"]),
            [
                "camera_soft_miss_frames",
                "frame_cpu_p99_ms",
                "frame_time_p99_ms",
                "gi_mean_ms",
                "gi_p99_ms",
                "gi_paths_timed",
                "holes",
                "over",
                "process_ram_mib",
                "process_ram_target_mib",
                "publishes_fewest_in_a_path",
                "publishes_fewest_in_a_run",
                "scene_lag_d0_max",
                "scene_mib",
                "scene_soft_miss_frames",
                "settle_s",
                "spawn_ring_s",
                "store_bricks",
                "time_to_control_s"
            ]
        );
    }

    /// A run as a quick run (#708) leaves it, within every gate but for what `change` does to it:
    /// nothing that needs the whole set was measured.
    fn quick_run(change: impl FnOnce(&mut RunReport)) -> RunReport {
        run_with(|r| {
            r.quick = Some(QuickReport {
                near_radius_m: QUICK_NEAR_RADIUS_M,
                wait_limit_s: QUICK_WAIT.as_secs_f64(),
                loader_pending_at_first_path: 1000,
                waits: vec![BetweenWait {
                    after: "the cold start",
                    seconds: 3.0,
                    ended: WaitEnded::NearGroundIn,
                }],
            });
            r.cold_start.guard_complete_s = None;
            r.cold_start.fill_s = None;
            r.memory.note = Some(SET_NOT_COMPLETE);
            r.sizing = None;
            r.still_after_flight.catch_up = None;
            change(r);
        })
    }

    #[test]
    fn a_quick_run_is_over_on_one_hole_and_when_nothing_was_published() {
        let passing = RealTimeReport::new("test".into(), 64.0, vec![quick_run(|_| {})], &BUDGETS);
        assert!(passing.gates.over.is_empty(), "{:?}", passing.gates);
        assert_eq!(exit_code(&passing, false), 0);
        for bad in [
            quick_run(|r| r.holes = 1),
            quick_run(|r| r.publishes = 0),
            quick_run(|r| r.holes_cross_check.full = 1),
        ] {
            let report = RealTimeReport::new("test".into(), 64.0, vec![bad], &BUDGETS);
            assert_eq!(report.gates.over, ["holes"]);
            assert_eq!(exit_code(&report, false), EXIT_OVER_BUDGET);
        }
        // The frame's gates read what the paths measured, as in a full run.
        let slow = quick_run(|r| r.paths[1].frame_time.p99_ms = 16.8);
        assert_eq!(over(std::slice::from_ref(&slow)), ["frame_time"]);
    }

    #[test]
    fn a_quick_runs_memory_and_settle_are_not_measured_however_far_over_their_limits() {
        // Everything that a full run would be over for.
        let run = quick_run(|r| {
            r.memory.scene_used_peak_mib = 1e9;
            r.memory.store_peak_bricks = r.memory.store_limit_bricks + 1;
            r.memory.whole_process_peak_mib = Some(1e9);
            r.paths[1].settle = Some(Settle {
                seconds: 1e9,
                settled: false,
                walk_s: 1e9,
                reband_s: 0.0,
                fill_s: 0.0,
            });
        });
        let low_end = gates(std::slice::from_ref(&run), &BUDGETS, true);
        assert!(low_end.over.is_empty(), "{:?}", low_end.over);
        assert_eq!(low_end.not_measured, NOT_MEASURED_IN_QUICK);
        let report = RealTimeReport::new("test".into(), 64.0, vec![run], &BUDGETS);
        assert!(report.quick);
        assert!(report.gates.over.is_empty(), "{:?}", report.gates.over);
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["quick"], true);
        for gate in [
            "scene_mib",
            "store_bricks",
            "process_ram_mib",
            "process_ram_target_mib",
            "settle_s",
        ] {
            // Null, which no reader takes for a pass as it would a 0.
            assert!(json["gates"][gate].is_null(), "{gate}: {}", json["gates"]);
        }
        let listed = json["gates"]["not_measured"].as_array().unwrap();
        assert!(
            listed.iter().any(|n| n == "process_ram") && listed.iter().any(|n| n == "sizing"),
            "{listed:?}"
        );
        let run = &json["runs"][0];
        assert!(run["sizing"].is_null() && run["still_after_flight"]["catch_up"].is_null());
        assert!(run["cold_start"]["fill_s"].is_null());
        assert!(run["cold_start"]["guard_complete_s"].is_null());
        assert_eq!(run["memory"]["note"], SET_NOT_COMPLETE);
        assert_eq!(run["quick"]["waits"][0]["ended"], "near ground in");
        assert_eq!(
            serde_json::to_value(WaitEnded::Limit).unwrap(),
            serde_json::json!("limit")
        );
    }

    #[test]
    fn a_full_runs_report_has_every_gate_with_its_value_and_nothing_of_the_quick_run() {
        let report = RealTimeReport::new("test".into(), 64.0, vec![run_with(|_| {})], &BUDGETS);
        let json = serde_json::to_value(&report).unwrap();
        assert!(json.get("quick").is_none() && json["gates"].get("not_measured").is_none());
        for gate in [
            "scene_mib",
            "store_bricks",
            "process_ram_mib",
            "process_ram_target_mib",
            "settle_s",
        ] {
            assert!(json["gates"][gate]["worst"].is_number(), "{gate}");
        }
        let run = &json["runs"][0];
        assert!(run.get("quick").is_none() && run["memory"].get("note").is_none());
        assert!(run["paths"][0].get("held_to_guard_frames").is_none());
        assert_eq!(run["cold_start"]["fill_s"], 200.0);
        assert_eq!(run["cold_start"]["guard_complete_s"], 20.0);
        assert_eq!(run["still_after_flight"]["catch_up"]["seconds"], 0.5);
    }

    #[test]
    fn the_load_measure_that_looks_waits_for_the_view_then_for_what_is_behind() {
        let mut looking = Looking::new(LoadLook::Ahead);
        for (at, &m) in NEAR_RADII_M.iter().enumerate() {
            assert_eq!(looking.radius(), Some(m));
            assert!(!looking.done(1e9), "the view is not complete at {m} m");
            assert!(!looking.complete(at as f64 + 10.0), "no turn was asked for");
        }
        assert_eq!(looking.radius(), None);
        // The view took 15 s, so the run goes on for 30 s in all.
        assert!(!looking.done(29.0));
        assert!(looking.done(30.0));
    }

    #[test]
    fn the_load_measure_can_turn_round_at_a_time_whatever_is_complete() {
        let mut looking = Looking::new(LoadLook::TurnAt(60));
        assert!(!looking.complete(10.0), "25 m, and no turn for it");
        assert!(!looking.turns_at(59.9));
        assert!(looking.turns_at(60.2));
        assert!(!looking.turns_at(61.0), "only once");
        assert_eq!(looking.radius(), Some(NEAR_RADII_M[0]));
        assert!(!looking.complete(61.2));
        assert_eq!(looking.after_s[0], Some(61.2 - 60.2));
        assert_eq!(looking.view_s[..2], [Some(10.0), None]);
        assert!(!Looking::new(LoadLook::ThenTurn).turns_at(1e9));
    }

    #[test]
    fn the_load_measure_that_turns_round_times_the_new_view_from_the_turn() {
        let mut looking = Looking::new(LoadLook::ThenTurn);
        let mut at = 10.0;
        while looking.radius() != Some(TURN_AT_M) {
            assert!(!looking.complete(at));
            at += 1.0;
        }
        assert!(looking.complete(20.0), "the view to 200 m is complete");
        for (seconds, &m) in [2.0, 3.0, 4.0].into_iter().zip(&NEAR_RADII_M) {
            assert_eq!(looking.radius(), Some(m));
            assert!(!looking.done(1e9));
            assert!(!looking.complete(20.0 + seconds));
        }
        assert!(looking.done(24.0));
        assert_eq!(looking.after_s, [Some(2.0), Some(3.0), Some(4.0)]);
        let lines = looking.report("spawn").join("\n");
        assert!(lines.contains("turned round at 20.00 s"), "{lines}");
        assert!(
            lines.contains("200 m 20.00 s") && !lines.contains("400 m"),
            "{lines}"
        );
    }

    #[test]
    fn the_quick_script_is_the_full_one_with_a_limit_of_60_s_on_its_waits() {
        for full in [Script::full(), Script::short()] {
            assert_eq!(full.quick, None);
            let quick = full.quick();
            assert_eq!(quick.quick, Some(Duration::from_secs(60)));
            let but_for_that = Script {
                quick: None,
                ..quick
            };
            assert_eq!(format!("{but_for_that:?}"), format!("{full:?}"));
        }
        assert!(NEAR_RADII_M.contains(&QUICK_NEAR_RADIUS_M));
    }

    #[test]
    fn the_list_of_slowest_frames_keeps_the_five_longest_worst_first_and_never_grows() {
        let mut worst = Worst::new();
        assert!(worst.sorted().is_empty());
        for (index, time) in [4.0, 30.0, 9.0, 2.0, 17.0, 31.5, 8.0, 40.0, 1.0, 17.5]
            .into_iter()
            .enumerate()
        {
            worst.offer(slow_frame(index, time));
        }
        let kept: Vec<(usize, f64)> = worst
            .sorted()
            .iter()
            .map(|f| (f.index, f.time_ms))
            .collect();
        assert_eq!(
            kept,
            [(7, 40.0), (5, 31.5), (1, 30.0), (9, 17.5), (4, 17.0)]
        );
        // A frame that is not slower than the fifth is not kept; a tie does not push one out.
        worst.offer(slow_frame(10, 17.0));
        assert_eq!(worst.sorted().len(), SLOWEST);
        assert_eq!(worst.sorted()[4].index, 4);
        // Fewer frames than the list holds are all there.
        let mut few = Worst::new();
        few.offer(slow_frame(0, 5.0));
        few.offer(slow_frame(1, 6.0));
        assert_eq!(
            few.sorted().iter().map(|f| f.index).collect::<Vec<_>>(),
            [1, 0]
        );
    }

    #[test]
    fn the_list_of_largest_updates_keeps_the_five_with_the_most_bytes_largest_first() {
        let mut largest = Worst::by(|f| f.upload_bytes as f64);
        for (index, bytes) in [10u64, 900, 30, 7, 500, 20, 1200, 40]
            .into_iter()
            .enumerate()
        {
            largest.offer(SlowFrame {
                upload_bytes: bytes,
                ..slow_frame(index, 1.0)
            });
        }
        let kept: Vec<(usize, u64)> = largest
            .sorted()
            .iter()
            .map(|f| (f.index, f.upload_bytes))
            .collect();
        assert_eq!(kept, [(6, 1200), (1, 900), (4, 500), (7, 40), (2, 30)]);
    }

    #[test]
    fn the_host_peak_of_a_growth_is_set_by_a_frame_that_grew_and_is_0_without_one() {
        // No growth: the reserve is not a peak, whatever it is.
        assert_eq!(host_growth_peak(0, 900, 0), 0);
        assert_eq!(host_growth_peak(500, 900, 0), 500);
        // A growth: the new reserve plus the old words copied, and it only rises.
        assert_eq!(host_growth_peak(0, 900, 100), 1000);
        assert_eq!(host_growth_peak(1200, 900, 100), 1200);
    }

    #[test]
    fn a_run_asked_for_the_hardware_backend_on_an_adapter_without_it_is_an_error() {
        let choice = |active, fallback: Option<&str>| RtChoice {
            requested: RtBackend::Hardware,
            active,
            fallback: fallback.map(str::to_string),
        };
        assert!(
            ran_as_asked(
                RtBackend::Hardware,
                &choice(RtBackend::Hardware, None),
                false
            )
            .is_ok()
        );
        let no_queries = choice(RtBackend::Compute, Some("the adapter has no ray queries"));
        let why = ran_as_asked(RtBackend::Hardware, &no_queries, false).unwrap_err();
        assert!(
            why.contains("no ray queries") && why.contains("hw"),
            "{why}"
        );
        // The bench's default asked for no backend in particular: it goes on, as compute.
        assert!(ran_as_asked(RtBackend::Hardware, &no_queries, true).is_ok());
        // Compute asked for, compute run: nothing to say.
        assert!(ran_as_asked(RtBackend::Compute, &choice(RtBackend::Compute, None), false).is_ok());
    }

    #[test]
    fn a_gpu_frames_cpu_part_is_all_but_the_wait() {
        let ms = Duration::from_millis;
        let frame = GpuFrame {
            write: ms(1),
            flush: ms(2),
            writes: 7,
            encode: ms(4),
            submit: ms(8),
            wait: ms(100),
            passes: None,
            grow: ms(50),
            grown_bytes: 1 << 20,
            hardware: ms(16),
            accel: None,
        };
        // The growth is inside the write: it is not another part of the CPU's time. The hardware
        // backend's builds are (outside the encode they were measured in).
        assert_eq!(frame.cpu(), ms(31));
        assert_eq!(GpuFrame::default().cpu(), Duration::ZERO);
    }

    #[test]
    fn a_frame_is_over_the_budget_only_by_its_bytes_or_copies_and_under_one_cause() {
        let (bytes, writes) = (UPLOAD_BUDGET.bytes, UPLOAD_BUDGET.writes);
        let cause = |update, bytes, writes, why, edit, grown| {
            over_budget_cause(update, bytes, writes, why, edit, grown)
        };
        // Under the budget, whatever the update is: not counted (a small rebuild too).
        assert_eq!(cause("patch", bytes, writes, None, true, true), None);
        assert_eq!(
            cause("rebuild", bytes - 1, 0, Some(Rebuild::Jump), false, false),
            None
        );
        assert_eq!(cause("none", 0, 0, None, false, false), None);
        // Over by bytes or by copies, the first cause that applies.
        let over = (bytes + 1, writes);
        assert_eq!(
            cause("rebuild", over.0, 0, Some(Rebuild::Jump), true, true),
            Some("jump")
        );
        assert_eq!(
            cause("rebuild", over.0, 0, Some(Rebuild::Bands), true, true),
            Some("bands")
        );
        assert_eq!(
            cause("patch", over.0, over.1, None, true, true),
            Some("edit")
        );
        assert_eq!(
            cause("patch", over.0, over.1, None, false, true),
            Some("growth")
        );
        assert_eq!(
            cause("patch", 1, writes + 1, None, false, false),
            Some("operation")
        );
        // The causes are exclusive and add up to the frames.
        let mut counted = OverBudget::default();
        for c in [
            Some("jump"),
            None,
            Some("edit"),
            Some("operation"),
            Some("growth"),
            Some("bands"),
        ] {
            counted.add(c);
        }
        assert_eq!(counted.frames, 5);
        assert_eq!(
            counted.operation + counted.edit + counted.jump + counted.bands + counted.growth,
            counted.frames
        );
    }

    #[test]
    fn an_update_is_told_by_its_kind_and_bytes() {
        let scene = tiny_scene();
        assert_eq!(uploaded(&scene, None), ("none", 0, 0));
        let (kind, bytes, patch) = uploaded(&scene, Some(&SceneUpdate::Rebuilt));
        assert_eq!((kind, patch), ("rebuild", 0));
        assert!(bytes > 0);
    }

    #[test]
    fn a_dig_with_nothing_in_reach_is_no_edit_and_not_an_error() {
        // No loader and no threads: a tiny world with no Planet, with the camera at the sky.
        let (store, scene, spawn) = tiny_ground();
        let (client, _server) = loopback();
        let world = World::new(scene, Predictor::new(store), client);
        let mut gpu = NoGpu;
        let mut session = Session::new(world, &mut gpu, BUDGETS.frame_time_p99_ms);
        let mut sky = spawn;
        sky.turn(0.0, 10.0);
        match session
            .edit(&sky)
            .expect("a dig that cannot happen is no error")
        {
            Edit::NotMade(why) => assert_eq!(why, "nothing in reach"),
            Edit::Taken(_) => panic!("there is nothing to dig in the sky"),
        }
        assert_eq!(session.world.edits_made(), 0);
    }

    /// A dig that the client knows the server would turn down is `refused`: the allowance is spent
    /// by digging in the world itself, which has no scene thread (so no threads and no waits).
    #[test]
    fn a_dig_the_server_would_turn_down_is_no_edit_and_is_refused() {
        let (store, scene, spawn) = tiny_ground();
        let (client, _server) = loopback();
        let world = World::new(scene, Predictor::new(store), client);
        let mut gpu = NoGpu;
        let mut session = Session::new(world, &mut gpu, BUDGETS.frame_time_p99_ms);
        // The aim is taken again for each Dig, as the session takes it: a Dig makes a crater, and
        // the camera is placed 40 Voxels above the ground hit each time. The column is deep enough
        // for the work allowance to run out before the ground under the camera does.
        let tool = Tool::default();
        let mut made = 0;
        loop {
            let aim = within_reach(&session.world, &spawn).expect("the camera looks at the ground");
            let before = session.world.edits_made();
            session.world.edit(&aim, &tool).expect("the link is up");
            if session.world.edits_made() == before {
                break;
            }
            made += 1;
            assert!(made < 100_000, "the allowance never ran out");
        }
        assert!(made > 0, "the first Edit is within the allowance");
        match session.edit(&spawn).expect("a refused dig is no error") {
            Edit::NotMade(why) => assert_eq!(why, "refused"),
            Edit::Taken(_) => panic!("the allowance is spent"),
        }
        assert_eq!(session.world.edits_made(), made);
    }

    #[test]
    fn a_frame_with_no_gpu_pass_times_reports_them_null_and_never_zero() {
        // A device with no timers, or a frame whose own times did not come in.
        let mut frame = slow_frame(0, 30.0);
        frame.gpu_primary_ms = None;
        frame.gpu_upscale_ms = None;
        frame.gpu_total_ms = None;
        frame.wait_not_passes_ms = None;
        let json = serde_json::to_value(frame).unwrap();
        for key in [
            "gpu_primary_ms",
            "gpu_upscale_ms",
            "gpu_total_ms",
            "wait_not_passes_ms",
        ] {
            assert!(json[key].is_null(), "{key}: {}", json[key]);
        }
        // And in a run of them, the envelope has them null too.
        let none = || {
            run_with(|r| {
                r.paths[1].slowest = vec![frame];
            })
        };
        let report = RealTimeReport::new("test".into(), 64.0, vec![none(), none()], &BUDGETS);
        let json = serde_json::to_value(&report).unwrap();
        assert!(json["max"]["paths"][1]["slowest"][0]["gpu_total_ms"].is_null());
        // The GPU frame of a run with no GPU has none either.
        assert_eq!(GpuFrame::default().passes, None);
    }

    #[test]
    fn the_frames_over_the_limit_are_counted_by_what_their_update_was() {
        let mut kinds = UpdateKinds::default();
        for kind in ["none", "patch", "none", "rebuild", "none", "patch"] {
            kinds.add(kind);
        }
        assert_eq!(
            kinds,
            UpdateKinds {
                none: 3,
                patch: 2,
                rebuild: 1
            }
        );
    }

    #[test]
    fn the_places_of_the_frames_over_the_limit_are_in_each_run_and_not_in_the_min_and_max() {
        use serde_json::json;
        // Two runs with lists of the same length, which the envelope used to take place by place
        // (the least and most of the i-th frame's index, which means nothing), and one more.
        let report = RealTimeReport::new(
            "test".into(),
            64.0,
            vec![
                run_with(|r| r.paths[1].over_limit_at = vec![10, 50, 90]),
                run_with(|r| r.paths[1].over_limit_at = vec![300, 310, 700]),
            ],
            &BUDGETS,
        );
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(
            json["runs"][0]["paths"][1]["over_limit_at"],
            json!([10, 50, 90])
        );
        assert_eq!(
            json["runs"][1]["paths"][1]["over_limit_at"],
            json!([300, 310, 700])
        );
        for edge in ["min", "max"] {
            let path = json[edge]["paths"][1].as_object().unwrap();
            assert!(
                !path.contains_key("over_limit_at"),
                "{edge} has the places of one run's frames"
            );
            // The rest of the path is still in it.
            assert!(path.contains_key("largest_updates") && path.contains_key("upload"));
        }
    }

    #[test]
    fn the_lag_of_a_path_is_its_largest_and_its_99th_percentile_by_nearest_rank() {
        assert_eq!(lag_spread(&[]), (0.0, 0.0));
        assert_eq!(lag_spread(&[7.0]), (7.0, 7.0));
        // 200 frames: the 99th is the 198th smallest, and the largest is not it.
        let lags: Vec<f64> = (0..200).rev().map(f64::from).collect();
        assert_eq!(lag_spread(&lags), (199.0, 197.0));
    }

    #[test]
    fn the_scene_lag_of_a_path_is_in_the_report_and_its_min_and_max_are_the_runs() {
        let report = RealTimeReport::new(
            "test".into(),
            64.0,
            vec![
                run_with(|r| {
                    r.paths[1].scene_lag_voxels_max = 640.0;
                    r.paths[1].scene_lag_d0_max = 10.0;
                    r.paths[1].scene_lag_voxels_p99 = 600.0;
                }),
                run_with(|r| {
                    r.paths[1].scene_lag_voxels_max = 6400.0;
                    r.paths[1].scene_lag_d0_max = 100.0;
                    r.paths[1].scene_lag_voxels_p99 = 6000.0;
                }),
            ],
            &BUDGETS,
        );
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["min"]["paths"][1]["scene_lag_voxels_max"], 640.0);
        assert_eq!(json["max"]["paths"][1]["scene_lag_voxels_max"], 6400.0);
        assert_eq!(json["max"]["paths"][1]["scene_lag_d0_max"], 100.0);
        assert_eq!(json["min"]["paths"][1]["scene_lag_voxels_p99"], 600.0);
        assert_eq!(json["max"]["paths"][1]["scene_lag_voxels_p99"], 6000.0);
    }

    #[test]
    fn a_report_with_no_edit_says_why_and_the_min_and_max_keep_the_reason_the_runs_agree_on() {
        let none = || {
            run_with(|r| {
                r.edit_latency = None;
                r.edit_not_made = Some("nothing in reach");
            })
        };
        let report = RealTimeReport::new(
            "test".into(),
            64.0,
            vec![none(), none(), run_with(|_| {})],
            &BUDGETS,
        );
        let json = serde_json::to_value(&report).unwrap();
        assert!(json["runs"][0]["edit_latency"].is_null());
        assert_eq!(json["runs"][0]["edit_not_made"], "nothing in reach");
        // One run made the Edit and two did not: the envelope does not make one run's the report's.
        assert!(json["min"]["edit_latency"].is_null() && json["max"]["edit_latency"].is_null());
        assert!(json["min"]["edit_not_made"].is_null());
        // All the runs agreeing keeps the reason, and no Edit is no failure of a gate.
        let all = RealTimeReport::new("test".into(), 64.0, vec![none(), none()], &BUDGETS);
        let json = serde_json::to_value(&all).unwrap();
        assert_eq!(json["max"]["edit_not_made"], "nothing in reach");
        assert!(json["max"]["edit_latency"].is_null());
        assert!(all.gates.over.is_empty());
        assert_eq!(exit_code(&all, false), 0);
    }

    #[test]
    fn a_panic_in_a_run_is_an_error_with_its_message_and_not_a_dead_process() {
        let caught: Result<(), _> = catching(|| panic!("the scene thread died: {}", 7));
        let message = caught.unwrap_err().to_string();
        assert_eq!(message, "panicked: the scene thread died: 7");
        let caught: Result<(), _> = catching(|| panic!("a plain message"));
        assert_eq!(caught.unwrap_err().to_string(), "panicked: a plain message");
        // What does not panic comes through as it was.
        assert_eq!(catching(|| Ok(3)).unwrap(), 3);
        assert_eq!(
            catching::<()>(|| Err("no".into())).unwrap_err().to_string(),
            "no"
        );
    }

    #[test]
    fn the_99th_percentile_is_the_nearest_rank_and_the_worst_is_the_longest() {
        let times: Vec<f64> = (1..=200).rev().map(f64::from).collect();
        let spread = Spread::of(&times);
        assert_eq!(spread.samples, 200);
        assert_eq!(spread.p99_ms, 198.0);
        assert_eq!(spread.worst_ms, 200.0);
        assert_eq!(spread.mean_ms, 100.5);
        assert_eq!(Spread::of(&[]), Spread::default());
        assert_eq!(Spread::of(&[3.0]).p99_ms, 3.0);
    }

    /// The catch-up between paths ends with the scene at the camera: the scene thread has not
    /// learnt that the camera is back until a frame has run at it, so stats from the path before
    /// say "idle" while the scene is still where that path left it (the 180 degree turn was left
    /// about 300 m up).
    ///
    /// The cap is a completion check, not a bound. The first settle is the whole cold fill, which
    /// takes nearly all of it; the settle after the flight takes seconds. It holds for a test that
    /// has the machine to itself, which this one takes (#510, `machine_to_itself`): beside other
    /// tests that build a Planet, the fill on a 4-thread runner took longer than this. What each
    /// settle took is written past the test harness's capture, so that CI's log has it. The coarse
    /// Plants' second pass and coarse cache (#431) add Plant-pass arrivals and uploads to the cold
    /// fill: pinned to four cores alone, the first settle took 1117 paced frames and 18.7 s against
    /// 903 and 15.1 s before it, still inside the 120 s cap.
    #[test]
    fn the_catch_up_between_paths_ends_with_the_scene_at_the_camera() {
        let _alone = crate::streaming_tests::machine_to_itself();
        use std::io::Write as _;
        let built = build_test(&GenHooks::default()).expect("the test Planet builds");
        let Built { world, setup, .. } = built;
        let mut gpu = NoGpu;
        let mut session = Session::new(world, &mut gpu, BUDGETS.frame_time_p99_ms);
        let spawn = setup.spawn;
        let cap = Duration::from_secs(120);
        let settle = |session: &mut Session<'_>, after: &str| {
            let began = Instant::now();
            session.settle(&spawn, cap, after).expect("settles");
            let loader = session.world.stats().loader;
            writeln!(
                std::io::stderr(),
                "#510: caught up after {after} in {:.1?}; since the start {} bricks asked of the \
                 generator, {:.1} s of the workers' time generating",
                began.elapsed(),
                loader.generated,
                loader.generating_us as f64 / 1e6,
            )
            .expect("writes to stderr");
        };
        settle(&mut session, "the start");
        // The camera goes up and the scene follows it there and goes idle.
        let mut away = spawn;
        for a in 0..3 {
            away.position[a] += spawn.horizon_up[a] * 300.0;
        }
        let began = Instant::now();
        while session.world.lag(away.position) != 0.0 || !session.idle() {
            session.frame(&away, false).expect("a frame");
            assert!(began.elapsed() < cap, "the scene did not follow the camera");
        }
        assert!(session.world.lag(spawn.position) > 0.0);
        // The catch-up at the Spawn does not return on the stats of the place it came from.
        settle(&mut session, "the flight");
        assert_eq!(session.world.lag(spawn.position), 0.0);
        assert!(session.idle());
    }

    #[test]
    fn the_relief_report_is_the_planets_extent_and_says_whether_it_was_stretched() {
        let own = GenHooks::default().report(planet_gen::world_map::WORLD_RADIUS);
        assert!(!own.stretched);
        assert_eq!(
            (own.peak_m, own.trench_m, own.column_m),
            (8000.0, 4000.0, 12000.0)
        );
        // Asking for the map's own values is not a stretch.
        let same = GenHooks {
            extra_us: None,
            relief_m: Some((8000.0, 4000.0)),
        };
        assert_eq!(same.report(planet_gen::world_map::WORLD_RADIUS), own);
        let short = GenHooks {
            extra_us: Some(100),
            relief_m: Some((2000.0, 1000.0)),
        }
        .report(planet_gen::world_map::WORLD_RADIUS);
        assert!(short.stretched);
        assert_eq!(
            (short.peak_m, short.trench_m, short.column_m),
            (2000.0, 1000.0, 3000.0)
        );
        // The highest radius is the peak and what stands on it, the interior's the trench and the
        // strata and the detail: 6 km lower and 3 km higher than the map's own, to the Voxel.
        assert!((own.max_radius_above_sea_m - short.max_radius_above_sea_m - 6000.0).abs() < 0.1);
        assert!((own.interior_below_sea_m - short.interior_below_sea_m - 3000.0).abs() < 0.1);
    }

    /// The real-time mode on the test Planet with both hooks on: every path runs on the stretched
    /// relief and the extra cost is charged. Real workers and a real scene thread, so it is in
    /// `.github/real-thread-tests.txt`, and does not gate.
    #[test]
    fn the_real_time_run_with_both_hooks_on_the_test_planet_completes_and_charges_the_bricks() {
        let _alone = crate::streaming_tests::machine_to_itself();
        let hooks = GenHooks {
            extra_us: Some(25),
            relief_m: Some((2000.0, 1000.0)),
        };
        let built = build_test(&hooks).expect("the stretched test Planet builds");
        // The spawn is on land, above sea, and the camera over it.
        let spawn = norm(built.setup.spawn.position);
        assert!(spawn > built.setup.sea, "{spawn} is not above sea level");
        let extra = built.extra.clone().expect("the hook made a cost");
        let run = one_run(
            built,
            &mut NoGpu,
            &Script::short(),
            BUDGETS.frame_time_p99_ms,
        )
        .unwrap_or_else(|stopped| panic!("the run stopped at {}: {}", stopped.step, stopped.error));
        assert_eq!(run.paths.len(), 8, "every path ran");
        let stats = extra.stats();
        assert_eq!(stats.asked_us, 25);
        assert!(stats.bricks > 1000, "{} bricks charged", stats.bricks);
        let ratio = stats.measured_us / 25.0;
        // Only from below: a busy machine preempts a charge and makes it longer, never shorter.
        assert!(ratio >= 0.5, "{stats:?}");
    }

    /// The quick run (#708) on the test Planet, with real workers and a real scene thread and no
    /// GPU: the paths begin when the player has control, with the set **not** complete, and no wait
    /// is for the whole of it. The generator is slowed so that the set is still being made when the
    /// first path begins on a fast machine too. It is in `.github/real-thread-tests.txt`, and does
    /// not gate.
    #[test]
    fn the_quick_run_on_the_test_planet_starts_its_paths_before_the_set_is_complete() {
        let _alone = crate::streaming_tests::machine_to_itself();
        let limit = Duration::from_secs(20);
        let script = Script {
            quick: Some(limit),
            ..Script::short()
        };
        let hooks = GenHooks {
            extra_us: Some(100),
            relief_m: None,
        };
        let built = build_test(&hooks).expect("the test Planet builds");
        let d0 = built.setup.d0;
        let run = one_run(built, &mut NoGpu, &script, BUDGETS.frame_time_p99_ms).unwrap_or_else(
            |stopped| panic!("the run stopped at {}: {}", stopped.step, stopped.error),
        );
        assert_eq!(run.paths.len(), 8, "every path ran");
        let quick = run.quick.clone().expect("the run says it was a quick one");
        eprintln!("quick run on the test Planet: {quick:?}");
        assert!(
            quick.loader_pending_at_first_path > 0,
            "the set was complete before the first path: {quick:?}"
        );
        assert_eq!(run.cold_start.fill_s, None);
        // A wait after the cold start and after each path or hold that the full run settles after,
        // each ending at the near ground or the limit (a frame or a look over it).
        assert_eq!(quick.waits.len(), 10, "{quick:?}");
        for wait in &quick.waits {
            assert!(wait.seconds <= limit.as_secs_f64() + 5.0, "{wait:?}");
        }
        assert!(
            quick
                .waits
                .iter()
                .any(|w| w.ended == WaitEnded::NearGroundIn),
            "{quick:?}"
        );
        // Nothing that needs the whole set has a number.
        assert!(run.sizing.is_none() && run.still_after_flight.catch_up.is_none());
        assert!(run.paths.iter().all(|p| p.settle.is_none()));
        assert!(run.paths.iter().all(|p| p.held_to_guard_frames.is_some()));
        assert_eq!(run.memory.note, Some(SET_NOT_COMPLETE));
        let report = RealTimeReport::new("test".into(), d0, vec![run], &BUDGETS);
        assert!(report.quick);
        assert_eq!(report.gates.not_measured, NOT_MEASURED_IN_QUICK);
        assert_eq!(report.gates.holes.worst, 0.0, "{:?}", report.gates);
        assert!(report.gates.publishes_fewest_in_a_run >= 1);
        serde_json::to_string(&report).expect("the report serializes");
    }

    /// Reaching the limit of a quick run's wait (#708) is not an error: the report says that it
    /// ended there. In `.github/real-thread-tests.txt`.
    #[test]
    fn a_wait_of_the_quick_run_that_reaches_its_limit_is_reported_and_is_not_an_error() {
        let _alone = crate::streaming_tests::machine_to_itself();
        let built = build_test(&GenHooks::default()).expect("the test Planet builds");
        let Built { world, setup, .. } = built;
        let mut gpu = NoGpu;
        let mut session = Session::new(world, &mut gpu, BUDGETS.frame_time_p99_ms);
        session.quick = Some(Duration::ZERO);
        session
            .between(&setup.spawn, Duration::ZERO, "the start")
            .expect("the limit is not an error");
        let [wait] = session.waits[..] else {
            panic!("{:?}", session.waits);
        };
        assert_eq!((wait.after, wait.ended), ("the start", WaitEnded::Limit));
    }

    /// The real-time mode on the test Planet, with real workers and a real scene thread and no GPU:
    /// every path runs and the report has its fields. It asserts no time bound, only what was run and
    /// that the parts of a frame's cycle are inside it: how long anything took is not for a test
    /// to hold. It is in `.github/real-thread-tests.txt`, and does
    /// not gate.
    ///
    /// The catch-up after the Still hold and the wait before it are completion checks, not bounds:
    /// both caps are 120 s in this test. Measured on the loaded 12-thread dev box (4 copies of this
    /// test at once, other agents' tests and compilers running; each test took 180 s of wall time
    /// against 74 s alone), `catch_up.seconds` was 0.02 to 3.7 s and `before_hold.waited_s` 1.6 to
    /// 4.6 s over the runs; in a 10-copy run with the same box load the wait went past the game's
    /// 12 s `CATCH_UP_CAP` (hit_cap true, 29 Voxels of lag left), so the test sets the world's cap
    /// to 120 s and the game keeps 12 s. CI's full Windows and Ubuntu real-thread jobs had the
    /// catch-up after the hold still unsettled at the old 20 s cap (for example job 152553024630
    /// and run 49513966136): the margin leaves the slow loaded runner room without letting a
    /// catch-up that never finishes pass. Twenty copies at once passed 20 of 20.
    #[test]
    fn the_real_time_run_on_the_test_planet_completes_with_every_path_and_field() {
        let _alone = crate::streaming_tests::machine_to_itself();
        let cap = Duration::from_secs(120);
        let script = Script {
            settle_cap: cap,
            ..Script::short()
        };
        let mut built = build_test(&GenHooks::default()).expect("the test Planet builds");
        built.world.set_catch_up_cap(cap);
        let d0 = built.setup.d0;
        let run = one_run(built, &mut NoGpu, &script, BUDGETS.frame_time_p99_ms).unwrap_or_else(
            |stopped| panic!("the run stopped at {}: {}", stopped.step, stopped.error),
        );
        let names: Vec<_> = run.paths.iter().map(|p| p.name).collect();
        assert_eq!(
            names,
            [
                "cold start",
                "flight at 2 m",
                "flight at 50 m",
                "vertical take-off",
                "180 degree turn",
                "sea-level crossing",
                "held under the sea",
                "stop after a flight"
            ]
        );
        // The view held Still after a flight (#217): the hold was run and the catch-up looked at.
        // Nothing is asserted of how many cuts there were: that is what the report is for.
        let still = &run.still_after_flight;
        assert!(still.hold_s >= Script::short().still_hold.as_secs_f64());
        assert!(still.cuts.still_frames > 0, "{still:?}");
        assert!(still.catch_up.is_some_and(|c| c.settled), "{still:?}");
        assert_eq!(still.holes_after_catch_up, 0, "{still:?}");
        // The hold began with the scene at the camera (the test Planet's scene keeps up), and the
        // wait for it is reported.
        assert!(!still.before_hold.hit_cap, "{still:?}");
        assert!(
            still.before_hold.lag_when_held_voxels < crate::world::CAUGHT_UP_LAG,
            "{still:?}"
        );
        assert!(
            still.before_hold.waited_s <= cap.as_secs_f64() + 1.0,
            "{still:?}"
        );
        // The crossing took the horizon cap off and on again (#213).
        let crossing = run.paths.iter().find(|p| p.name == "sea-level crossing");
        assert!(crossing.is_some_and(|p| p.cap_flips >= 2), "{crossing:?}");
        // The flips were absorbed: the updates that did it are counted in the crossing or the
        // path after it.
        assert!(
            run.paths
                .iter()
                .any(|p| p.absorb_updates > 0 && p.absorb_ms > 0.0),
            "no path absorbed a flip"
        );
        // The scene thread's longest round (#213) was timed: in the run, and in the crossing,
        // where the thread works the whole time.
        assert!(
            run.paths.iter().any(|p| p.scene_round_max_ms > 0.0),
            "no path timed a round of the scene thread"
        );
        assert!(
            crossing.is_some_and(|p| p.scene_round_max_ms > 0.0),
            "the crossing timed no round: {crossing:?}"
        );
        let stop = run.paths.last().unwrap();
        assert!(stop.still_cuts.is_some());
        assert!(run.paths[..7].iter().all(|p| p.still_cuts.is_none()));
        for path in &run.paths {
            assert!(path.frames > 0, "{}", path.name);
            assert_eq!(path.frame_time.samples, path.frames);
            assert_eq!(path.frame_cpu.samples, path.frames);
            // (That the scene thread's longest round was timed is asserted below for the run and
            // for the crossing, not for each path: a thread on a runner that is slow to schedule
            // may have no round end in the frames of a path, as the CI's Ubuntu runner had none in
            // the turn and its Windows runner none in the 50 m flight.)
            // Not that the round is at least as long as the update: the counters are taken
            // between an update and the end of its round, so the longest update of the round that
            // straddles the end of a path is in this path and the round's time in the next.
            eprintln!(
                "{}: round {:.2} ms, update {:.2} ms, {} cap flips",
                path.name, path.scene_round_max_ms, path.scene_update_max_ms, path.cap_flips
            );
            // The cycles are from one frame's start to the next's (the last has none), and the
            // frames are paced to 16.667 ms: a cycle is never shorter, and the sleeps that ran
            // over by more than a frame would show in the worst figure.
            assert_eq!(path.frame_cycle.samples, path.frames - 1, "{}", path.name);
            assert!(path.frame_cycle.mean_ms >= 16.6, "{}", path.name);
            assert!(path.sleep_overshoot.samples <= path.frames);
            assert!(path.sleep_overshoot.worst_ms >= 0.0);
            for frame in path.slowest.iter().chain(&path.slowest_cycles) {
                // A frame's cycle is its parts, all of them: the time, the look at the memory
                // after it, the harness's work between that and the sleep, the sleep it asked for
                // and the sleep's overshoot (they are taken at the same instants, so they add up
                // to the microsecond; 0.05 ms is for the rounding of the f64 milliseconds). A part
                // that went missing from the report would show as a cycle over their sum.
                let parts = frame.time_ms
                    + frame.after_ms
                    + frame.between_ms
                    + frame.sleep_asked_ms
                    + frame.sleep_over_ms;
                assert!(
                    (frame.cycle_ms - parts).abs() < 0.05,
                    "{}: the parts of the cycle do not add up to it: {frame:?}",
                    path.name
                );
            }
            // The longest turns are kept, longest first, and the parts of a turn are inside it: the
            // lock is inside the look at the memory, the harness's look inside `before_ms`.
            assert!(!path.slowest_cycles.is_empty(), "{}", path.name);
            let turn = |f: &SlowFrame| f.before_ms + f.cycle_ms;
            assert!(
                path.slowest_cycles
                    .windows(2)
                    .all(|pair| turn(&pair[0]) >= turn(&pair[1])),
                "{}",
                path.name
            );
            for frame in path.slowest.iter().chain(&path.slowest_cycles) {
                assert!(frame.after_lock_ms <= frame.after_ms + 0.05, "{frame:?}");
                assert!(frame.harness_ms <= frame.before_ms + 0.05, "{frame:?}");
                // Only the stop of a flight has a look between its frames.
                if path.name != "stop after a flight" {
                    assert_eq!(frame.harness_ms, 0.0, "{}", path.name);
                }
            }
            assert_eq!(path.soft_misses.frames, path.frames);
        }
        // The run published, and its publishes are all of the paths' and those between them.
        assert!(run.publishes > 0, "the run published nothing");
        assert!(run.publishes >= run.paths.iter().map(|p| p.publishes).sum::<u64>());
        assert!(run.holes >= run.paths.iter().map(|p| p.holes).sum::<u64>());
        // The Edit was taken in by a look at the scene: no later than the cap, with times.
        let edit = run.edit_latency.expect("the Edit at the Spawn was made");
        assert!(run.edit_not_made.is_none());
        assert!(edit.frames < EDIT_FRAMES_CAP && edit.ms > 0.0);
        assert!(edit.call_ms > 0.0);
        let stop = run.paths.last().unwrap();
        assert!(stop.settle.is_some() && run.paths[..5].iter().all(|p| p.settle.is_none()));
        let cold = &run.cold_start;
        assert!(
            cold.time_to_level_0_under_camera_s >= cold.load_s
                && cold
                    .fill_s
                    .is_some_and(|fill| fill >= cold.time_to_level_0_under_camera_s)
        );
        // The thread did the work of a fill, which is timed by category.
        assert!(run.scene_thread.pack_ms > 0.0 && run.scene_thread.follow_ms > 0.0);
        assert!(run.memory.scene_used_peak_mib > 0.0 && run.memory.store_peak_bricks > 0);
        // The GPU reserves the buffers whole, which is at least what is in use.
        assert!(run.memory.scene_reserved_mib >= run.memory.scene_used_peak_mib);
        // Where the system says, the run's resident peak is within the process's.
        if let (Some(run_peak), Some(whole)) = (
            run.memory.resident_peak_mib,
            run.memory.whole_process_peak_mib,
        ) {
            assert!(run_peak > 0.0 && run_peak <= whole);
        }
        assert!(run.memory.store_limit_bricks >= run.memory.store_peak_bricks);
        // The sizing is measured at the complete set, with the counts made once and exactly.
        let sizing = run.sizing.as_ref().expect("a full run is sized");
        assert!(sizing.measured.ring_bricks > 0 && sizing.measured.guard_bricks > 0);
        assert_eq!(sizing.measured.ring_refs_words, sizing.measured.ring_bricks);
        assert_eq!(
            run.holes_cross_check.incremental, run.holes_cross_check.full,
            "the end-of-run full look disagrees with the incremental count"
        );
        // What the publishes and the end cross-check found is the gate, and each had a publish,
        // so that the gate looked.
        let report = RealTimeReport::new("test".into(), d0, vec![run], &BUDGETS);
        assert_eq!(report.gates.holes.worst, 0.0, "{:?}", report.gates);
        assert!(report.gates.publishes_fewest_in_a_run >= 1);
        assert!(!report.gates.over.contains(&"holes"), "{:?}", report.gates);
        serde_json::to_string(&report).expect("the report serializes");
    }

    /// One run of the paths at **full size with no GPU**: the real loader and scene thread on the
    /// machine's clock, the frame thread's work without the copy and the draw. What the scene
    /// thread does (soft misses, the drawn lag, the settle time, the time to level 0) is what a
    /// run with a GPU has to within the machine's speed; the frame times are not (#168 chose the
    /// speed-scaled curve from it, on a box with no GPU). `BENCH_RUNS` runs (default 1).
    /// `cargo test --release -p client --bin client -- --ignored --nocapture a_full_size_run_with_no_gpu`
    #[test]
    #[ignore = "generates the full-size world map and takes about 15 minutes a run"]
    fn a_full_size_run_with_no_gpu_reports_what_the_scene_thread_did() {
        let runs: u32 = std::env::var("BENCH_RUNS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1);
        // `STREAM_SLICE_MS`: another slice for taking in while the loader is backed up.
        let mut script = Script::full();
        if let Some(ms) = std::env::var("STREAM_SLICE_MS")
            .ok()
            .and_then(|v| v.parse().ok())
        {
            script.stream_slice = Duration::from_millis(ms);
        }
        for run in 1..=runs {
            // `PEAK_M` and `TRENCH_M` stretch the ground as `--peak-m` and `--trench-m` do (#242);
            // `GEN_EXTRA_US` is `--gen-extra-us`.
            let env = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<f64>().ok());
            let hooks = GenHooks {
                extra_us: env("GEN_EXTRA_US").map(|v| v as u32),
                relief_m: match (env("PEAK_M"), env("TRENCH_M")) {
                    (None, None) => None,
                    (peak, trench) => Some((peak.unwrap_or(8000.0), trench.unwrap_or(4000.0))),
                },
            };
            let built = build_full(&hooks).expect("the full-size Planet builds");
            let report = one_run(built, &mut NoGpu, &script, BUDGETS.frame_time_p99_ms)
                .unwrap_or_else(|stopped| {
                    panic!("the run stopped at {}: {}", stopped.step, stopped.error)
                });
            eprintln!(
                "RUN {run}: machine {}, speed ramp ends at {} levels, stream slice {:?}, load {:.1} s, level 0 under the camera {:.1} s, fill {:.0} s, far ring within 1 level {:?} and 2 levels {:?} after control, holes {}, edit {:?}, edit in the fill {:?} with {} asked for, scene thread in the release rebuild {:.0} ms",
                machine::profile().describe(),
                render::lod::most_depth(),
                script.stream_slice,
                report.cold_start.load_s,
                report.cold_start.time_to_level_0_under_camera_s,
                report.cold_start.fill_s.expect("a full run"),
                report.cold_start.far_ring_within_1_s,
                report.cold_start.far_ring_within_2_s,
                report.holes,
                report.edit_latency,
                report.cold_start.edit_during_fill,
                report.cold_start.edit_during_fill_pending,
                report.scene_thread.release_ms,
            );
            for path in &report.paths {
                eprintln!(
                    "  {:>20}: {:>5} frames, soft misses/frame {:>9.0} (frames with {:>5}, max {:>7}; under the camera {:>4}: lag side {:>4}, loader side {:>4}; frames over the floor {:>4}), lag max {:>5.2} d0 mean {:>5.2}, scene used {:>6.1} MiB, \
                     cpu p99 {:>5.2} ms, scene follow {:>7.0} ms pack {:>7.0} ms reband {:>7.0} ms, generated {:>9} arrived {:>9} \
                     loader queue max {:>8} mean {:>9.0}, loader generating {:>6.1} s held back {:>6.1} s, \
                     stream calls {:>6} slices used up {:>6}, settle (s, walk, reband, fill, settled) {:?}",
                    path.name,
                    path.frames,
                    path.soft_misses_per_frame,
                    path.soft_misses.frames_with,
                    path.soft_misses.max,
                    path.camera_soft_miss_frames,
                    path.camera_soft_miss_lag_side,
                    path.camera_soft_miss_loader_side,
                    path.lag_over_floor_frames,
                    path.scene_lag_d0_max,
                    path.scene_lag_d0_mean,
                    path.scene_used_peak_mib,
                    path.frame_cpu.p99_ms,
                    path.scene_thread.follow_ms,
                    path.scene_thread.pack_ms,
                    path.scene_thread.reband_ms,
                    path.generated_bricks,
                    path.arrived_bricks,
                    path.loader_queue_max,
                    path.loader_queue_mean,
                    path.loader_generating_s,
                    path.loader_held_back_s,
                    path.stream_calls,
                    path.stream_slices_used,
                    path.settle
                        .map(|s| (s.seconds, s.walk_s, s.reband_s, s.fill_s, s.settled)),
                );
            }
            for path in &report.paths {
                eprintln!(
                    "  {:>20}: scene used peak {:.1} MiB, at the end {:.1} MiB, bricks at each level at the end {:?}",
                    path.name,
                    path.scene_used_peak_mib,
                    path.scene_used_end_mib,
                    path.scene_level_bricks_end,
                );
                crate::bench::eprint_loader_detail(path);
                if path.camera_soft_miss_frames > 0 || path.scene_budget_cuts > 0 {
                    eprintln!(
                        "  {:>20}: camera misses by second {:?}, follow rounds {}, budget cuts {}",
                        path.name,
                        path.camera_soft_miss_per_second,
                        path.scene_follow_steps,
                        path.scene_budget_cuts,
                    );
                }
                if path.scene_release_rebuilds > 0 {
                    eprintln!(
                        "  {:>20}: {} release rebuilds, scene thread {:.0} ms, longest frame {:.1} ms with an update of {:.1} ms",
                        path.name,
                        path.scene_release_rebuilds,
                        path.scene_thread.release_ms,
                        path.release_frame_ms_max,
                        path.release_update_ms_max,
                    );
                }
            }
            {
                let still = &report.still_after_flight;
                eprintln!(
                    "  still after a flight: before the hold {:?}, held {:.1} s, cuts {:?}, catch up {:?}, holes {}",
                    still.before_hold,
                    still.hold_s,
                    still.cuts,
                    still.catch_up,
                    still.holes_after_catch_up
                );
            }
            eprintln!(
                "  scene used peak {:.1} MiB in {:?}, bricks at each level then {:?}",
                report.memory.scene_used_peak_mib,
                report.memory.scene_used_peak_in,
                report.memory.scene_used_peak_level_bricks
            );
        }
    }

    /// The cold start at full size with no GPU, and nothing after it (#269): the load (the spawn ring,
    /// the Guard's visible part, the scene), the frames to control and the fill, with the process's
    /// CPU sampled every 100 ms from `/proc/self/task/*/stat` (Linux). It prints the load's and
    /// control's times, and for each window of the run how many cores the process used and how many
    /// of its threads were over half a core, and the CPU of each kind of thread over the run. The
    /// profile of what bounds time to control and the fill: `docs/perf/resource-audit.md`.
    ///
    /// `GEN_EXTRA_US`, `PEAK_M` and `TRENCH_M` are the bench's hooks (`--gen-extra-us`, `--peak-m`,
    /// `--trench-m`); `cargo test --release -p client --bin client -- --ignored --nocapture a_full_size_cold_start`
    #[test]
    #[ignore = "generates the full-size world map and takes minutes: a profile, not a test"]
    #[cfg(target_os = "linux")]
    fn a_full_size_cold_start_with_no_gpu_reports_the_cpu_of_the_load_and_the_fill() {
        use std::collections::HashMap;
        use std::sync::atomic::{AtomicBool, Ordering};
        let env = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<f64>().ok());
        if let Ok(km) = std::env::var("PLANET_RADIUS_KM") {
            crate::set_tool_planet(crate::PlanetConfig::from_km(
                0xB4A7_A9AC,
                km.parse().expect("PLANET_RADIUS_KM"),
            ));
        }
        let hooks = GenHooks {
            extra_us: env("GEN_EXTRA_US").map(|v| v as u32),
            relief_m: match (env("PEAK_M"), env("TRENCH_M")) {
                (None, None) => None,
                (peak, trench) => Some((peak.unwrap_or(8000.0), trench.unwrap_or(4000.0))),
            },
        };
        // The map is made (or read) first, so that the sampling begins at the load.
        let _ = crate::world_map();
        let ticks_per_s = 100.0;
        let stat_ticks = |text: &str| -> Option<(String, u64)> {
            // `pid (name) state ... utime stime`: the name may hold spaces and brackets.
            let (open, close) = (text.find('(')?, text.rfind(')')?);
            let rest: Vec<&str> = text[close + 2..].split_whitespace().collect();
            let (user, system): (u64, u64) = (rest[11].parse().ok()?, rest[12].parse().ok()?);
            Some((text[open + 1..close].to_string(), user + system))
        };
        let stop = Arc::new(AtomicBool::new(false));
        // The sampler's clock and the run's: the load begins at once.
        let began = Instant::now();
        // (seconds, process ticks, threads' ticks since the last sample by tid and name)
        type Sample = (f64, u64, Vec<(u32, String, u64)>);
        let sampler = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut samples: Vec<Sample> = Vec::new();
                let mut last: HashMap<u32, u64> = HashMap::new();
                while !stop.load(Ordering::Relaxed) {
                    let process = std::fs::read_to_string("/proc/self/stat")
                        .ok()
                        .and_then(|t| stat_ticks(&t))
                        .map_or(0, |(_, t)| t);
                    let mut threads = Vec::new();
                    for entry in std::fs::read_dir("/proc/self/task")
                        .into_iter()
                        .flatten()
                        .flatten()
                    {
                        let Some(tid) = entry
                            .file_name()
                            .to_str()
                            .and_then(|t| t.parse::<u32>().ok())
                        else {
                            continue;
                        };
                        let Some((name, ticks)) =
                            std::fs::read_to_string(entry.path().join("stat"))
                                .ok()
                                .and_then(|t| stat_ticks(&t))
                        else {
                            continue;
                        };
                        let before = last.insert(tid, ticks).unwrap_or(0);
                        threads.push((tid, name, ticks - before.min(ticks)));
                    }
                    samples.push((began.elapsed().as_secs_f64(), process, threads));
                    std::thread::sleep(Duration::from_millis(100));
                }
                samples
            })
        };
        let built = build_full(&hooks).expect("the full-size Planet builds");
        let load = built.setup.load;
        let mut script = Script::full();
        script.stream_slice = crate::scene_worker::BACKED_UP_SLICE;
        let Built { world, setup, .. } = built;
        world.set_backed_up_slice(script.stream_slice);
        world.count_soft_misses();
        world.time_scene_thread();
        let mut no_gpu = NoGpu;
        let mut session = Session::new(world, &mut no_gpu, BUDGETS.frame_time_p99_ms);
        // `NEAR_WANDER=walk|flight` times the near radii from the end of a walk (4 m/s for 30 s)
        // or a fast flight (50 m/s for 10 s) made after control; `NEAR_ONLY=1` stops once all
        // are timed (#544).
        session.wander = match std::env::var("NEAR_WANDER").as_deref() {
            Ok("walk") => Some(Wander {
                metres_per_second: 4.0,
                seconds: 30.0,
                circle: None,
            }),
            Ok("loop") => Some(Wander {
                metres_per_second: 4.0,
                seconds: f64::INFINITY,
                circle: Some(40.0),
            }),
            Ok("flight") => Some(Wander {
                metres_per_second: FLIGHT_METRES_PER_SECOND,
                seconds: 10.0,
                circle: None,
            }),
            _ => None,
        };
        session.near_stop = std::env::var_os("NEAR_ONLY")
            .is_some()
            .then_some(NEAR_RADII_M.len());
        // `NEAR_SERIES=10,30,60` says how coarse the ground near the camera is at those times.
        session.series = std::env::var("NEAR_SERIES")
            .unwrap_or_default()
            .split(',')
            .filter_map(|at| at.parse().ok())
            .collect();
        let (cold, path) = session
            .cold_start(&setup, &script)
            .unwrap_or_else(|e| panic!("the cold start stopped: {e}"));
        let ended = began.elapsed().as_secs_f64();
        eprintln!("SCENE THREAD {:?}", session.world.scene_thread_time());
        let peak_mib = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|t| {
                let line = t.lines().find(|l| l.starts_with("VmHWM:"))?;
                line.split_whitespace().nth(1)?.parse::<u64>().ok()
            })
            .map_or(0, |kib| kib / 1024);
        // The fill's loader and scene-thread costs (#483).
        eprintln!(
            "FILL: held back {:.1} worker-s, generating {:.1} worker-s, frames {} ({} at MAX_AHEAD, \
             ahead mean {:.0}), bricks generated {} arrived {}, publishes {}, far ring within 2 {:?} s \
             within 1 {:?} s, peak resident {peak_mib} MiB",
            path.loader_held_back_s,
            path.loader_generating_s,
            path.frames,
            path.loader_frames_at_max_ahead,
            path.loader_ahead_mean,
            path.generated_bricks,
            path.arrived_bricks,
            path.publishes,
            cold.far_ring_within_2_s,
            cold.far_ring_within_1_s,
        );
        eprintln!("NEAR m {NEAR_RADII_M:?} s {:?}", cold.near_complete_s);
        eprintln!("FILL SCENE THREAD {:?}", path.scene_thread);
        stop.store(true, Ordering::Relaxed);
        let samples = sampler.join().expect("the sampler ran");
        eprintln!(
            "COLD START: load (time to control) {:.2} s = spawn ring {:.2} + the rest {:.2}, Guard {:.2} s, \
             level 0 under the camera {:.2} s, Guard complete {:.1} s, fill {:.1} s",
            load.as_secs_f64(),
            setup.ring.as_secs_f64(),
            load.as_secs_f64() - setup.ring.as_secs_f64(),
            setup.guard.as_secs_f64(),
            cold.time_to_level_0_under_camera_s,
            cold.guard_complete_s.expect("a full run"),
            cold.fill_s.expect("a full run"),
        );
        // Windows of the run, from the load's start: finer at the start.
        let mut edges = vec![0.0, 0.5, 1.0, 1.5, 2.0, 3.0, 5.0, 8.0, 12.0, 20.0, 30.0];
        let mut at = 60.0;
        while at < ended + 30.0 {
            edges.push(at);
            at += 30.0;
        }
        eprintln!("window (s)      cores  threads over 0.5 core  busiest thread (cores)");
        for pair in edges.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let inside: Vec<&Sample> = samples.iter().filter(|s| s.0 > a && s.0 <= b).collect();
            let (Some(first), Some(last)) =
                (samples.iter().rev().find(|s| s.0 <= a), inside.last())
            else {
                continue;
            };
            let span = last.0 - first.0;
            if span <= 0.0 {
                continue;
            }
            let cores = (last.1 - first.1) as f64 / ticks_per_s / span;
            let mut by_tid: HashMap<u32, f64> = HashMap::new();
            for s in &inside {
                for (tid, _, ticks) in &s.2 {
                    *by_tid.entry(*tid).or_default() += *ticks as f64 / ticks_per_s;
                }
            }
            let over = by_tid.values().filter(|&&c| c / span > 0.5).count();
            let busiest = by_tid.values().copied().fold(0.0, f64::max) / span;
            eprintln!(
                "{:>5.1}..{:<6.1} {:>7.2} {:>8} {:>22.2}",
                pair[0],
                pair[1].min(ended),
                cores,
                over,
                busiest
            );
        }
        let mut by_name: HashMap<String, f64> = HashMap::new();
        for s in &samples {
            for (_, name, ticks) in &s.2 {
                let name = if name.starts_with("ring loader") {
                    "ring loader".to_string()
                } else {
                    name.clone()
                };
                *by_name.entry(name).or_default() += *ticks as f64 / ticks_per_s;
            }
        }
        let mut names: Vec<_> = by_name.into_iter().collect();
        names.sort_by(|a, b| b.1.total_cmp(&a.1));
        eprintln!("CPU seconds by thread name over the run (live threads only):");
        for (name, seconds) in names.iter().take(8) {
            eprintln!("  {name:<20} {seconds:>8.1} s");
        }
    }

    /// The flight at 2 m and the vertical take-off at full size with no GPU, each with the CPU of
    /// every thread of the process over the path (#309, Linux): what the scene thread and the
    /// loader's workers did while the camera flew, and the scene thread's time by phase. The cold
    /// start comes first (the fill takes about 2 minutes on the dev box), then each path with a
    /// settle between.
    ///
    /// `GEN_EXTRA_US`, `PEAK_M` and `TRENCH_M` are the bench's hooks; `BHAYANAK_PROFILE=low-end`
    /// is `--profile low-end`; `PATHS` is a comma list of the paths to fly (default
    /// `flight at 2 m,vertical take-off`); `cargo test --release -p client --bin client -- --ignored
    /// --nocapture a_full_size_flight_at_2_m`
    #[test]
    #[ignore = "generates the full-size world map and takes minutes: a profile, not a test"]
    #[cfg(target_os = "linux")]
    fn a_full_size_flight_at_2_m_with_no_gpu_reports_the_cpu_by_thread() {
        use std::collections::BTreeMap;
        let env = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<f64>().ok());
        let hooks = GenHooks {
            extra_us: env("GEN_EXTRA_US").map(|v| v as u32),
            relief_m: match (env("PEAK_M"), env("TRENCH_M")) {
                (None, None) => None,
                (peak, trench) => Some((peak.unwrap_or(8000.0), trench.unwrap_or(4000.0))),
            },
        };
        let wanted: Vec<String> = std::env::var("PATHS")
            .unwrap_or_else(|_| "flight at 2 m,vertical take-off".to_string())
            .split(',')
            .map(str::to_string)
            .collect();
        let _ = crate::world_map();
        // tid -> (name, utime + stime in ticks of 10 ms, the time it was runnable and waiting for a
        // core in ns: the second field of `schedstat`)
        let threads = || -> BTreeMap<u32, (String, u64, u64)> {
            let mut all = BTreeMap::new();
            for entry in std::fs::read_dir("/proc/self/task")
                .into_iter()
                .flatten()
                .flatten()
            {
                let Some(tid) = entry
                    .file_name()
                    .to_str()
                    .and_then(|t| t.parse::<u32>().ok())
                else {
                    continue;
                };
                let Ok(text) = std::fs::read_to_string(entry.path().join("stat")) else {
                    continue;
                };
                let (Some(open), Some(close)) = (text.find('('), text.rfind(')')) else {
                    continue;
                };
                let rest: Vec<&str> = text[close + 2..].split_whitespace().collect();
                let (Some(user), Some(system)) = (
                    rest.get(11).and_then(|v| v.parse::<u64>().ok()),
                    rest.get(12).and_then(|v| v.parse::<u64>().ok()),
                ) else {
                    continue;
                };
                let delay = std::fs::read_to_string(entry.path().join("schedstat"))
                    .ok()
                    .and_then(|t| t.split_whitespace().nth(1)?.parse::<u64>().ok())
                    .unwrap_or(0);
                all.insert(
                    tid,
                    (text[open + 1..close].to_string(), user + system, delay),
                );
            }
            all
        };
        let built = build_full(&hooks).expect("the full-size Planet builds");
        eprintln!("PROFILE {}", built.setup.map.relief().peak);
        let mut script = Script::full();
        script.stream_slice = crate::scene_worker::BACKED_UP_SLICE;
        let Built { world, setup, .. } = built;
        world.set_backed_up_slice(script.stream_slice);
        world.count_soft_misses();
        world.time_scene_thread();
        let mut no_gpu = NoGpu;
        let mut session = Session::new(world, &mut no_gpu, BUDGETS.frame_time_p99_ms);
        let course = Course::of(&setup.spawn);
        eprintln!(
            "GROUND {}",
            course.ground(&setup.map, script.flight).summary()
        );
        session
            .cold_start(&setup, &script)
            .unwrap_or_else(|e| panic!("the cold start stopped: {e}"));
        let spawn = setup.spawn;
        let cap = script.between_cap;
        let speed = FLIGHT_METRES_PER_SECOND * VOXELS_PER_METRE;
        session
            .settle(&spawn, cap, "the cold start")
            .expect("settles");
        for name in FLIGHTS.iter().filter(|n| wanted.iter().any(|w| w == **n)) {
            let before = threads();
            let began = Instant::now();
            let path = match *name {
                "flight at 2 m" => session.path(name, script.flight, |world: &World, t: f64| {
                    course.along(world, course.ahead, FLIGHT_METRES_PER_SECOND * t, 0.0)
                }),
                "flight at 50 m" => session.path(name, script.flight, |world: &World, t: f64| {
                    course.along(
                        world,
                        course.right,
                        FLIGHT_METRES_PER_SECOND * t,
                        HIGH_METRES * VOXELS_PER_METRE,
                    )
                }),
                "vertical take-off" => session.path(name, script.take_off, |_, t| Camera {
                    position: std::array::from_fn(|a| {
                        spawn.position[a] + spawn.horizon_up[a] * speed * t
                    }),
                    ..spawn
                }),
                other => panic!("no profile of {other}"),
            }
            .unwrap_or_else(|e| panic!("{name} stopped: {e}"));
            let wall = began.elapsed().as_secs_f64();
            let after = threads();
            // CPU seconds over the path by thread name (loader workers grouped), and the busiest
            // thread of each name.
            // The run delay is the time the threads were runnable and waited for a core: with the
            // CPU it says whether a thread that is not at 100% waited for a core or for work.
            let mut by_name: BTreeMap<String, (f64, f64, usize, f64, f64)> = BTreeMap::new();
            for (tid, (name, ticks, delay)) in &after {
                let (was, delayed) = before.get(tid).map_or((0, 0), |(_, t, d)| (*t, *d));
                let seconds = ticks.saturating_sub(was) as f64 / 100.0;
                let delay_s = delay.saturating_sub(delayed) as f64 / 1e9;
                let key = if name.starts_with("ring loader") {
                    "ring loader".to_string()
                } else {
                    name.clone()
                };
                let e = by_name.entry(key).or_default();
                e.0 += seconds;
                if seconds > e.1 {
                    e.1 = seconds;
                    e.4 = delay_s;
                }
                e.2 += 1;
                e.3 += delay_s;
            }
            eprintln!(
                "PATH {name}: {wall:.1} s wall, frame cpu p99 {:.2} ms (mean {:.2}, worst {:.2}), soft-miss frames {} (lag {}, loader {}), lag max {:.2} d0",
                path.frame_cpu.p99_ms,
                path.frame_cpu.mean_ms,
                path.frame_cpu.worst_ms,
                path.camera_soft_miss_frames,
                path.camera_soft_miss_lag_side,
                path.camera_soft_miss_loader_side,
                path.scene_lag_d0_max
            );
            eprintln!(
                "  loader: generated {} arrived {} queue mean {:.0} max {}, generating {:.1} s held back {:.1} s",
                path.generated_bricks,
                path.arrived_bricks,
                path.loader_queue_mean,
                path.loader_queue_max,
                path.loader_generating_s,
                path.loader_held_back_s
            );
            let t = &path.scene_thread;
            eprintln!(
                "  scene thread: follow {:.0} ms, pack {:.0} (request {:.0}, receive {:.0}, hold {:.0}, take {:.0}, arrive {:.0} of which tree {:.0}), reband {:.0}, upload {:.0}, evict {:.0}, coarse {:.0}, hole scan {:.0}, far ring {:.2}",
                t.follow_ms,
                t.pack_ms,
                t.pack_request_ms,
                t.pack_receive_ms,
                t.pack_hold_ms,
                t.pack_take_ms,
                t.pack_arrive_ms,
                t.pack_select_ms,
                t.reband_ms,
                t.upload_ms,
                t.evict_ms,
                t.coarse_ms,
                t.hole_scan_ms,
                t.far_ring_ms
            );
            eprintln!(
                "  CPU by thread name over the path (seconds; busiest thread; threads; cores of wall; run delay: all of the name's threads, and the busiest's):"
            );
            let mut names: Vec<_> = by_name.into_iter().collect();
            names.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
            for (name, (seconds, busiest, n, delay, busiest_delay)) in names.iter().take(8) {
                eprintln!(
                    "    {name:<18} {seconds:>7.2} s  busiest {busiest:>6.2} s ({:>4.0}%)  {n:>3} threads  {:>5.2} cores  run delay {delay:>6.2} s (busiest {busiest_delay:>5.2} s, {:>4.0}% of wall)",
                    busiest / wall * 100.0,
                    seconds / wall,
                    busiest_delay / wall * 100.0
                );
            }
            session.settle(&spawn, cap, name).expect("settles");
        }
    }

    /// The sea-level crossing at full size, without a GPU (#213): the scene thread's longest round
    /// in each path, and the flips' updates held against the others'. The scene thread's rounds are
    /// the same work as on the 4090 (a frame's time is not, with no GPU). It runs the whole
    /// real-time run once, as the bench does: about 8 minutes.
    /// `cargo test --release -p client --bin client -- --ignored --nocapture sea_level_crossing`
    #[test]
    #[ignore = "generates the full-size world map and runs every path: about 8 minutes"]
    fn the_sea_level_crossing_round_at_full_size_is_no_longer_than_the_other_paths_worst() {
        let built = build_full(&GenHooks::default()).expect("the full-size Planet loads");
        let run = one_run(
            built,
            &mut NoGpu,
            &Script::full(),
            BUDGETS.frame_time_p99_ms,
        )
        .unwrap_or_else(|stopped| panic!("the run stopped at {}: {}", stopped.step, stopped.error));
        for p in &run.paths {
            eprintln!(
                "{:<20} longest scene round {:>8.2} ms, update {:>8.2} ms, cap flips {} (longest {:.2} ms), scene {:.1} MiB, backlog at most {} nodes, {} absorbing updates over {:.0} ms (follow {:.0} ms, pack {:.0} ms, publish {:.0} ms in {} frames); holes {}",
                p.name,
                p.scene_round_max_ms,
                p.scene_update_max_ms,
                p.cap_flips,
                p.cap_flip_max_ms,
                p.scene_used_peak_mib,
                p.backlog_peak,
                p.absorb_updates,
                p.absorb_ms,
                p.scene_thread.follow_ms,
                p.scene_thread.pack_ms,
                p.scene_thread.upload_ms,
                p.frames,
                p.holes,
            );
        }
        for p in &run.paths {
            eprintln!(
                "{}: {:.1} s, soft misses {:.0} a frame, settle {:?}",
                p.name, p.seconds, p.soft_misses_per_frame, p.settle
            );
        }
        let crossing = run
            .paths
            .iter()
            .find(|p| p.name == "sea-level crossing")
            .expect("the crossing is a path");
        // The paths in which no flip was absorbed: the update of an ordinary follow is what the
        // flip's updates are held against. A flip's absorbing goes on into the path after the
        // crossing, so the flips' longest update is the longest of any path's `cap_flip_max_ms`.
        let ordinary = |of: fn(&PathReport) -> f64| {
            run.paths
                .iter()
                .filter(|p| p.cap_flip_max_ms == 0.0)
                .map(of)
                .fold(0.0, f64::max)
        };
        let (ordinary_update, ordinary_round) = (
            ordinary(|p| p.scene_update_max_ms),
            ordinary(|p| p.scene_round_max_ms),
        );
        let flip_update = run
            .paths
            .iter()
            .map(|p| p.cap_flip_max_ms)
            .fold(0.0, f64::max);
        eprintln!(
            "sea-level crossing: the flips' longest update {flip_update:.2} ms ({} flips); the \
             crossing's longest update {:.2} ms and round {:.2} ms (any update of an ordinary \
             follow, which varies by a few percent from run to run); the other paths' longest \
             update {ordinary_update:.2} ms and round {ordinary_round:.2} ms",
            crossing.cap_flips, crossing.scene_update_max_ms, crossing.scene_round_max_ms,
        );
        assert_eq!(crossing.holes, 0);
        let held = run
            .paths
            .iter()
            .find(|p| p.name == "held under the sea")
            .expect("the held camera is a path");
        eprintln!(
            "held under the sea: {:.1} s, scene peak {:.1} MiB (at the end {:.1}) in {:?}; holes {}",
            held.seconds,
            held.scene_used_peak_mib,
            held.scene_used_end_mib,
            held.scene_level_bricks_end,
            held.holes
        );
        // The crossing's memory is the gate's: its release at the bottom makes the scene again
        // there, and a camera under the sea has the cap of the sea's sphere (#226), not the wide
        // scene (552 to 572 MiB before it).
        let scene_limit = if machine::profile().is_low_end() {
            BUDGETS.low_end_scene_mib
        } else {
            BUDGETS.scene_mib
        };
        assert!(
            crossing.scene_used_peak_mib <= scene_limit,
            "the crossing's scene peaked at {:.1} MiB, over the {scene_limit} MiB gate",
            crossing.scene_used_peak_mib,
        );
        // The cap goes off in the held path (8 m/s: no release, so the scene follows the camera
        // under the sea and flips) and comes on again in the crossing: the dive at 50 m/s gives
        // its depth back at the bottom, and the scene made again there has the cap off already.
        assert!(crossing.cap_flips >= 1, "the crossing's cap came on again");
        assert!(held.cap_flips >= 1, "the held camera's cap went off");
        assert_eq!(held.holes, 0);
        assert!(
            held.scene_used_peak_mib <= scene_limit,
            "the held camera's scene peaked at {:.1} MiB, over the {scene_limit} MiB gate",
            held.scene_used_peak_mib,
        );
        // The bound is loose since #168: an "ordinary" update now includes the follow step right
        // after a step of the speed scale's depth (550 to 718 ms on the 4090 at `0f5a936`, 504 to 665
        // in the orchestrator's later runs, against 304 to 476 before it: millions of queue entries
        // come due at once), so a regression in #213's flip
        // update (214 to 284 ms there) of up to that much would not fail this.
        assert!(
            flip_update <= ordinary_update,
            "a flip's update is {flip_update:.2} ms, over the other paths' {ordinary_update:.2} ms"
        );
    }

    /// The camera held under the sea at full size, without a GPU (#226): the cold start, and then
    /// only that path, to see its scene's peak in a few minutes. The whole run does it too (the test
    /// above), with the other paths' numbers.
    /// `cargo test --release -p client --bin client -- --ignored --nocapture held_under_the_sea`
    #[test]
    #[ignore = "generates the full-size world map: about 5 minutes"]
    fn a_camera_held_under_the_sea_at_full_size_keeps_the_scene_within_the_gate() {
        let built = build_full(&GenHooks::default()).expect("the full-size Planet loads");
        let Built { world, setup, .. } = built;
        let script = Script::full();
        world.set_backed_up_slice(script.stream_slice);
        world.count_soft_misses();
        world.time_scene_thread();
        let mut gpu = NoGpu;
        let mut session = Session::new(world, &mut gpu, BUDGETS.frame_time_p99_ms);
        let (_, _) = session.cold_start(&setup, &script).expect("the cold start");
        session
            .settle(&setup.spawn, script.between_cap, "the cold start")
            .expect("settled");
        let held = session
            .held_under_the_sea(&setup.spawn, setup.sea)
            .expect("the held path");
        eprintln!(
            "held under the sea: {:.1} s, scene peak {:.1} MiB (at the end {:.1}) in {:?}; \
             holes {}, absorbing {} updates, flips {}",
            held.seconds,
            held.scene_used_peak_mib,
            held.scene_used_end_mib,
            held.scene_level_bricks_end,
            held.holes,
            held.absorb_updates,
            held.cap_flips
        );
        assert_eq!(held.holes, 0);
        let scene_limit = if machine::profile().is_low_end() {
            BUDGETS.low_end_scene_mib
        } else {
            BUDGETS.scene_mib
        };
        assert!(
            held.scene_used_peak_mib <= scene_limit,
            "the held camera's scene peaked at {:.1} MiB, over the {scene_limit} MiB gate",
            held.scene_used_peak_mib,
        );
    }

    /// A run that cannot finish says at which step, and why: here the cold start, with no time to
    /// fill. It is in `.github/real-thread-tests.txt` with the smoke test (it has threads).
    #[test]
    fn a_run_that_stops_names_the_step_it_was_at() {
        let _alone = crate::streaming_tests::machine_to_itself();
        let built = build_test(&GenHooks::default()).expect("the test Planet builds");
        let script = Script {
            fill_cap: Duration::ZERO,
            ..Script::short()
        };
        let stopped = match one_run(built, &mut NoGpu, &script, BUDGETS.frame_time_p99_ms) {
            Ok(_) => panic!("a cold start with no time cannot finish"),
            Err(stopped) => stopped,
        };
        assert_eq!(stopped.step, "cold start");
        assert!(stopped.error.to_string().contains("not complete"));
    }
}
