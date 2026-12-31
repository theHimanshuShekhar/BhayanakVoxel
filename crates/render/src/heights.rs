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

pub(crate) mod pass;
mod queue;
#[cfg(test)]
mod tests;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use planet_gen::heights::gpu::holds;
use planet_gen::heights::{HeightMaker, TileHeights, TileKey};
use planet_gen::world_map::WorldMap;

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
    /// Tiles of one batch.
    pub tiles: usize,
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
        let taken = ice_bytes + tiles * 2 * TILE_BYTES + SPARE_BYTES;
        let slots = (budget.saturating_sub(taken).min(binding) / PAGE_BYTES).min(pages as u64);
        let enough = tiles > 0 && ice_bytes <= binding && slots >= LEAST_SLOTS.min(pages as u64);
        enough.then_some(Limits {
            slots: slots as usize,
            tiles: tiles as usize,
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
    Settled(Sender<()>),
    Stop,
    /// The worker panics when it comes to make this tile on the CPU.
    #[cfg(test)]
    Poison(TileKey),
    /// The next batch of the GPU comes back with a wrong first height.
    #[cfg(test)]
    Garble,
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
        let worker = std::thread::Builder::new()
            .name("tile heights".to_string())
            .spawn(move || {
                // Outside what may panic, as the inbox is: the reason is recorded before the
                // waiting asks are dropped, so whoever finds the service gone can read it.
                let mut waiting = Waiting::default();
                let served = catch_unwind(AssertUnwindSafe(|| {
                    let maker = HeightMaker::new(&map);
                    let mut worker = Worker::new(&maker, &mut waiting, shared.clone());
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

/// Sizes the batches from what the ones before them took.
struct Pacer {
    /// GPU ms a tile. A guess until the first batch.
    tile_ms: f64,
    last: usize,
}

impl Pacer {
    fn new() -> Pacer {
        Pacer {
            tile_ms: 0.5,
            last: 4,
        }
    }

    /// Tiles of the next batch: what fits `share_ms`, and at most twice the last batch.
    fn tiles(&mut self, share_ms: f64) -> usize {
        self.last = ((share_ms / self.tile_ms) as usize).clamp(1, self.last * 2);
        self.last
    }

    /// Learns from a batch. A dearer tile counts at once and a cheaper one slowly, so that a
    /// batch rarely takes more than its share.
    fn ran(&mut self, tiles: usize, gpu_ms: f64) {
        let tile_ms = (gpu_ms / tiles as f64).max(0.001);
        self.tile_ms = if tile_ms > self.tile_ms {
            tile_ms
        } else {
            0.75 * self.tile_ms + 0.25 * tile_ms
        };
    }
}

/// Makes on the CPU too those tiles of a batch that are one in [`SPOT_CHECK`], counted from
/// `made` tiles before it: how many, or an error if any byte differs. No tile of a batch is
/// handed out before its checks.
fn spot_check(
    maker: &HeightMaker<'_>,
    keys: &[TileKey],
    ran: &Ran,
    made: u64,
) -> Result<u64, String> {
    let checked: Vec<usize> = (0..keys.len())
        .filter(|&n| (made + n as u64).is_multiple_of(SPOT_CHECK) && ran.tiles[n].is_some())
        .collect();
    let of: Vec<TileKey> = checked.iter().map(|&n| keys[n]).collect();
    let want = maker.tiles(&of, machine::bulk_threads());
    for (&n, want) in checked.iter().zip(want) {
        if ran.tiles[n].as_ref() != Some(&want) {
            return Err(format!("the GPU made other bytes at {:?}", keys[n]));
        }
    }
    Ok(checked.len() as u64)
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
}

struct Worker<'m> {
    maker: &'m HeightMaker<'m>,
    gpu: Option<Pass>,
    limits: Limits,
    pacer: Pacer,
    waiting: &'m mut Waiting,
    flight: Option<Batch>,
    /// The last frame and when it was told, while frames are coming.
    frame: Option<(Frame, Instant)>,
    /// Whether a frame has passed since the last batch.
    due: bool,
    /// Whether the GPU's setup has ended.
    settled: bool,
    /// Tiles the GPU has made, which says which are made by the CPU too.
    made: u64,
    stats: Arc<Mutex<Stats>>,
    #[cfg(test)]
    poison: Option<TileKey>,
    #[cfg(test)]
    garble: bool,
}

impl<'m> Worker<'m> {
    fn new(
        maker: &'m HeightMaker<'m>,
        waiting: &'m mut Waiting,
        stats: Arc<Mutex<Stats>>,
    ) -> Worker<'m> {
        Worker {
            maker,
            gpu: None,
            limits: Limits { slots: 0, tiles: 0 },
            pacer: Pacer::new(),
            waiting,
            flight: None,
            frame: None,
            due: false,
            settled: false,
            made: 0,
            stats,
            #[cfg(test)]
            poison: None,
            #[cfg(test)]
            garble: false,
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
                self.due = true;
            }
            Message::Gpu(setup) => self.settle(*setup),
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
        }
        true
    }

    /// Makes what is asked for until told to stop. It never waits for the GPU inside wgpu, so it
    /// is quick to stop.
    fn run(&mut self, inbox: &Receiver<Message>) {
        loop {
            self.frame = self.frame.filter(|(_, told)| told.elapsed() < NO_FRAME);
            // The GPU makes a batch a frame; without a GPU, or with no frames, one after another.
            let paced = self.frame.filter(|_| self.gpu.is_some());
            let idle = self.flight.is_none();
            let message = match paced {
                _ if idle && self.waiting.tiles.waiting() == 0 => {
                    inbox.recv().map_err(|_| RecvTimeoutError::Disconnected)
                }
                Some((_, told)) if idle && !self.due => {
                    inbox.recv_timeout(NO_FRAME.saturating_sub(told.elapsed()))
                }
                _ => inbox.try_recv().map_err(|e| match e {
                    TryRecvError::Empty => RecvTimeoutError::Timeout,
                    TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
                }),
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
            if self.flight.is_some() {
                self.collect();
                if self.flight.is_some() {
                    // Not a channel's timeout: it is coarser than this on Windows.
                    std::thread::sleep(Duration::from_micros(100));
                    continue;
                }
            }
            let paced = self.frame.is_some() && self.gpu.is_some();
            if (paced && !self.due) || self.waiting.tiles.waiting() == 0 {
                continue;
            }
            if self.gpu.is_some() {
                self.due = false;
                self.submit();
            } else {
                let count = 2 * machine::bulk_threads();
                let keys: Vec<TileKey> = std::iter::from_fn(|| self.waiting.tiles.take())
                    .take(count)
                    .collect();
                self.on_cpu(&keys);
            }
        }
    }

    fn on_cpu(&mut self, keys: &[TileKey]) {
        if keys.is_empty() {
            return;
        }
        #[cfg(test)]
        assert!(
            !self.poison.is_some_and(|key| keys.contains(&key)),
            "a poisoned tile"
        );
        let tiles = self.maker.tiles(keys, machine::bulk_threads());
        lock(&self.stats).cpu_tiles += keys.len() as u64;
        for (&key, tile) in keys.iter().zip(tiles) {
            self.waiting.tiles.finish(key, tile);
        }
    }

    /// Hands the GPU one batch of the waiting tiles, the most urgent first: as many as the
    /// frame's share, the pages on the GPU and the corner buffer hold. A tile that needs more
    /// than all of them goes to the CPU.
    fn submit(&mut self) {
        let Some(gpu) = &mut self.gpu else {
            return;
        };
        let want = self
            .pacer
            .tiles(share_ms(self.frame.map(|(frame, _)| frame)))
            .min(self.limits.tiles)
            .min(MOST_TILES);
        let slots = gpu.slots();
        let (mut keys, mut alone) = (Vec::new(), Vec::new());
        let (mut pages, mut corners) = (Vec::new(), 0_u32);
        while keys.len() < want {
            let Some(key) = self.waiting.tiles.take() else {
                break;
            };
            let mut with: Vec<u32> = self.maker.pages_of(key);
            let own = with.len();
            let its_corners = self.maker.corners_of(key);
            if own > slots || its_corners > MOST_CORNERS {
                alone.push(key);
                continue;
            }
            with.extend_from_slice(&pages);
            with.sort_unstable();
            with.dedup();
            if with.len() > slots || corners + its_corners > MOST_CORNERS {
                self.waiting.tiles.put_back(&[key]);
                break;
            }
            pages = with;
            corners += its_corners;
            keys.push(key);
        }
        if !keys.is_empty() {
            let maker = self.maker;
            match caught(|| gpu.submit(maker, &keys, &pages, machine::bulk_threads())) {
                Ok(flight) => self.flight = Some(Batch { keys, flight }),
                Err(why) => self.lost(why, &keys),
            }
        }
        self.on_cpu(&alone);
    }

    /// Hands out the batch of the GPU if it has finished.
    fn collect(&mut self) {
        let (Some(gpu), Some(batch)) = (&mut self.gpu, &mut self.flight) else {
            return;
        };
        let (maker, made) = (self.maker, self.made);
        #[cfg(test)]
        let garble = &mut self.garble;
        let ran = caught(|| {
            #[cfg_attr(not(test), allow(unused_mut))]
            let Some(mut ran) = gpu.collect(&mut batch.flight, machine::bulk_threads())? else {
                return Ok(None);
            };
            #[cfg(test)]
            if std::mem::take(garble)
                && let Some(tile) = &mut ran.tiles[0]
            {
                tile.ground[0] ^= 1;
            }
            let checks = spot_check(maker, &batch.keys, &ran, made)?;
            Ok(Some((ran, checks)))
        });
        match ran {
            Ok(None) => {}
            Ok(Some((ran, checks))) => {
                let keys = self.flight.take().expect("the batch").keys;
                self.pacer.ran(keys.len(), ran.gpu_ms);
                self.made += keys.len() as u64;
                {
                    let mut stats = lock(&self.stats);
                    stats.batches += 1;
                    stats.gpu_ms += ran.gpu_ms;
                    stats.worst_gpu_ms = stats.worst_gpu_ms.max(ran.gpu_ms);
                    stats.gpu_tiles += ran.tiles.iter().flatten().count() as u64;
                    stats.spot_checks += checks;
                }
                let mut alone = Vec::new();
                for (key, tile) in keys.into_iter().zip(ran.tiles) {
                    match tile {
                        Some(tile) => self.waiting.tiles.finish(key, tile),
                        None => alone.push(key),
                    }
                }
                self.on_cpu(&alone);
            }
            Err(why) => {
                let keys = self.flight.take().expect("the batch").keys;
                self.lost(why, &keys);
            }
        }
    }

    /// The GPU is given up. Nothing asked for is lost: `keys` wait again, for the CPU.
    fn lost(&mut self, why: String, keys: &[TileKey]) {
        self.on_the_cpu_from_here(why);
        self.waiting.tiles.put_back(keys);
    }
}
