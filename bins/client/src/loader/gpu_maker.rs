//! The GPU brick fill (#562) behind the loader's region jobs (#768). Where it is wanted
//! ([`wanted`]) it makes the regions of bricks, of the levels below [`LEVELS_TAKEN`] that
//! [`Planet::fills`], that are plain ([`Planet::plain`]) or that only the vines' skin keeps from
//! being plain: there a builder lays the skin on the fill's bricks ([`Planet::lay_skin`]). It
//! refuses the rest, which the CPU makes.
//!
//! No call of the maker waits for a region: it sends and receives on channels, and holds the lock
//! of the waiting regions only to change them. One thread checks and asks the fill, and a few
//! build the families from what comes back, the most urgent region first. They read the fill's
//! classes where the CPU would ask the generator whether a brick is air or solid
//! ([`FillSource`]).
//!
//! Above level 0 the generator is asked which bricks are solid or air all the way down, as on
//! the CPU: the fill's classes are those of its own level only. At level 0 the bricks that touch
//! a region's six faces are asked about too. By default the GPU only
//! classes them ([`render::fill::FillService::ask_edged`]); with `--gpu-edges cpu`, or where the
//! layer is not plain, the CPU is asked about each one that a family needs.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::{self, AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use brick_store::{
    Brick, BrickCoord, BrickSource, Family, MakerPoll, RegionAsk, RegionDone, RegionMaker,
    WaterEntry, Withdraw,
};
use planet_gen::planet::Planet;
use planet_gen::planet::plain::{NotPlain, Region as Box3};
use render::fill::{Asked, Class, FillService, Next, RegionFill, Side};
use render::overlay::GroundChoice;

use super::RegionCounts;

/// `--gpu-regions on|off`, as [`NOT_GIVEN`], [`SWITCHED_ON`] or [`SWITCHED_OFF`].
static SWITCH: AtomicU8 = AtomicU8::new(NOT_GIVEN);
const NOT_GIVEN: u8 = 0;
const SWITCHED_ON: u8 = 1;
const SWITCHED_OFF: u8 = 2;
/// `--gpu-edges cpu`: the CPU is asked about the bricks beside a region.
static CPU_EDGES: AtomicBool = AtomicBool::new(false);
/// The regions held at once, fixed; 0 follows what the maker finishes ([`held_for`]).
static WANTED: AtomicUsize = AtomicUsize::new(0);

/// Takes `--gpu-regions on|off` and `--gpu-edges gpu|cpu` out of `args`.
///
/// # Panics
///
/// If a flag has no such value.
pub fn take_flags(args: &mut Vec<String>) {
    let mut take = |flag: &str, yes: &str, no: &str| {
        let at = args.iter().position(|a| a == flag)?;
        let value = args.get(at + 1).cloned().unwrap_or_default();
        assert!(value == yes || value == no, "{flag} takes {yes} or {no}");
        args.drain(at..at + 2);
        Some(value == yes)
    };
    if let Some(on) = take("--gpu-regions", "on", "off") {
        let switch = if on { SWITCHED_ON } else { SWITCHED_OFF };
        SWITCH.store(switch, Ordering::Relaxed);
        // The maker is asked by region.
        if on {
            super::turn_region_jobs_on();
        }
    }
    if let Some(cpu) = take("--gpu-edges", "cpu", "gpu") {
        CPU_EDGES.store(cpu, Ordering::Relaxed);
    }
    if let Some(at) = args.iter().position(|a| a == "--gpu-wanted") {
        let regions = args.get(at + 1).and_then(|v| v.parse().ok());
        let regions: usize = regions.expect("--gpu-wanted takes a number of regions");
        WANTED.store(regions, Ordering::Relaxed);
        args.drain(at..at + 2);
    }
}

/// Whether the GPU makes the ground on this machine when neither the command line nor the player
/// says (#562): **the one place of the default**. Off everywhere for now (2027-01-02): the GPU
/// answers 150 to 500 ms after it is asked, so a fast low flight had coarse ground under the
/// camera in two frames of three on the 4090, against one in a hundred on the processor. It is to
/// be on again for every PC but a low-end one ([`machine::Profile::is_low_end`]) when that flight
/// is as sharp as on the processor.
pub fn default_for(_profile: &machine::Profile) -> bool {
    false
}

/// Whether the player may choose the GPU. **On** since ground made from tiles (#777) is in: before
/// it, the GPU's ground and the processor's differed by a few Voxels where they met, which left
/// thin gaps. Off would grey out the setting's "GPU", with [`GPU_NOT_READY`] under it, and leave
/// `Automatic` on the processor.
pub const GPU_CHOICE_READY: bool = true;

/// What the panel says while [`GPU_CHOICE_READY`] is off.
pub const GPU_NOT_READY: &str = "not ready yet";

/// Why the GPU does, or does not, make ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    CommandLine,
    Setting,
    Default,
    /// The setting asks for the GPU, which cannot be chosen yet ([`GPU_CHOICE_READY`]).
    NotReady,
}

/// Whether the GPU makes the plain regions of ground of a loader, and why. A loader with a GPU
/// works by region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    pub gpu: bool,
    pub why: Why,
}

/// The decision for the player's `setting` on this machine, with this launch's command line.
pub fn decision(setting: GroundChoice) -> Decision {
    let switch = match SWITCH.load(Ordering::Relaxed) {
        SWITCHED_ON => Some(true),
        SWITCHED_OFF => Some(false),
        _ => None,
    };
    decide(
        switch,
        setting,
        GPU_CHOICE_READY,
        default_for(&machine::profile()),
    )
}

/// The command line's `switch` wins over the player's `setting`; `Automatic` follows
/// `by_default`. The GPU is not used before it is `ready` unless the command line says so.
fn decide(switch: Option<bool>, setting: GroundChoice, ready: bool, by_default: bool) -> Decision {
    let (gpu, why) = match (switch, setting) {
        (Some(gpu), _) => (gpu, Why::CommandLine),
        (None, GroundChoice::Automatic) => (by_default && ready, Why::Default),
        (None, GroundChoice::Gpu) if ready => (true, Why::Setting),
        (None, GroundChoice::Gpu) => (false, Why::NotReady),
        (None, GroundChoice::Processor) => (false, Why::Setting),
    };
    Decision { gpu, why }
}

/// Where a maker that was asked to start has got to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum MakerState {
    #[default]
    Starting,
    Running,
    /// The GPU was never of use, and why: the processor makes all ground.
    Unsupported(String),
    /// The GPU was of use and is no longer, and why.
    Stopped(String),
}

/// A count with its thousands apart: 3,120.
fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// What the panel says is in use: `maker` is the loader's GPU maker, if it was made with one, and
/// `counts` what the loader has done by region.
pub fn status(decision: Decision, maker: Option<&MakerState>, counts: RegionCounts) -> String {
    let said = match decision.why {
        Why::CommandLine => " (set on the command line, which wins)",
        _ => "",
    };
    if !decision.gpu {
        return match decision.why {
            Why::NotReady => "Processor: GPU ground is not ready yet".to_string(),
            _ => format!("Processor{said}"),
        };
    }
    match maker {
        None | Some(MakerState::Starting) => format!("Processor, while the GPU starts{said}"),
        Some(MakerState::Unsupported(why)) => {
            format!("Processor: this GPU has no suitable support ({why})")
        }
        Some(MakerState::Stopped(why)) => format!("Processor: the GPU stopped working ({why})"),
        Some(MakerState::Running) if counts.lost > 0 => {
            "Processor: the GPU stopped working".to_string()
        }
        Some(MakerState::Running) => format!(
            "GPU, {} regions; processor, {} (rivers, lakes, caves and the farthest ground){said}",
            count(counts.made_outside),
            count(counts.made_here),
        ),
    }
}

const REASONS: [(NotPlain, &str); 7] = [
    (NotPlain::Deep, "deep"),
    (NotPlain::Water, "water"),
    (NotPlain::Glacier, "glacier"),
    (NotPlain::Cave, "cave"),
    (NotPlain::Formation, "formation"),
    (NotPlain::Vines, "vines"),
    (NotPlain::Level, "level"),
];

/// The maker takes the levels of ground below this one (#562). From level 6 up the GPU saves
/// almost nothing, and one region holds a builder for 0.3 to 0.8 s: the processor makes them.
const LEVELS_TAKEN: usize = 6;

/// The maker holds what it finishes in this long, at the rates measured: a region it is given does
/// not wait much longer than this, however slow the GPU or the builders are.
const HORIZON: Duration = Duration::from_millis(200);
/// The regions held until the GPU's rate is known: enough for a batch or two.
const PROBE: usize = 8;
/// The busy time that one sample of the GPU's rate is measured over.
const SAMPLE: Duration = Duration::from_millis(50);

/// The most regions the maker ever holds: enough to keep a fast GPU fed, held to what the
/// machine can build families for and keep the fills of (up to 1 MiB each).
fn most_held(profile: &machine::Profile) -> usize {
    let by_memory = usize::try_from(profile.memory / (64 * machine::MIB)).unwrap_or(usize::MAX);
    (24 * profile.threads).min(by_memory).clamp(16, 384)
}

/// The regions to hold for a GPU that finishes `per_s` regions a second, and `builders` threads
/// that each take `build` for the families of one. A held region waits for the slower of the two:
/// with a fast GPU and busy builders, one that is held is one that an idle worker does not make.
/// The builders' share is never below one region each, so that none waits for the next.
fn held_for(per_s: f64, build: Option<Duration>, builders: usize, most: usize) -> usize {
    let filled = (per_s * HORIZON.as_secs_f64()).ceil() as usize;
    let built = build.map_or(most, |build| {
        let regions = (builders as u128 * HORIZON.as_nanos()).div_ceil(build.as_nanos().max(1));
        usize::try_from(regions).unwrap_or(most).max(builders)
    });
    filled.min(built).clamp(1, most)
}

/// The time a builder takes for the families of a region, of those built lately.
#[derive(Debug, Default)]
struct Building {
    mean: Option<Duration>,
    regions: u64,
    ns: u64,
}

impl Building {
    /// Says that the builders have built `regions` in `ns`, in all. A new mean once there are
    /// `sample` regions more than at the last one.
    fn note(&mut self, regions: u64, ns: u64, sample: u64) -> Option<Duration> {
        let more = regions.saturating_sub(self.regions);
        if more >= sample.max(1) {
            let lately = Duration::from_nanos(ns.saturating_sub(self.ns) / more);
            self.mean = Some(self.mean.map_or(lately, |then| (then + lately) / 2));
            self.regions = regions;
            self.ns = ns;
        }
        self.mean
    }
}

/// The regions a second that the GPU finishes, measured only while it has some.
#[derive(Debug, Default)]
struct Rate {
    per_s: Option<f64>,
    since: Option<Instant>,
    busy: Duration,
    done: usize,
}

impl Rate {
    /// Says that `done` regions came back by `now`, and whether the GPU has some still. A new
    /// rate once there is a sample's worth of busy time.
    fn note(&mut self, now: Instant, done: usize, busy: bool) -> Option<f64> {
        if let Some(since) = self.since {
            self.busy += now.saturating_duration_since(since);
        }
        self.since = busy.then_some(now);
        self.done += done;
        if self.busy < SAMPLE {
            return None;
        }
        let sample = self.done as f64 / self.busy.as_secs_f64();
        let per_s = self.per_s.map_or(sample, |then| (then + sample) / 2.0);
        self.per_s = Some(per_s);
        self.busy = Duration::ZERO;
        self.done = 0;
        Some(per_s)
    }
}

/// Times are in ns, summed over regions.
#[derive(Debug, Default)]
struct Counters {
    refused: [AtomicU64; REASONS.len()],
    accepted: AtomicU64,
    /// Of the accepted ones, those with the vines' skin to lay.
    skinned: AtomicU64,
    answered: AtomicU64,
    edged_regions: AtomicU64,
    cpu_edge_regions: AtomicU64,
    cpu_edge_bricks: AtomicU64,
    families: AtomicU64,
    dressed: AtomicU64,
    plain_ns: AtomicU64,
    /// From the ask of the fill to its answer.
    gpu_wait_ns: AtomicU64,
    /// From the fill's answer to a thread taking it up.
    queue_ns: AtomicU64,
    edge_ns: AtomicU64,
    dress_ns: AtomicU64,
    make_ns: AtomicU64,
    skin_ns: AtomicU64,
    /// From the loader's ask to the answer to it.
    total_ns: AtomicU64,
}

fn add(counter: &AtomicU64, from: Instant) {
    let ns = u64::try_from(from.elapsed().as_nanos()).unwrap_or(u64::MAX);
    counter.fetch_add(ns, Ordering::Relaxed);
}

/// One filled region as a source of bricks of its level.
#[derive(Debug)]
struct FillSource<'a> {
    planet: &'a Planet,
    fill: &'a RegionFill,
    /// The first brick of the region itself, and its bricks a side.
    core: [i32; 3],
    side: i32,
    /// The region's ground wears the vines' skin, which the fill does not draw.
    skin: bool,
    counters: &'a Counters,
}

/// Whether every Voxel of the brick is solid.
fn full(class: Class<'_>) -> bool {
    match class {
        Class::Air => false,
        Class::Solid(_) => true,
        Class::Mixed(voxels) => voxels.iter().all(|&v| v != 0),
    }
}

impl FillSource<'_> {
    /// The brick's place in the fill, if it is in it.
    fn index(&self, coord: BrickCoord) -> Option<usize> {
        let box3 = self.fill.region;
        let n = box3.bricks as i32;
        let [x, y, z] = std::array::from_fn(|a| coord.0[a] - box3.first[a]);
        [x, y, z]
            .iter()
            .all(|a| (0..n).contains(a))
            .then(|| (x + n * (y + n * z)) as usize)
    }

    fn inside(&self, coord: BrickCoord) -> bool {
        (0..3).all(|a| (0..self.side).contains(&(coord.0[a] - self.core[a])))
    }

    /// Whether some part of the brick of level 0 is at or under sea level.
    fn reaches_sea(&self, coord: BrickCoord) -> bool {
        let nearest = coord.0.map(|c| {
            let low = f64::from(c) * 8.0;
            0.0_f64.clamp(low, low + 8.0)
        });
        let sea = self.planet.sea_radius();
        nearest.iter().map(|c| c * c).sum::<f64>() <= sea * sea
    }
}

impl FillSource<'_> {
    fn level(&self) -> usize {
        usize::from(self.fill.region.level)
    }

    /// The terrain of the brick: the fill's, with the vines' skin where the region has it.
    fn ground(&self, level: usize, coord: BrickCoord) -> Brick {
        assert!(
            level == self.level() && self.inside(coord),
            "not of this region"
        );
        let index = self.index(coord).expect("a brick of the fill");
        let mut brick = self.fill.filled(index).brick();
        if self.skin {
            let laying = Instant::now();
            self.planet.lay_skin(level, coord, &mut brick);
            add(&self.counters.skin_ns, laying);
        }
        brick
    }
}

/// At level 0 the fill itself says which bricks of the region are solid; its only water is the
/// sea's, so a brick wholly over sea level has none. Above level 0, those answers are about the
/// Voxels of level 0 under a brick, which the fill did not make: the generator is asked, as for
/// the CPU's bricks.
impl BrickSource for FillSource<'_> {
    fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
        let mut brick = self.ground(level, coord);
        let dressing = Instant::now();
        self.planet.dress(level, coord, &mut brick);
        add(&self.counters.dress_ns, dressing);
        self.counters.dressed.fetch_add(1, Ordering::Relaxed);
        brick
    }

    fn two_pass(&self, level: usize) -> bool {
        self.planet.two_pass(level)
    }

    fn ground_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.ground(level, coord)
    }

    fn has_plants(&self, level: usize, coord: BrickCoord, ground: &Brick) -> bool {
        self.planet.has_plants(level, coord, ground)
    }

    fn solid_below(&self, level: usize, coord: BrickCoord) -> bool {
        if level == 0
            && self.level() == 0
            && let Some(index) = self.index(coord)
        {
            return full(self.fill.class(index));
        }
        let asking = Instant::now();
        let solid = self.planet.solid_below(level, coord);
        add(&self.counters.edge_ns, asking);
        self.counters
            .cpu_edge_bricks
            .fetch_add(1, Ordering::Relaxed);
        solid
    }

    fn air_below(&self, level: usize, coord: BrickCoord) -> bool {
        self.planet.air_below(level, coord)
    }

    /// As the CPU's source does (#544): no answer of level 0 says that a brick is air.
    fn builds_to_find_air(&self) -> bool {
        true
    }

    // The only water of the fill is the sea's: a brick of it wholly over sea level has none.
    fn water_in_reach(&self, level: usize, coord: BrickCoord) -> bool {
        (level > 0 || self.index(coord).is_none() || self.reaches_sea(coord))
            && self.planet.water_surface_in_reach(level, coord)
    }

    fn see_through(&self, level: usize, coord: BrickCoord) -> bool {
        self.planet.see_through(level, coord)
    }

    fn clear_water(&self, level: usize, coord: BrickCoord) -> bool {
        (level > 0 || !self.inside(coord) || self.reaches_sea(coord))
            && self.planet.clear_water(level, coord)
    }

    fn water(&self, level: usize, coord: BrickCoord, brick: &Brick) -> Option<WaterEntry> {
        self.planet.water_entry(level, coord, brick)
    }
}

/// The families asked for of one region, from `fill`; `None` once `stop` is said, which is looked
/// at before each family, so that a stop waits for no more than the one in hand.
fn families(
    planet: &Planet,
    ask: &RegionAsk,
    fill: &RegionFill,
    skin: bool,
    counters: &Counters,
    stop: &AtomicBool,
) -> Option<Vec<Family>> {
    let source = FillSource {
        planet,
        fill,
        core: ask.region.coord.map(|c| c << ask.region.shift),
        side: 1 << ask.region.shift,
        skin,
        counters,
    };
    ask.families
        .iter()
        .map(|family| {
            if stop.load(Ordering::Acquire) {
                return None;
            }
            let made = Family::make(&source, ask.region.level + 1, family.parent, family.held);
            counters.families.fetch_add(1, Ordering::Relaxed);
            Some(made)
        })
        .collect()
}

/// The box of bricks to fill for `ask`: its own, or one brick wider all round.
fn box_of(ask: &RegionAsk, wider: bool) -> Box3 {
    let margin = i32::from(wider);
    Box3 {
        // A level past the fill's is refused by name ([`NotPlain::Level`]).
        level: u8::try_from(ask.region.level).unwrap_or(u8::MAX),
        first: ask.region.coord.map(|c| (c << ask.region.shift) - margin),
        bricks: (1 << ask.region.shift) + 2 * margin as u32,
    }
}

enum Message {
    Start(Arc<FillService>, Arc<Planet>),
    Ask(Vec<RegionAsk>, Instant),
    Cancel(Vec<u64>),
    /// The run is done with the maker: what is in flight is dropped.
    Stop,
}

/// How a region is filled: whether the vines' skin is to be laid on it, and whether the fill
/// is asked to class the layer beside it too; why not, if the fill cannot make it.
fn check(planet: &Planet, ask: &RegionAsk, cpu_edges: bool) -> Result<(bool, bool), NotPlain> {
    let skin = match planet.plain(box_of(ask, false)) {
        Ok(()) => false,
        Err(NotPlain::Vines) => true,
        Err(why) => return Err(why),
    };
    // Only level 0 reads the classes of the layer (see [`FillSource`]). The skin changes no
    // brick's class.
    let wider = ask.region.level == 0
        && !cpu_edges
        && matches!(
            planet.plain(box_of(ask, true)),
            Ok(()) | Err(NotPlain::Vines)
        );
    Ok((skin, wider))
}

/// A region that the fill has answered, for a thread to build.
#[derive(Debug)]
struct Work {
    planet: Arc<Planet>,
    ask: RegionAsk,
    fill: RegionFill,
    skin: bool,
    asked: Instant,
    filled: Instant,
}

/// The regions that wait for a builder, and what is known of those that no longer wait.
#[derive(Debug, Default)]
struct Queue {
    /// By urgency, then by id, which is the order of the asks: a builder takes the first.
    waiting: BTreeMap<(u64, u64), Work>,
    /// The asks that a builder has taken up and the loader has not had the answer to: they are
    /// not given back.
    begun: HashSet<u64>,
    /// Asks given back before they came to wait: they are not to.
    withdrawn: HashSet<u64>,
    /// No more regions come: a builder that finds none ends.
    closed: bool,
}

/// The [`Queue`], and the builders that wait at it.
#[derive(Debug, Default)]
struct Waiting {
    queue: Mutex<Queue>,
    more: Condvar,
}

impl Waiting {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().expect("no holder panics")
    }

    fn add(&self, work: Work) {
        let mut queue = self.lock();
        let id = work.ask.id;
        if !queue.withdrawn.remove(&id) {
            queue.waiting.insert((work.ask.urgency, id), work);
            self.more.notify_one();
        }
    }

    /// The most urgent region that waits, once there is one; `None` if none will come.
    fn next(&self) -> Option<Work> {
        let mut queue = self.lock();
        loop {
            if let Some((_, work)) = queue.waiting.pop_first() {
                queue.begun.insert(work.ask.id);
                return Some(work);
            }
            if queue.closed {
                return None;
            }
            queue = self.more.wait(queue).expect("no holder panics");
        }
    }

    /// Takes the ask `id` out, and keeps it out, unless a builder has taken it up.
    fn withdraw(&self, id: u64) -> bool {
        let mut queue = self.lock();
        if queue.begun.contains(&id) {
            return false;
        }
        queue.withdrawn.insert(id);
        queue.waiting.retain(|&(_, waits), _| waits != id);
        true
    }

    /// The asks `ids` wait no longer.
    fn remove(&self, ids: &[u64]) {
        let mut queue = self.lock();
        queue.waiting.retain(|&(_, id), _| !ids.contains(&id));
    }

    fn close(&self) {
        self.lock().closed = true;
        self.more.notify_all();
    }
}

#[derive(Debug)]
struct Shared {
    wanted: AtomicUsize,
    /// The levels the Planet fills, from 0; none before the start.
    levels: AtomicUsize,
    /// The highest `wanted` has been, for the report.
    most_wanted: AtomicUsize,
    /// The regions that wait for a builder.
    waiting: Waiting,
    /// The threads that build families and are alive: with none, the maker is gone.
    builders: AtomicUsize,
    counters: Counters,
    service: Mutex<Option<Arc<FillService>>>,
    state: Mutex<MakerState>,
    /// The maker's threads, for [`Handle::stop`] to wait for. Not the one that sets the GPU up:
    /// a driver may take long, or for ever, and the caller of `stop` is the frame thread.
    threads: Mutex<Vec<JoinHandle<()>>>,
    /// Said by [`Handle::stop`] to a setup that is still going, and to the builders, which then
    /// make no more.
    stopping: AtomicBool,
}

impl Shared {
    /// Says how many regions the maker wants to hold.
    fn want(&self, regions: usize) {
        self.wanted.store(regions, Ordering::Relaxed);
        self.most_wanted.fetch_max(regions, Ordering::Relaxed);
    }

    fn service(&self) -> Option<Arc<FillService>> {
        self.service.lock().expect("no holder panics").clone()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, MakerState> {
        self.state.lock().expect("no holder panics")
    }

    fn keep(&self, thread: JoinHandle<()>) {
        self.threads.lock().expect("no holder panics").push(thread);
    }
}

/// The maker the loader holds.
#[derive(Debug)]
pub struct GpuMaker {
    messages: Sender<Message>,
    done: Receiver<RegionDone>,
    shared: Arc<Shared>,
}

/// What the run holds of the maker: it gives it the device when there is one, and reads its
/// counters.
#[derive(Clone, Debug)]
pub struct Handle {
    messages: Sender<Message>,
    shared: Arc<Shared>,
}

/// A maker that wants nothing until [`Handle::start`].
pub fn maker() -> (GpuMaker, Handle) {
    let (messages, inbox) = mpsc::channel();
    let (done, answers) = mpsc::channel();
    let shared = Arc::new(Shared {
        wanted: AtomicUsize::new(0),
        levels: AtomicUsize::new(0),
        most_wanted: AtomicUsize::new(0),
        waiting: Waiting::default(),
        builders: AtomicUsize::new(0),
        counters: Counters::default(),
        service: Mutex::default(),
        state: Mutex::default(),
        threads: Mutex::default(),
        stopping: AtomicBool::new(false),
    });
    for _ in 0..machine::bulk_threads() {
        spawn_builder(done.clone(), shared.clone());
    }
    let of_dispatch = shared.clone();
    let thread = std::thread::Builder::new()
        .name("gpu regions".to_string())
        .spawn(move || dispatch(&inbox, &done, &of_dispatch))
        .expect("a thread");
    shared.keep(thread);
    let handle = Handle {
        messages: messages.clone(),
        shared: shared.clone(),
    };
    let maker = GpuMaker {
        messages,
        done: answers,
        shared,
    };
    (maker, handle)
}

/// Counts a builder as dead however its thread ends.
struct Alive(Arc<Shared>);

impl Drop for Alive {
    fn drop(&mut self) {
        self.0.builders.fetch_sub(1, Ordering::Release);
    }
}

fn spawn_builder(done: Sender<RegionDone>, shared: Arc<Shared>) {
    shared.builders.fetch_add(1, Ordering::Release);
    let alive = Alive(shared.clone());
    let thread = std::thread::Builder::new()
        .name("gpu families".to_string())
        .spawn(move || {
            // As the loader's workers, so that the maker takes no CPU from a frame.
            crate::priority::lower_current_thread();
            build(&done, &alive.0);
        })
        .expect("a thread");
    shared.keep(thread);
}

/// Closes the queue however the dispatch thread ends, so that the builders end.
struct Closing<'a>(&'a Waiting);

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// A region that the fill has been asked for.
struct Flying {
    ask: RegionAsk,
    fill: Asked,
    skin: bool,
    asked: Instant,
    since: Instant,
}

fn dispatch(inbox: &Receiver<Message>, done: &Sender<RegionDone>, shared: &Shared) {
    let _closing = Closing(&shared.waiting);
    let mut started: Option<(Arc<FillService>, Arc<Planet>)> = None;
    let mut flying: HashMap<u64, Flying> = HashMap::new();
    let mut rate = Rate::default();
    let mut building = Building::default();
    let builders = machine::bulk_threads();
    let most = most_held(&machine::profile());
    loop {
        let message = if flying.is_empty() {
            inbox.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            inbox.recv_timeout(Duration::from_micros(200))
        };
        match message {
            Ok(Message::Start(service, planet)) => started = Some((service, planet)),
            Ok(Message::Ask(batch, asked)) => {
                // Nothing is asked before the start.
                let Some((service, planet)) = &started else {
                    continue;
                };
                let checking = Instant::now();
                let cpu_edges = CPU_EDGES.load(Ordering::Relaxed);
                let checked = machine::par_map(&batch, 1, machine::bulk_threads(), |ask| {
                    check(planet, ask, cpu_edges)
                });
                add(&shared.counters.plain_ns, checking);
                for (ask, checked) in batch.into_iter().zip(checked) {
                    let (skin, wider) = match checked {
                        Ok(how) => how,
                        Err(why) => {
                            let at = REASONS.iter().position(|r| r.0 == why).expect("a reason");
                            shared.counters.refused[at].fetch_add(1, Ordering::Relaxed);
                            let _ = done.send(RegionDone {
                                id: ask.id,
                                families: None,
                            });
                            continue;
                        }
                    };
                    shared.counters.accepted.fetch_add(1, Ordering::Relaxed);
                    let region = [box_of(&ask, wider)];
                    let (fill, count) = if wider {
                        (service.ask_edged(&region), &shared.counters.edged_regions)
                    } else {
                        (service.ask(&region), &shared.counters.cpu_edge_regions)
                    };
                    // One the fill cannot make is the processor's.
                    let Ok(fill) = fill else {
                        let _ = done.send(RegionDone {
                            id: ask.id,
                            families: None,
                        });
                        continue;
                    };
                    count.fetch_add(1, Ordering::Relaxed);
                    let laid = u64::from(skin);
                    shared.counters.skinned.fetch_add(laid, Ordering::Relaxed);
                    let flies = Flying {
                        ask,
                        fill,
                        skin,
                        asked,
                        since: Instant::now(),
                    };
                    flying.insert(flies.ask.id, flies);
                }
            }
            Ok(Message::Cancel(ids)) => {
                // Dropping the ask stops the fill.
                let mut queue = shared.waiting.lock();
                for id in &ids {
                    flying.remove(id);
                    queue.withdrawn.remove(id);
                }
                queue.waiting.retain(|&(_, id), _| !ids.contains(&id));
            }
            // Nobody waits for what is in flight: dropping the asks stops the fill.
            Ok(Message::Stop) => return,
            Err(RecvTimeoutError::Timeout) => {}
            // The maker and its handle are gone: nobody waits for an answer.
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let Some((_, planet)) = &started else {
            continue;
        };
        let mut lost = false;
        let mut ready = Vec::new();
        for (&id, flies) in &mut flying {
            match flies.fill.poll() {
                Next::Ready(fill) => ready.push((id, Some(fill))),
                Next::NotYet => {}
                Next::Done => ready.push((id, None)),
                Next::Gone => lost = true,
            }
        }
        if lost {
            *shared.state() = MakerState::Stopped("its GPU part ended".to_string());
            // Ending the thread closes the queue: once the builders end, `Gone`.
            return;
        }
        let finished = ready.iter().filter(|(_, fill)| fill.is_some()).count();
        let busy = flying.len() > ready.len();
        // A fill that has fallen back to the CPU does it on one thread: the workers are faster,
        // and it is given no more. A lost device shows here too (a batch that times out).
        let fallback = started
            .as_ref()
            .filter(|_| finished > 0)
            .and_then(|(service, _)| service.stats().fallback);
        let fallen = fallback.is_some();
        if let Some(why) = fallback
            && WANTED.load(Ordering::Relaxed) == 0
        {
            shared.want(0);
            let mut state = shared.state();
            if *state == MakerState::Running {
                *state = MakerState::Stopped(why);
            }
        }
        if let Some(per_s) = rate.note(Instant::now(), finished, busy)
            && WANTED.load(Ordering::Relaxed) == 0
            && !fallen
        {
            let build = building.note(
                shared.counters.answered.load(Ordering::Relaxed),
                shared.counters.make_ns.load(Ordering::Relaxed),
                builders as u64,
            );
            shared.want(held_for(per_s, build, builders, most));
        }
        // The order of the asks, which is the order of urgency.
        ready.sort_unstable_by_key(|&(id, _)| id);
        for (id, fill) in ready {
            let Some(flies) = flying.remove(&id) else {
                continue;
            };
            // A fill that ends without the region: the CPU makes it.
            let Some(fill) = fill else {
                let _ = done.send(RegionDone { id, families: None });
                continue;
            };
            add(&shared.counters.gpu_wait_ns, flies.since);
            // With no builder left, the maker says that it is gone.
            shared.waiting.add(Work {
                planet: planet.clone(),
                ask: flies.ask,
                fill,
                skin: flies.skin,
                asked: flies.asked,
                filled: Instant::now(),
            });
        }
    }
}

fn build(done: &Sender<RegionDone>, shared: &Shared) {
    while let Some(next) = shared.waiting.next() {
        add(&shared.counters.queue_ns, next.filled);
        let making = Instant::now();
        // A region that panics here, or that a stop overtakes, is the CPU's; the thread goes on.
        let Ok(Some(made)) = catch_unwind(AssertUnwindSafe(|| {
            families(
                &next.planet,
                &next.ask,
                &next.fill,
                next.skin,
                &shared.counters,
                &shared.stopping,
            )
        })) else {
            let _ = done.send(RegionDone {
                id: next.ask.id,
                families: None,
            });
            continue;
        };
        add(&shared.counters.make_ns, making);
        shared.counters.answered.fetch_add(1, Ordering::Relaxed);
        add(&shared.counters.total_ns, next.asked);
        let _ = done.send(RegionDone {
            id: next.ask.id,
            families: Some(made),
        });
    }
}

impl RegionMaker for GpuMaker {
    fn wanted_in_flight(&self) -> usize {
        self.shared.wanted.load(Ordering::Relaxed)
    }

    fn takes(&self, level: usize) -> bool {
        level < self.shared.levels.load(Ordering::Relaxed)
    }

    fn ask(&mut self, batch: Vec<RegionAsk>) {
        let _ = self.messages.send(Message::Ask(batch, Instant::now()));
    }

    fn cancel(&mut self, ids: &[u64]) {
        self.shared.waiting.remove(ids);
        let _ = self.messages.send(Message::Cancel(ids.to_vec()));
    }

    /// A worker gets back any ask but one that a builder has taken up.
    fn withdraw(&self) -> Option<Withdraw> {
        let shared = self.shared.clone();
        Some(Arc::new(move |id| shared.waiting.withdraw(id)))
    }

    fn poll(&mut self) -> MakerPoll {
        match self.done.try_recv() {
            Ok(done) => {
                self.shared.waiting.lock().begun.remove(&done.id);
                MakerPoll::Done(done)
            }
            Err(TryRecvError::Empty) if self.shared.builders.load(Ordering::Acquire) == 0 => {
                MakerPoll::Gone
            }
            Err(TryRecvError::Empty) => MakerPoll::NotYet,
            Err(TryRecvError::Disconnected) => MakerPoll::Gone,
        }
    }
}

/// What a thread of its own is making: see [`made_ahead`].
pub struct Ahead<T>(Receiver<Result<T, String>>);

/// Starts `make` on a thread of its own now, to be handed over when [`Ahead::wait`] asks. For the
/// fill's device, which is made while the loading screen is up: making it holds up the frames that
/// are being drawn (about 50 ms on the 4090, #562), and play must not start with that.
pub fn made_ahead<T: Send + 'static>(
    make: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Ahead<T> {
    let (made, coming) = mpsc::channel();
    // Not kept, so that a stop never waits for it.
    std::thread::Builder::new()
        .name("gpu device".to_string())
        .spawn(move || {
            // Nobody may be left to take it: then it is dropped here.
            let _ = made.send(make());
        })
        .expect("a thread");
    Ahead(coming)
}

impl<T> Ahead<T> {
    /// Waits for what was made, or why there is none.
    pub fn wait(self) -> Result<T, String> {
        let gone = |_| Err("its setup failed".to_string());
        self.0.recv().unwrap_or_else(gone)
    }
}

impl Handle {
    /// Starts the fill on `service`, and waits until it has its GPU or has given it up.
    pub fn start(&self, service: FillService, planet: Arc<Planet>) {
        let service = Arc::new(service);
        {
            // Held from the look to the store, so that a stop finds the service or this finds the
            // stop.
            let mut held = self.shared.service.lock().expect("no holder panics");
            if self.shared.stopping.load(Ordering::Acquire) {
                return;
            }
            *held = Some(service.clone());
        }
        service.wait_until_settled();
        if self.shared.stopping.load(Ordering::Acquire) {
            return;
        }
        let fallback = service.stats().fallback;
        let fallen = fallback.is_some();
        // Before it wants any region: which levels it takes.
        let levels = (0..LEVELS_TAKEN)
            .take_while(|&level| planet.fills(level))
            .count();
        self.shared.levels.store(levels, Ordering::Relaxed);
        // The last hold of this thread: once the state says how it went, a stop frees the fill.
        let _ = self.messages.send(Message::Start(service, planet));
        // A few until the rate is known; none without a GPU.
        let wanted = match WANTED.load(Ordering::Relaxed) {
            0 if fallen => 0,
            0 => PROBE,
            regions => regions,
        };
        {
            let mut state = self.shared.state();
            if *state == MakerState::Starting {
                *state = fallback.map_or(MakerState::Running, MakerState::Unsupported);
            }
        }
        self.shared.want(wanted);
    }

    /// [`Handle::start`] on a thread of its own, on the device that `device` makes there: the
    /// caller does not wait. The maker wants nothing until then, and the CPU makes all ground; it
    /// stays so if there is no device, with why in [`Handle::state`].
    pub fn start_in_background(
        &self,
        device: impl FnOnce() -> Result<render::SideDevice, String> + Send + 'static,
        planet: Planet,
    ) {
        let handle = self.clone();
        // Not kept, so that a stop never waits for it.
        std::thread::Builder::new()
            .name("gpu start".to_string())
            .spawn(move || {
                let started = panic::catch_unwind(AssertUnwindSafe(|| {
                    device().map(|(device, queue)| {
                        if handle.shared.stopping.load(Ordering::Acquire) {
                            return;
                        }
                        let planet = Arc::new(planet);
                        let profile = machine::profile();
                        let service =
                            FillService::new(&device, &queue, planet.clone(), &profile, SIDE);
                        // The window starts the maker in play. Said now: a fill that has been
                        // told of no frame takes itself to be behind a loading screen, with
                        // no limit on its GPU time.
                        service.frame(1000.0 / 60.0, false);
                        handle.start(service, planet);
                    })
                }));
                let why = match started {
                    Ok(Ok(())) => None,
                    Ok(Err(why)) => Some(why),
                    Err(_) => Some("its setup failed".to_string()),
                };
                if let Some(why) = why {
                    eprintln!("warning: the GPU makes no ground: {why}");
                    *handle.shared.state() = MakerState::Unsupported(why);
                }
            })
            .expect("a thread");
    }

    pub fn state(&self) -> MakerState {
        self.shared.state().clone()
    }

    /// Says that a frame of `frame_ms` has passed, `gpu_ms` of the GPU's time on its own passes
    /// if known, and whether a loading screen is up, so that the fill takes its share of the GPU
    /// accordingly ([`FillService::frame_with_gpu`]).
    pub fn frame(&self, frame_ms: f64, gpu_ms: Option<f64>, loading: bool) {
        if let Some(service) = self.shared.service() {
            service.frame_with_gpu(frame_ms, gpu_ms, loading);
        }
    }

    /// Ends the maker: waits for its threads and frees the fill's device. The builders finish the
    /// family in hand and make no more: a loader that still holds the maker gets
    /// [`MakerPoll::Gone`], and the processor makes the rest. A setup that is still going is not
    /// waited for: its thread frees what it made when the driver lets it go.
    pub fn stop(self) {
        self.shared.stopping.store(true, Ordering::Release);
        let service = self.shared.service.lock().expect("no holder panics").take();
        if let Some(service) = &service {
            service.give_up();
        }
        let _ = self.messages.send(Message::Stop);
        // Not one lock for the whole wait: a thread may be starting yet another.
        loop {
            let thread = self.shared.threads.lock().expect("no holder panics").pop();
            let Some(thread) = thread else { break };
            // A thread's panic has been reported by the panic hook.
            let _ = thread.join();
        }
        drop(service);
    }

    /// The counters, as lines for the load measure.
    pub fn report(&self, place: &str) -> Vec<String> {
        let c = &self.shared.counters;
        let get = |a: &AtomicU64| a.load(Ordering::Relaxed);
        let answered = get(&c.answered).max(1) as f64;
        let ms = |a: &AtomicU64| get(a) as f64 / 1e6 / answered;
        let refused: Vec<String> = REASONS
            .iter()
            .zip(&c.refused)
            .map(|((_, name), n)| format!("{name} {}", get(n)))
            .collect();
        let stats = self.shared.service().map(|s| s.stats());
        let stats = stats.unwrap_or_default();
        let batch_ms = |total: f64| total / stats.gpu_regions.max(1) as f64;
        vec![
            format!(
                "LOAD {place}: gpu regions: most at once {}, accepted {} ({} with the vines' skin), \
                 answered {}, families {}; refused: {}",
                self.shared.most_wanted.load(Ordering::Relaxed),
                get(&c.accepted),
                get(&c.skinned),
                get(&c.answered),
                get(&c.families),
                refused.join(", ")
            ),
            format!(
                "LOAD {place}: gpu regions ms a region: plain check {:.3}, waiting for the GPU \
                 {:.2}, GPU time {:.3}, submit to back {:.3}, waiting for a thread {:.2}, edge answers \
                 {:.3}, the vines' skin {:.3}, trees and plants {:.2}, making families (with those \
                 three) {:.2}, asked to answered {:.2}",
                get(&c.plain_ns) as f64
                    / 1e6
                    / (get(&c.accepted) + c.refused.iter().map(get).sum::<u64>()).max(1) as f64,
                ms(&c.gpu_wait_ns),
                batch_ms(stats.gpu_ms),
                batch_ms(stats.readback_ms),
                ms(&c.queue_ns),
                ms(&c.edge_ns),
                ms(&c.skin_ns),
                ms(&c.dress_ns),
                ms(&c.make_ns),
                ms(&c.total_ns),
            ),
            format!(
                "LOAD {place}: gpu edges: {} regions classed by the GPU, {} asked of the CPU ({} \
                 bricks, {:.2} µs each); bricks dressed {}",
                get(&c.edged_regions),
                get(&c.cpu_edge_regions),
                get(&c.cpu_edge_bricks),
                get(&c.edge_ns) as f64 / 1e3 / get(&c.cpu_edge_bricks).max(1) as f64,
                get(&c.dressed),
            ),
            format!(
                "LOAD {place}: fill service: {} regions on the GPU, {} on the CPU, {} batches, \
                 GPU {:.0} ms (longest {:.1}), fallback: {}",
                stats.gpu_regions,
                stats.cpu_regions,
                stats.batches,
                stats.gpu_ms,
                stats.worst_gpu_ms,
                stats.fallback.as_deref().unwrap_or("none"),
            ),
        ]
    }
}

/// The fill's side once [`decision`] has said that the GPU makes ground: the choice is made there
/// and nowhere else.
pub const SIDE: Side = Side::Gpu;

#[cfg(test)]
#[path = "gpu_maker_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "gpu_ground_tests.rs"]
mod ground_tests;
