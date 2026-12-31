//! The GPU brick fill (#562) behind the loader's region jobs (#768). Where it is wanted
//! ([`wanted`]) it makes the regions of bricks of level 0 that [`Planet::plain`] accepts and
//! refuses the rest, which the CPU makes.
//!
//! No call of the maker blocks: it sends and receives on channels. One thread checks and asks
//! the fill, and a few build the families from what comes back. They read the fill's classes where
//! the CPU would ask the generator whether a brick is air or solid ([`FillSource`]).
//!
//! The bricks that touch a region's six faces are asked about too. By default the GPU only
//! classes them ([`render::fill::FillService::ask_edged`]); with `--gpu-edges cpu`, or where the
//! layer is not plain, the CPU is asked about each one that a family needs.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use brick_store::{
    Brick, BrickCoord, BrickSource, Family, MakerPoll, RegionAsk, RegionDone, RegionMaker,
    WaterEntry,
};
use planet_gen::planet::Planet;
use planet_gen::planet::plain::{NotPlain, Region as Box3};
use render::fill::{Asked, Class, FillService, Next, RegionFill, Side};

/// `--gpu-regions on|off`, as [`NOT_GIVEN`], [`SWITCHED_ON`] or [`SWITCHED_OFF`].
static SWITCH: AtomicU8 = AtomicU8::new(NOT_GIVEN);
const NOT_GIVEN: u8 = 0;
const SWITCHED_ON: u8 = 1;
const SWITCHED_OFF: u8 = 2;
/// `--gpu-edges cpu`: the CPU is asked about the bricks beside a region.
static CPU_EDGES: AtomicBool = AtomicBool::new(false);
/// The regions held at once, fixed; 0 follows the GPU's rate ([`Rate`]).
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

/// Whether the GPU makes the ground on this machine when the command line does not say (#562):
/// **the one place of the default**. It is off on every PC until the last of the three merges of
/// the GPU ground (the parts, then the fill with the game window, then the default on). That one
/// turns it on for a normal PC, as the user chose (2027-01-01); the choice for a low-end PC is
/// still open.
pub fn default_for(_profile: &machine::Profile) -> bool {
    false
}

/// Whether the GPU makes the plain regions of ground of a loader that works by region or not
/// (`by_region`): as `--gpu-regions` says, and without it as [`default_for`] this machine, where
/// the loader works by region anyway. `--gpu-regions on` turns that on (the caller does).
pub fn wanted(by_region: bool) -> bool {
    match SWITCH.load(Ordering::Relaxed) {
        SWITCHED_ON => true,
        SWITCHED_OFF => false,
        _ => by_region && default_for(&machine::profile()),
    }
}

const REASONS: [(NotPlain, &str); 7] = [
    (NotPlain::Deep, "deep"),
    (NotPlain::Sea, "sea"),
    (NotPlain::Water, "water"),
    (NotPlain::Glacier, "glacier"),
    (NotPlain::Cave, "cave"),
    (NotPlain::Formation, "formation"),
    (NotPlain::Vines, "vines"),
];

/// The maker holds what the GPU finishes in this long, at the rate measured: a region it is given
/// does not wait much longer than this, however slow the GPU is.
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

/// The regions to hold for a GPU that finishes `per_s` regions a second.
fn held_for(per_s: f64, most: usize) -> usize {
    ((per_s * HORIZON.as_secs_f64()).ceil() as usize).clamp(1, most)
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
    refused: [AtomicU64; 7],
    accepted: AtomicU64,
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
    /// From the loader's ask to the answer to it.
    total_ns: AtomicU64,
}

fn add(counter: &AtomicU64, from: Instant) {
    let ns = u64::try_from(from.elapsed().as_nanos()).unwrap_or(u64::MAX);
    counter.fetch_add(ns, Ordering::Relaxed);
}

/// One filled region as a source of bricks of level 0.
#[derive(Debug)]
struct FillSource<'a> {
    planet: &'a Planet,
    fill: &'a RegionFill,
    /// The first brick of the region itself, and its bricks a side.
    core: [i32; 3],
    side: i32,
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
}

impl BrickSource for FillSource<'_> {
    fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
        assert!(level == 0 && self.inside(coord), "not of this region");
        let index = self.index(coord).expect("a brick of the fill");
        let mut brick = self.fill.filled(index).brick();
        let dressing = Instant::now();
        self.planet.dress(coord, &mut brick);
        add(&self.counters.dress_ns, dressing);
        self.counters.dressed.fetch_add(1, Ordering::Relaxed);
        brick
    }

    fn solid_below(&self, level: usize, coord: BrickCoord) -> bool {
        debug_assert_eq!(level, 0);
        if let Some(index) = self.index(coord) {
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

    /// As the CPU's source does (#544): no answer of level 0 says that a brick is air.
    fn builds_to_find_air(&self) -> bool {
        true
    }

    // A region the fill makes has no water; beside it there may be some.
    fn water_in_reach(&self, level: usize, coord: BrickCoord) -> bool {
        !self.inside(coord)
            && self.index(coord).is_none()
            && self.planet.water_surface_in_reach(level, coord)
    }

    fn see_through(&self, level: usize, coord: BrickCoord) -> bool {
        self.planet.see_through(level, coord)
    }

    fn clear_water(&self, level: usize, coord: BrickCoord) -> bool {
        !self.inside(coord) && self.planet.clear_water(level, coord)
    }

    fn water(&self, level: usize, coord: BrickCoord, brick: &Brick) -> Option<WaterEntry> {
        self.planet.water_entry(level, coord, brick)
    }
}

/// The families asked for of one region, from `fill`.
fn families(
    planet: &Planet,
    ask: &RegionAsk,
    fill: &RegionFill,
    counters: &Counters,
) -> Vec<Family> {
    let source = FillSource {
        planet,
        fill,
        core: ask.region.coord.map(|c| c << ask.region.shift),
        side: 1 << ask.region.shift,
        counters,
    };
    ask.families
        .iter()
        .map(|family| Family::make(&source, 1, family.parent, family.held))
        .collect()
}

/// The box of bricks to fill for `ask`: its own, or one brick wider all round.
fn box_of(ask: &RegionAsk, wider: bool) -> Box3 {
    let margin = i32::from(wider);
    Box3 {
        level: 0,
        first: ask.region.coord.map(|c| (c << ask.region.shift) - margin),
        bricks: (1 << ask.region.shift) + 2 * margin as u32,
    }
}

enum Message {
    Start(Arc<FillService>, Arc<Planet>),
    Ask(Vec<RegionAsk>, Instant),
    Cancel(Vec<u64>),
}

/// A region that the fill has answered, for a thread to build.
struct Work {
    planet: Arc<Planet>,
    ask: RegionAsk,
    fill: RegionFill,
    asked: Instant,
    filled: Instant,
}

#[derive(Debug)]
struct Shared {
    wanted: AtomicUsize,
    /// The regions that wait for a builder: a cancel takes its id out.
    queued: Mutex<HashSet<u64>>,
    /// The threads that build families and are alive: with none, the maker is gone.
    builders: AtomicUsize,
    counters: Counters,
    service: OnceLock<Arc<FillService>>,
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
    let (work, to_build) = mpsc::channel::<Work>();
    let shared = Arc::new(Shared {
        wanted: AtomicUsize::new(0),
        queued: Mutex::default(),
        builders: AtomicUsize::new(0),
        counters: Counters::default(),
        service: OnceLock::new(),
    });
    let to_build = Arc::new(Mutex::new(to_build));
    for _ in 0..machine::bulk_threads() {
        spawn_builder(to_build.clone(), done.clone(), shared.clone());
    }
    let of_dispatch = shared.clone();
    std::thread::Builder::new()
        .name("gpu regions".to_string())
        .spawn(move || dispatch(&inbox, &work, &done, &of_dispatch))
        .expect("a thread");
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

fn spawn_builder(work: Arc<Mutex<Receiver<Work>>>, done: Sender<RegionDone>, shared: Arc<Shared>) {
    shared.builders.fetch_add(1, Ordering::Release);
    let alive = Alive(shared);
    std::thread::Builder::new()
        .name("gpu families".to_string())
        .spawn(move || {
            // As the loader's workers, so that the maker takes no CPU from a frame.
            crate::priority::lower_current_thread();
            build(&work, &done, &alive.0);
        })
        .expect("a thread");
}

fn queued(shared: &Shared) -> std::sync::MutexGuard<'_, HashSet<u64>> {
    shared.queued.lock().expect("no holder panics")
}

fn dispatch(
    inbox: &Receiver<Message>,
    work: &Sender<Work>,
    done: &Sender<RegionDone>,
    shared: &Shared,
) {
    let mut started: Option<(Arc<FillService>, Arc<Planet>)> = None;
    let mut flying: HashMap<u64, (RegionAsk, Asked, Instant, Instant)> = HashMap::new();
    let mut rate = Rate::default();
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
                    planet.plain(box_of(ask, false)).map(|()| {
                        // Whether the layer beside it may be the fill's.
                        !cpu_edges && planet.plain(box_of(ask, true)).is_ok()
                    })
                });
                add(&shared.counters.plain_ns, checking);
                for (ask, plain) in batch.into_iter().zip(checked) {
                    let wider = match plain {
                        Ok(wider) => wider,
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
                    count.fetch_add(1, Ordering::Relaxed);
                    flying.insert(ask.id, (ask, fill, asked, Instant::now()));
                }
            }
            Ok(Message::Cancel(ids)) => {
                // Dropping the ask stops the fill.
                for id in ids {
                    flying.remove(&id);
                    queued(shared).remove(&id);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            // The maker and its handle are gone: nobody waits for an answer.
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let Some((_, planet)) = &started else {
            continue;
        };
        let mut lost = false;
        let mut ready = Vec::new();
        for (&id, (_, fill, ..)) in &mut flying {
            match fill.poll() {
                Next::Ready(fill) => ready.push((id, Some(fill))),
                Next::NotYet => {}
                Next::Done => ready.push((id, None)),
                Next::Gone => lost = true,
            }
        }
        if lost {
            // Ending the thread drops `done`'s last senders once the builders end: `Gone`.
            return;
        }
        let finished = ready.iter().filter(|(_, fill)| fill.is_some()).count();
        let busy = flying.len() > ready.len();
        if let Some(per_s) = rate.note(Instant::now(), finished, busy)
            && WANTED.load(Ordering::Relaxed) == 0
        {
            // A fill that has fallen back to the CPU does it on one thread: the workers are
            // faster, and it is given no more.
            let fallen = started
                .as_ref()
                .is_some_and(|(service, _)| service.stats().fallback.is_some());
            let held = if fallen { 0 } else { held_for(per_s, most) };
            shared.wanted.store(held, Ordering::Relaxed);
        }
        // The order of the asks, which is the order of urgency.
        ready.sort_unstable_by_key(|&(id, _)| id);
        for (id, fill) in ready {
            let Some((ask, _, asked, filling)) = flying.remove(&id) else {
                continue;
            };
            // A fill that ends without the region: the CPU makes it.
            let Some(fill) = fill else {
                let _ = done.send(RegionDone { id, families: None });
                continue;
            };
            add(&shared.counters.gpu_wait_ns, filling);
            queued(shared).insert(id);
            // With no builder left, the maker says that it is gone.
            let _ = work.send(Work {
                planet: planet.clone(),
                ask,
                fill,
                asked,
                filled: Instant::now(),
            });
        }
    }
}

fn build(work: &Mutex<Receiver<Work>>, done: &Sender<RegionDone>, shared: &Shared) {
    loop {
        // The lock is held while waiting: only one thread can be handed the next one anyway.
        let next = work.lock().expect("no builder panics").recv();
        let Ok(next) = next else { return };
        if !queued(shared).remove(&next.ask.id) {
            continue;
        }
        add(&shared.counters.queue_ns, next.filled);
        let making = Instant::now();
        // A region that panics here is the CPU's, and the thread goes on.
        let Ok(made) = catch_unwind(AssertUnwindSafe(|| {
            families(&next.planet, &next.ask, &next.fill, &shared.counters)
        })) else {
            let _ = done.send(RegionDone {
                id: next.ask.id,
                families: None,
            });
            continue;
        };
        add(&shared.counters.make_ns, making);
        let count = made.len() as u64;
        shared.counters.families.fetch_add(count, Ordering::Relaxed);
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
        level == 0
    }

    fn ask(&mut self, batch: Vec<RegionAsk>) {
        let _ = self.messages.send(Message::Ask(batch, Instant::now()));
    }

    fn cancel(&mut self, ids: &[u64]) {
        let mut waiting = queued(&self.shared);
        for id in ids {
            waiting.remove(id);
        }
        drop(waiting);
        let _ = self.messages.send(Message::Cancel(ids.to_vec()));
    }

    fn poll(&mut self) -> MakerPoll {
        match self.done.try_recv() {
            Ok(done) => MakerPoll::Done(done),
            Err(TryRecvError::Empty) if self.shared.builders.load(Ordering::Acquire) == 0 => {
                MakerPoll::Gone
            }
            Err(TryRecvError::Empty) => MakerPoll::NotYet,
            Err(TryRecvError::Disconnected) => MakerPoll::Gone,
        }
    }
}

impl Handle {
    /// Starts the fill on `service`, and waits until it has its GPU or has given it up.
    pub fn start(&self, service: FillService, planet: Arc<Planet>) {
        let service = Arc::new(service);
        service.wait_until_settled();
        let fallen = service.stats().fallback.is_some();
        let _ = self.shared.service.set(service.clone());
        let _ = self.messages.send(Message::Start(service, planet));
        // A few until the rate is known; none without a GPU.
        let wanted = match WANTED.load(Ordering::Relaxed) {
            0 if fallen => 0,
            0 => PROBE,
            regions => regions,
        };
        self.shared.wanted.store(wanted, Ordering::Relaxed);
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
        let stats = self.shared.service.get().map(|s| s.stats());
        let stats = stats.unwrap_or_default();
        let batch_ms = |total: f64| total / stats.gpu_regions.max(1) as f64;
        vec![
            format!(
                "LOAD {place}: gpu regions: most at once {}, accepted {}, answered {}, families {}; refused: {}",
                self.shared.wanted.load(Ordering::Relaxed),
                get(&c.accepted),
                get(&c.answered),
                get(&c.families),
                refused.join(", ")
            ),
            format!(
                "LOAD {place}: gpu regions ms a region: plain check {:.3}, waiting for the GPU \
                 {:.2}, GPU time {:.3}, submit to back {:.3}, waiting for a thread {:.2}, edge answers \
                 {:.3}, trees and plants {:.2}, making families (with those two) {:.2}, asked to \
                 answered {:.2}",
                get(&c.plain_ns) as f64
                    / 1e6
                    / (get(&c.accepted) + c.refused.iter().map(get).sum::<u64>()).max(1) as f64,
                ms(&c.gpu_wait_ns),
                batch_ms(stats.gpu_ms),
                batch_ms(stats.readback_ms),
                ms(&c.queue_ns),
                ms(&c.edge_ns),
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

/// The fill's side once [`wanted`] has said that the GPU makes ground: the choice is made there
/// and nowhere else.
pub const SIDE: Side = Side::Gpu;

#[cfg(test)]
#[path = "gpu_maker_tests.rs"]
mod tests;
