//! Tile heights on the GPU (#562): the twin of `planet_gen::heights`, which is the definition.
//! Both sides make the same bytes, so which side made a tile changes nothing.
//!
//! [`HeightService`] takes asks from any thread and hands back whole tiles. One worker thread
//! merges what is waiting into one batch of the GPU, at most one batch a frame, sized so that
//! the pass keeps within its share of the frame.
//!
//! The CPU makes the tiles instead while the GPU is being set up, and for good if the GPU lacks
//! something, has too little memory, is lost, or once makes other bytes than the CPU: at the
//! self-check of the start, or at the one tile in [`SPOT_CHECK`] that is made both ways after
//! it (ADR 0003). Nothing asked for is lost in any of these.
//!
//! A panic of the service's own code ends it: the asks then say [`Polled::Gone`], and
//! [`Stats::gone`] says why. A tile asked for twice is made once, and a dropped [`Asked`] is not
//! made at all.

mod cpu;
mod pace;
pub(crate) mod pass;
mod queue;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use planet_gen::heights::gpu::holds;
use planet_gen::heights::{HeightMaker, TileHeights, TileKey};
use planet_gen::world_map::WorldMap;

use cpu::{Cpu, Did, Job};
use pace::Pacer;
use pass::{Flight, MOST_CORNERS, MOST_TILES, PAGE_BYTES, Pass, Ran, TILE_BYTES};
use queue::{Queue, Waiter};

/// The GPU time in ms the service aims to take a frame. The ticket's limit is 4 ms, and a batch
/// is sized from the ones before it, so it aims below.
const FRAME_SHARE_MS: f64 = 3.0;
/// The share while frames are already slow.
const SLOW_SHARE_MS: f64 = 1.0;
/// The share during a loading screen.
const LOADING_SHARE_MS: f64 = 12.0;
/// A frame longer than this is slow.
const SLOW_FRAME_MS: f64 = 20.0;
/// With no frame for this long the renderer is taken to be stopped, and waiting tiles are made as
/// fast as they can be: nothing asked for waits on it.
const NO_FRAME: Duration = Duration::from_millis(250);

/// The least and the most GPU memory the service holds.
const MEMORY_FLOOR: u64 = 48 << 20;
const MEMORY_CEILING: u64 = 512 << 20;
/// The part of the video memory it takes between them.
const MEMORY_SHARE: u64 = 48;
/// What a batch's ridged corners and strata cells may take, besides its tiles.
const SPARE_BYTES: u64 = 24 << 20;
/// Ridged corners of a batch on any budget, and the bytes of one.
const LEAST_CORNERS: u32 = 1 << 21;
const CORNER_BYTES: u64 = 8;
/// Tiles of a level not yet measured in one batch.
const FIRST_OF_A_LEVEL: usize = 4;
/// The CPU helps with what the GPU would not make in this many frames.
const SOON_FRAMES: f64 = 4.0;
/// With fewer pages of the World map than this, the CPU does it better.
const LEAST_SLOTS: u64 = 256;
/// One tile in this many that the GPU makes is made by the CPU too, and compared.
const SPOT_CHECK: u64 = 128;
/// The tiles the self-check makes both ways: the middle of every face at near and far levels,
/// a pole's ice among them, and two off the middle.
const SELF_CHECK: [(u8, u8, [i32; 2]); 8] = [
    (0, 0, [0, 0]),
    (1, 3, [-1, 0]),
    (2, 8, [0, -1]),
    (3, 6, [0, 0]),
    (4, 5, [-7, 11]),
    (5, 1, [13, -5]),
    (0, 9, [-1, -1]),
    (2, 4, [3, 2]),
];

/// Which side is to make the tiles: what a command line switch says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Side {
    /// The GPU where it can, but the CPU on a low-end machine.
    #[default]
    Auto,
    Cpu,
    /// The GPU on a low-end machine too. Every other reason for the CPU holds.
    Gpu,
}

impl std::str::FromStr for Side {
    type Err = String;

    fn from_str(word: &str) -> Result<Side, String> {
        match word {
            "auto" => Ok(Side::Auto),
            "cpu" => Ok(Side::Cpu),
            "gpu" => Ok(Side::Gpu),
            _ => Err(format!("`{word}` is not auto, cpu or gpu")),
        }
    }
}

/// The GPU memory the service may hold on the machine of `profile`. On the biggest it holds the
/// whole World map.
pub fn memory_budget(profile: &machine::Profile) -> u64 {
    profile.video_memory.map_or(MEMORY_FLOOR, |video| {
        (video / MEMORY_SHARE).clamp(MEMORY_FLOOR, MEMORY_CEILING)
    })
}

/// How much of the GPU the service may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Pages of the World map on the GPU at a time.
    pub slots: usize,
    /// Tiles the GPU holds at a time, in all its batches.
    pub tiles: usize,
    /// Ridged corners of one batch: what bounds its tiles.
    pub corners: u32,
}

impl Limits {
    /// What `budget` bytes hold, of a map of `pages` pages whose Glaciers take `ice_bytes`, on a
    /// device of `device`'s limits; `None` if they are too few for the GPU to be of use. A
    /// quarter is for the tiles of a batch, and the pages have what the rest leaves.
    fn within(budget: u64, pages: usize, ice_bytes: u64, device: &wgpu::Limits) -> Option<Limits> {
        let binding = device
            .max_storage_buffer_binding_size
            .min(device.max_buffer_size);
        // Twice: the pass writes them, and the CPU reads them back from a copy.
        let tiles = (budget / 4 / (2 * TILE_BYTES))
            .min(binding / TILE_BYTES)
            .min(u64::from(device.max_compute_workgroups_per_dimension) / 64)
            .min(MOST_TILES as u64);
        // Beyond the least, which SPARE_BYTES counts.
        let corners = (budget / 16 / CORNER_BYTES)
            .clamp(u64::from(LEAST_CORNERS), u64::from(MOST_CORNERS))
            .min(binding / CORNER_BYTES);
        let more = corners.saturating_sub(u64::from(LEAST_CORNERS)) * CORNER_BYTES;
        let taken = ice_bytes + tiles * 2 * TILE_BYTES + SPARE_BYTES + more;
        let slots = (budget.saturating_sub(taken).min(binding) / PAGE_BYTES).min(pages as u64);
        let enough = tiles > 0 && ice_bytes <= binding && slots >= LEAST_SLOTS.min(pages as u64);
        enough.then_some(Limits {
            slots: slots as usize,
            tiles: tiles as usize,
            corners: corners as u32,
        })
    }
}

/// What the GPU is given.
#[derive(Debug, Clone, Copy)]
enum Memory {
    Budget(u64),
    #[cfg(test)]
    Set(Limits),
}

/// The GPU's side once it has passed the self-check, or why the CPU serves.
type Setup = Result<(Pass, Limits), String>;

/// What the service has done so far.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    pub gpu_tiles: u64,
    pub cpu_tiles: u64,
    /// GPU batches.
    pub batches: u64,
    /// What they took on the GPU, together and the longest, in ms.
    pub gpu_ms: f64,
    pub worst_gpu_ms: f64,
    /// What the GPU holds of the World map and of one batch.
    pub limits: Option<Limits>,
    /// Tiles of the GPU that the CPU made too.
    pub spot_checks: u64,
    /// Why the GPU makes no tiles, if it does not.
    pub fallback: Option<String>,
    /// Why the service makes no tiles at all any more, if it has ended.
    pub gone: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct Frame {
    ms: f64,
    loading: bool,
}

enum Message {
    Ask {
        keys: Vec<TileKey>,
        waiter: Waiter,
        first: bool,
    },
    Frame(Frame),
    Gpu(Box<Setup>),
    Cpu(Did),
    Settled(Sender<()>),
    Stop,
    /// The worker panics when it comes to make this tile on the CPU.
    #[cfg(test)]
    Poison(TileKey),
    /// The next batch of the GPU comes back with a wrong first height.
    #[cfg(test)]
    Garble,
    #[cfg(test)]
    FullBatches,
}

/// What [`Asked::poll`] found.
#[derive(Debug)]
pub enum Polled {
    Done(TileKey, TileHeights),
    /// No tile is here **yet**: ask again later, while [`Asked::left`] is not 0.
    NotYet,
    /// The service has ended and the tiles still to come never will: make them elsewhere.
    Gone,
}

/// The tiles of one ask, as they come: in the order they are made. Dropping it takes back what
/// has not been made.
#[must_use = "a dropped ask is not made"]
pub struct Asked {
    tiles: Receiver<(TileKey, TileHeights)>,
    left: usize,
    _wanted: Arc<()>,
}

impl Asked {
    /// Tiles of the ask still to come.
    pub fn left(&self) -> usize {
        self.left
    }

    /// The next tile if one is here, without waiting.
    pub fn poll(&mut self) -> Polled {
        match self.tiles.try_recv() {
            Ok((key, tile)) => {
                self.left -= 1;
                Polled::Done(key, tile)
            }
            Err(TryRecvError::Disconnected) if self.left > 0 => Polled::Gone,
            Err(_) => Polled::NotYet,
        }
    }
}

/// Waits for each tile. It ends early only if the service is gone, which [`Asked::left`] tells.
impl Iterator for Asked {
    type Item = (TileKey, TileHeights);

    fn next(&mut self) -> Option<(TileKey, TileHeights)> {
        if self.left == 0 {
            return None;
        }
        let tile = self.tiles.recv().ok()?;
        self.left -= 1;
        Some(tile)
    }
}

/// Makes ground height tiles, on the GPU when it can and else on the CPU.
pub struct HeightService {
    messages: Sender<Message>,
    radius: i32,
    stats: Arc<Mutex<Stats>>,
    worker: Option<JoinHandle<()>>,
}

impl HeightService {
    /// The service for `map`'s Planet on `device`, on the machine of `profile`
    /// (`machine::profile()`), with the tiles made on `side`. It returns at once, and serves
    /// from the CPU until the GPU is set up.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        map: Arc<WorldMap>,
        profile: &machine::Profile,
        side: Side,
    ) -> HeightService {
        let memory = match side {
            Side::Cpu => Err("the CPU was asked for".to_string()),
            Side::Auto if profile.is_low_end() => Err("a low-end machine".to_string()),
            Side::Auto | Side::Gpu => Ok(Memory::Budget(memory_budget(profile))),
        };
        Self::start(device, queue, map, memory)
    }

    fn start(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        map: Arc<WorldMap>,
        memory: Result<Memory, String>,
    ) -> HeightService {
        let (messages, inbox) = mpsc::channel();
        let stats = Arc::new(Mutex::new(Stats::default()));
        let radius = map.radius();
        let (device, queue, shared) = (device.clone(), queue.clone(), stats.clone());
        let own = messages.clone();
        let back = messages.clone();
        let worker = std::thread::Builder::new()
            .name("tile heights".to_string())
            .spawn(move || {
                // Outside what may panic, as the inbox is: the reason is recorded before the
                // waiting asks are dropped, so whoever finds the service gone can read it.
                let mut waiting = Waiting::default();
                let served = catch_unwind(AssertUnwindSafe(|| {
                    let maker = HeightMaker::new(&map);
                    std::thread::scope(|scope| {
                        let done = move |did| {
                            // The service may be gone by now.
                            let _ = back.send(Message::Cpu(did));
                        };
                        let cpu = Cpu::start(scope, &maker, machine::bulk_threads(), done);
                        let mut worker = Worker::new(&maker, &mut waiting, cpu, shared.clone());
                        match memory {
                            Ok(memory) => {
                                let map = map.clone();
                                // Not joined: a driver can compile for long, and nothing waits on it
                                // once the service is gone.
                                std::thread::Builder::new()
                                    .name("tile heights setup".to_string())
                                    .spawn(move || {
                                        let made = caught(|| {
                                            set_up(&device, &queue, &HeightMaker::new(&map), memory)
                                        });
                                        // The service may be gone by now.
                                        let _ = own.send(Message::Gpu(Box::new(made)));
                                    })
                                    .expect("a thread to set up tile heights");
                            }
                            Err(why) => worker.settle(Err(why)),
                        }
                        worker.run(&inbox);
                    });
                }));
                if let Err(panic) = served {
                    let why = panic_text(&*panic);
                    eprintln!("error: tile heights are made no more: {why}");
                    lock(&shared).gone = Some(why);
                }
            })
            .expect("a thread for tile heights");
        HeightService {
            messages,
            radius,
            stats,
            worker: Some(worker),
        }
    }

    /// Waits until it is settled which side makes the tiles from here on; [`Stats::fallback`]
    /// then says why if it is the CPU.
    pub fn wait_until_settled(&self) {
        let (sender, settled) = mpsc::channel();
        let _ = self.messages.send(Message::Settled(sender));
        // An error is a worker that is gone, which has settled it too.
        let _ = settled.recv();
    }

    /// Asks for the tiles `keys`, the most urgent first, from any thread. They are made after
    /// those asked for before.
    ///
    /// # Panics
    ///
    /// If the Planet has no such tile, as `HeightMaker::tiles` does.
    pub fn ask(&self, keys: &[TileKey]) -> Asked {
        self.asked(keys, false)
    }

    /// As [`HeightService::ask`], but before everything that waits.
    pub fn ask_first(&self, keys: &[TileKey]) -> Asked {
        self.asked(keys, true)
    }

    fn asked(&self, keys: &[TileKey], first: bool) -> Asked {
        for &key in keys {
            assert!(holds(self.radius, key), "no such tile: {key:?}");
        }
        let (to, tiles) = mpsc::channel();
        let held = Arc::new(());
        let wanted = Arc::downgrade(&held);
        // A worker that is gone drops the message, and the ask then says so.
        let _ = self.messages.send(Message::Ask {
            keys: keys.to_vec(),
            waiter: Waiter { to, wanted },
            first,
        });
        Asked {
            tiles,
            left: keys.len(),
            _wanted: held,
        }
    }

    #[cfg(test)]
    fn poison(&self, key: TileKey) {
        let _ = self.messages.send(Message::Poison(key));
    }

    #[cfg(test)]
    fn garble(&self) {
        let _ = self.messages.send(Message::Garble);
    }

    /// Batches take all the tiles they have room for, however long the GPU takes: for a test
    /// that needs a full one on any GPU.
    #[cfg(test)]
    fn full_batches(&self) {
        let _ = self.messages.send(Message::FullBatches);
    }

    /// Tells the service a frame has passed: `frame_ms` is how long it took, and `loading` says
    /// a loading screen is up, where the GPU may spend more of it on tiles.
    pub fn frame(&self, frame_ms: f64, loading: bool) {
        let _ = self.messages.send(Message::Frame(Frame {
            ms: frame_ms,
            loading,
        }));
    }

    pub fn stats(&self) -> Stats {
        lock(&self.stats).clone()
    }
}

impl Drop for HeightService {
    fn drop(&mut self) {
        let _ = self.messages.send(Message::Stop);
        if let Some(worker) = self.worker.take() {
            // A panic of the worker has been reported by the panic hook.
            let _ = worker.join();
        }
    }
}

fn lock(stats: &Mutex<Stats>) -> MutexGuard<'_, Stats> {
    stats.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `work`, with a panic of it as an error: wgpu panics on some errors of a device.
fn caught<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err("the GPU code panicked".to_string()))
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    (panic.downcast_ref::<&str>().map(|s| s.to_string()))
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic".to_string())
}

/// The pass with its memory on `device`, if it makes the CPU's bytes.
fn set_up(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    maker: &HeightMaker<'_>,
    memory: Memory,
) -> Setup {
    let limits = match memory {
        Memory::Budget(budget) => {
            let pages = 6 * (maker.pages_along() * maker.pages_along()) as usize;
            let ice_bytes = 4 * maker.glaciers().words.len() as u64;
            Limits::within(budget, pages, ice_bytes, &device.limits())
                .ok_or_else(|| format!("{} MiB of GPU memory are too few", budget >> 20))?
        }
        #[cfg(test)]
        Memory::Set(limits) => limits,
    };
    let mut pass = Pass::new(device, queue, maker, limits.slots)?;
    self_check(&mut pass, maker)?;
    Ok((pass, limits))
}

/// Makes a few tiles both ways: an error if any byte differs.
fn self_check(pass: &mut Pass, maker: &HeightMaker<'_>) -> Result<(), String> {
    let threads = machine::bulk_threads();
    let keys: Vec<TileKey> = (SELF_CHECK.iter())
        .map(|&(face, level, at)| TileKey { face, level, at })
        .filter(|&key| maker.holds(key))
        .collect();
    let mut checked = 0;
    for (key, want) in keys.iter().zip(maker.tiles(&keys, threads)) {
        let pages = maker.pages_of(*key);
        // A tile the pool cannot hold is one the CPU makes anyway.
        if pages.len() > pass.slots() {
            continue;
        }
        let ran = pass.run(maker, &[*key], &pages, threads)?;
        match &ran.tiles[0] {
            Some(got) if *got != want => {
                return Err(format!("self-check: the GPU makes other bytes at {key:?}"));
            }
            Some(_) => checked += 1,
            None => {}
        }
    }
    if checked == 0 {
        return Err("self-check: the GPU made no tile".to_string());
    }
    Ok(())
}

/// The GPU time a batch may take, given the last frame; with no frames at all, as in loading.
fn share_ms(frame: Option<Frame>) -> f64 {
    match frame {
        None => LOADING_SHARE_MS,
        Some(f) if f.loading => LOADING_SHARE_MS,
        Some(f) if f.ms > SLOW_FRAME_MS => SLOW_SHARE_MS,
        Some(_) => FRAME_SHARE_MS,
    }
}

/// The GPU ms the next batch may take, and whether it holds one tile even if that is dearer;
/// `None` if no batch may go now. With frames, each has its share, of which `credit_ms` is left.
/// With none on a loading screen the GPU is kept full. A pause of frames in play raises
/// nothing: one batch of a frame's share at a time, the next once the GPU is `idle`.
fn next_batch(
    frame: Option<Frame>,
    loading: bool,
    credit_ms: f64,
    idle: bool,
) -> Option<(f64, bool)> {
    match frame {
        Some(_) if credit_ms > 0.0 => Some((credit_ms, credit_ms >= share_ms(frame))),
        Some(_) => None,
        None if loading => Some((LOADING_SHARE_MS, true)),
        None => idle.then_some((FRAME_SHARE_MS, true)),
    }
}

/// What has been asked for and not yet answered.
#[derive(Default)]
struct Waiting {
    tiles: Queue,
    /// Who waits for the GPU's setup to end.
    until_settled: Vec<Sender<()>>,
}

/// A batch the GPU has.
struct Batch {
    keys: Vec<TileKey>,
    flight: Flight,
    /// Each of its levels with the cost in ms a tile of it was given, and the batch's sum.
    planned: Vec<(u8, f64)>,
    estimated_ms: f64,
}

/// A batch the GPU has made, of which no tile is handed out before its spot checks agree.
struct Checking {
    id: u64,
    keys: Vec<TileKey>,
    tiles: Vec<Option<TileHeights>>,
    checks_left: usize,
}

struct Worker<'m> {
    maker: &'m HeightMaker<'m>,
    gpu: Option<Pass>,
    limits: Limits,
    pacer: Pacer,
    waiting: &'m mut Waiting,
    cpu: Cpu,
    /// What the GPU has, the oldest first, and the tiles of those batches.
    flights: VecDeque<Batch>,
    flying: usize,
    /// What the GPU has made and the CPU is checking, the oldest first.
    checking: VecDeque<Checking>,
    /// Tiles that only the CPU can make.
    alone: VecDeque<TileKey>,
    /// The last frame and when it was told, while frames are coming.
    frame: Option<(Frame, Instant)>,
    /// Whether a loading screen is up, as the last frame said; it is, before the first one.
    loading: bool,
    /// GPU ms that the last frame's share has left.
    credit_ms: f64,
    /// What a tile of the last batch cost, in ms; 0 before the first one.
    tile_ms: f64,
    /// Whether the GPU's setup has ended.
    settled: bool,
    /// Tiles the GPU has made, which says which are made by the CPU too.
    made: u64,
    batches: u64,
    stats: Arc<Mutex<Stats>>,
    #[cfg(test)]
    poison: Option<TileKey>,
    #[cfg(test)]
    garble: bool,
    #[cfg(test)]
    full_batches: bool,
}

impl<'m> Worker<'m> {
    fn new(
        maker: &'m HeightMaker<'m>,
        waiting: &'m mut Waiting,
        cpu: Cpu,
        stats: Arc<Mutex<Stats>>,
    ) -> Worker<'m> {
        Worker {
            maker,
            gpu: None,
            limits: Limits {
                slots: 0,
                tiles: 0,
                corners: 0,
            },
            pacer: Pacer::new(),
            waiting,
            cpu,
            flights: VecDeque::new(),
            flying: 0,
            checking: VecDeque::new(),
            alone: VecDeque::new(),
            frame: None,
            loading: true,
            credit_ms: 0.0,
            tile_ms: 0.0,
            settled: false,
            made: 0,
            batches: 0,
            stats,
            #[cfg(test)]
            poison: None,
            #[cfg(test)]
            garble: false,
            #[cfg(test)]
            full_batches: false,
        }
    }

    /// The setup has ended: the GPU serves, or the CPU for good.
    fn settle(&mut self, setup: Setup) {
        match setup {
            Ok((pass, limits)) => {
                lock(&self.stats).limits = Some(limits);
                self.gpu = Some(pass);
                self.limits = limits;
            }
            Err(why) => self.on_the_cpu_from_here(why),
        }
        self.settled = true;
        self.waiting.until_settled.clear();
    }

    /// Gives the GPU up and frees its memory.
    fn on_the_cpu_from_here(&mut self, why: String) {
        // A side asked for, or chosen for the machine, is nothing wrong.
        if why != "the CPU was asked for" && why != "a low-end machine" {
            eprintln!("warning: tile heights are made on the CPU: {why}");
        }
        self.gpu = None;
        let mut stats = lock(&self.stats);
        stats.limits = None;
        stats.fallback = Some(why);
    }

    /// Takes in one message; `false` to stop.
    fn take(&mut self, message: Message) -> bool {
        match message {
            Message::Ask {
                keys,
                waiter,
                first,
            } => self.waiting.tiles.ask(&keys, &waiter, first),
            Message::Frame(frame) => {
                self.frame = Some((frame, Instant::now()));
                self.loading = frame.loading;
                // Not added to what was left: a frame never has more than its share.
                self.credit_ms = share_ms(Some(frame));
            }
            Message::Gpu(setup) => self.settle(*setup),
            Message::Cpu(did) => self.done(did),
            Message::Settled(to) => {
                if !self.settled {
                    self.waiting.until_settled.push(to);
                }
            }
            Message::Stop => return false,
            #[cfg(test)]
            Message::Poison(key) => self.poison = Some(key),
            #[cfg(test)]
            Message::Garble => self.garble = true,
            #[cfg(test)]
            Message::FullBatches => self.full_batches = true,
        }
        true
    }

    /// Makes what is asked for until told to stop. It never waits for the GPU inside wgpu, so it
    /// is quick to stop.
    fn run(&mut self, inbox: &Receiver<Message>) {
        loop {
            self.frame = self.frame.filter(|(_, told)| told.elapsed() < NO_FRAME);
            self.feed_gpu();
            self.feed_cpu();
            let message = if !self.flights.is_empty() {
                inbox.try_recv().map_err(|e| match e {
                    TryRecvError::Empty => {
                        // Not a channel's timeout: it is coarser than this on Windows.
                        std::thread::sleep(Duration::from_micros(100));
                        RecvTimeoutError::Timeout
                    }
                    TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
                })
            } else if let Some((_, told)) = self.frame.filter(|_| self.waiting.tiles.waiting() > 0)
            {
                // Until the next frame, or until frames have stopped.
                inbox.recv_timeout(NO_FRAME.saturating_sub(told.elapsed()))
            } else {
                inbox.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match message {
                Ok(first) => {
                    if !self.take(first) {
                        return;
                    }
                    while let Ok(next) = inbox.try_recv() {
                        if !self.take(next) {
                            return;
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.collect();
        }
    }

    /// Hands the GPU batches while [`next_batch`] and the memory allow.
    fn feed_gpu(&mut self) {
        while self.gpu.is_some() && self.waiting.tiles.waiting() > 0 {
            // Nor far ahead of the checks: what waits for them is memory too.
            let unchecked: usize = self.checking.iter().map(|c| c.keys.len()).sum();
            if self.flying >= self.limits.tiles.min(MOST_TILES) || unchecked > self.limits.tiles {
                return;
            }
            let frame = self.frame.map(|(frame, _)| frame);
            let idle = self.flights.is_empty();
            let took = next_batch(frame, self.loading, self.credit_ms, idle)
                .and_then(|(budget, at_least_one)| self.submit(budget, at_least_one));
            let Some(took) = took else {
                return;
            };
            self.credit_ms -= took;
        }
    }

    /// Hands the GPU one batch of the waiting tiles, the most urgent first: as many as
    /// `budget_ms`, the pages on the GPU, the corner buffer and the read back hold. With
    /// `at_least_one`, one tile however dear it is. A tile that needs more than all the GPU has
    /// goes to the CPU. Returns the ms the batch is taken to cost, or `None` if nothing more
    /// can go now.
    fn submit(&mut self, budget_ms: f64, at_least_one: bool) -> Option<f64> {
        let gpu = self.gpu.as_mut()?;
        let room = self.limits.tiles.min(MOST_TILES) - self.flying;
        let slots = gpu.slots();
        let mut keys = Vec::new();
        let mut planned: Vec<(u8, f64)> = Vec::new();
        let (mut pages, mut corners) = (Vec::new(), 0_u32);
        let (mut estimated_ms, mut unseen, mut took_one) = (0.0, 0, false);
        let most_unseen = FIRST_OF_A_LEVEL;
        #[cfg(test)]
        let (budget_ms, most_unseen) = match self.full_batches {
            true => (f64::INFINITY, MOST_TILES),
            false => (budget_ms, most_unseen),
        };
        while keys.len() < room {
            let Some(key) = self.waiting.tiles.take() else {
                break;
            };
            let mut with: Vec<u32> = self.maker.pages_of(key);
            let own = with.len();
            let its_corners = self.maker.corners_of(key);
            if own > slots || its_corners > self.limits.corners {
                self.alone.push_back(key);
                took_one = true;
                continue;
            }
            let cost = self.pacer.cost(key.level);
            unseen += usize::from(!self.pacer.measured(key.level));
            with.extend_from_slice(&pages);
            with.sort_unstable();
            with.dedup();
            let too_dear = estimated_ms + cost > budget_ms && !(at_least_one && keys.is_empty());
            if too_dear
                || unseen > most_unseen
                || with.len() > slots
                || corners + its_corners > self.limits.corners
            {
                self.waiting.tiles.put_back(&[key]);
                break;
            }
            pages = with;
            corners += its_corners;
            estimated_ms += cost;
            if planned.iter().all(|&(level, _)| level != key.level) {
                planned.push((key.level, cost));
            }
            keys.push(key);
        }
        if keys.is_empty() {
            return took_one.then_some(0.0);
        }
        let maker = self.maker;
        match caught(|| gpu.submit(maker, &keys, &pages, machine::bulk_threads())) {
            Ok(flight) => {
                self.flying += keys.len();
                self.flights.push_back(Batch {
                    keys,
                    flight,
                    planned,
                    estimated_ms,
                });
                Some(estimated_ms)
            }
            Err(why) => {
                self.lost(why, &keys);
                None
            }
        }
    }

    /// Gives the CPU's threads what only they can make, then what the GPU would not reach soon:
    /// with no GPU all that waits, the most urgent first, and else the least urgent of what is
    /// more than it makes in the next few frames.
    fn feed_cpu(&mut self) {
        while self.cpu.idle() {
            let key = match self.alone.pop_front() {
                Some(key) => Some(key),
                None if self.gpu.is_none() => self.waiting.tiles.take(),
                None if self.waiting.tiles.waiting() > self.soon() => {
                    self.waiting.tiles.take_last()
                }
                None => None,
            };
            let Some(key) = key else {
                return;
            };
            #[cfg(test)]
            if self.poison == Some(key) {
                self.cpu.send(Job::Poisoned);
                continue;
            }
            self.cpu.send(Job::Make(key));
        }
    }

    /// The tiles the GPU makes in the next few frames.
    fn soon(&self) -> usize {
        if self.tile_ms == 0.0 {
            return self.limits.tiles;
        }
        let share = match self.frame {
            Some((frame, _)) => share_ms(Some(frame)),
            None if self.loading => LOADING_SHARE_MS,
            None => FRAME_SHARE_MS,
        };
        (SOON_FRAMES * share / self.tile_ms) as usize
    }

    /// Takes in every batch the GPU has finished, the oldest first.
    fn collect(&mut self) {
        loop {
            let (Some(gpu), Some(batch)) = (&mut self.gpu, self.flights.front_mut()) else {
                return;
            };
            let ran = caught(|| gpu.collect(&mut batch.flight, machine::bulk_threads()));
            match ran {
                Ok(None) => return,
                Ok(Some(ran)) => self.check(ran),
                Err(why) => return self.lost(why, &[]),
            }
        }
    }

    /// Learns from the oldest batch, which the GPU made as `ran`, and has the CPU make too those
    /// of its tiles that are one in [`SPOT_CHECK`].
    fn check(&mut self, ran: Ran) {
        let batch = self.flights.pop_front().expect("the batch");
        #[cfg_attr(not(test), allow(unused_mut))]
        let mut tiles = ran.tiles;
        #[cfg(test)]
        if std::mem::take(&mut self.garble)
            && let Some(tile) = &mut tiles[0]
        {
            tile.ground[0] ^= 1;
        }
        self.flying -= batch.keys.len();
        self.pacer
            .ran(&batch.planned, batch.estimated_ms, ran.gpu_ms);
        self.tile_ms = ran.gpu_ms / batch.keys.len() as f64;
        {
            let mut stats = lock(&self.stats);
            stats.batches += 1;
            stats.gpu_ms += ran.gpu_ms;
            stats.worst_gpu_ms = stats.worst_gpu_ms.max(ran.gpu_ms);
        }
        self.batches += 1;
        let mut checks_left = 0;
        for (n, (&key, got)) in batch.keys.iter().zip(&tiles).enumerate() {
            if let Some(got) = got
                && (self.made + n as u64).is_multiple_of(SPOT_CHECK)
            {
                checks_left += 1;
                self.cpu.send(Job::Check {
                    batch: self.batches,
                    key,
                    got: got.clone(),
                });
            }
        }
        self.made += batch.keys.len() as u64;
        self.checking.push_back(Checking {
            id: self.batches,
            keys: batch.keys,
            tiles,
            checks_left,
        });
        self.hand_out();
    }

    /// Hands out the batches whose checks have agreed, in the order the GPU made them.
    fn hand_out(&mut self) {
        while self.checking.front().is_some_and(|c| c.checks_left == 0) {
            let batch = self.checking.pop_front().expect("a batch");
            lock(&self.stats).gpu_tiles += batch.tiles.iter().flatten().count() as u64;
            for (key, tile) in batch.keys.into_iter().zip(batch.tiles) {
                match tile {
                    Some(tile) => self.waiting.tiles.finish(key, tile),
                    None => self.alone.push_back(key),
                }
            }
        }
    }

    /// Takes in what a thread of the CPU did.
    fn done(&mut self, did: Did) {
        self.cpu.answered();
        match did {
            Did::Made(key, tile) => {
                lock(&self.stats).cpu_tiles += 1;
                self.waiting.tiles.finish(key, tile);
            }
            Did::Checked { batch, agreed } => {
                // A batch given up since is checked for nothing.
                let Some(checking) = self.checking.iter_mut().find(|c| c.id == batch) else {
                    return;
                };
                match agreed {
                    Ok(()) => {
                        checking.checks_left -= 1;
                        lock(&self.stats).spot_checks += 1;
                        self.hand_out();
                    }
                    Err(why) => self.lost(why, &[]),
                }
            }
            Did::Panicked(why) => panic!("{why}"),
        }
    }

    /// The GPU is given up. Nothing asked for is lost: what it had and `keys` wait again, for
    /// the CPU.
    fn lost(&mut self, why: String, keys: &[TileKey]) {
        self.on_the_cpu_from_here(why);
        let again: Vec<TileKey> = (self.checking.drain(..).map(|c| c.keys))
            .chain(self.flights.drain(..).map(|b| b.keys))
            .flatten()
            .chain(keys.iter().copied())
            .collect();
        self.flying = 0;
        self.waiting.tiles.put_back(&again);
    }
}
