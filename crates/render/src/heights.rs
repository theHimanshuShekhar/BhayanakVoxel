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

pub(crate) mod pass;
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

use pass::{MOST_CORNERS, MOST_TILES, PAGE_BYTES, Pass, Ran, TILE_BYTES};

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
}

#[derive(Debug, Clone, Copy)]
struct Frame {
    ms: f64,
    loading: bool,
}

enum Message {
    Ask(Vec<TileKey>, Sender<(TileKey, TileHeights)>),
    Frame(Frame),
    Gpu(Box<Setup>),
    Settled(Sender<()>),
    Stop,
}

/// The tiles of one ask, as they come: in the order they are made.
pub struct Asked {
    tiles: Receiver<(TileKey, TileHeights)>,
    left: usize,
}

impl Asked {
    /// Tiles of the ask still to come.
    pub fn left(&self) -> usize {
        self.left
    }

    /// The next tile if one is here, without waiting.
    pub fn ready(&mut self) -> Option<(TileKey, TileHeights)> {
        let tile = self.tiles.try_recv().ok()?;
        self.left -= 1;
        Some(tile)
    }
}

/// Waits for each tile. It ends early only if the service is gone.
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
                let maker = HeightMaker::new(&map);
                let mut worker = Worker::new(&maker, shared);
                let setup = match memory {
                    Ok(memory) => {
                        let map = map.clone();
                        let thread = std::thread::Builder::new()
                            .name("tile heights setup".to_string())
                            .spawn(move || {
                                let made = caught(|| {
                                    set_up(&device, &queue, &HeightMaker::new(&map), memory)
                                });
                                // The service may be gone by now.
                                let _ = own.send(Message::Gpu(Box::new(made)));
                            })
                            .expect("a thread to set up tile heights");
                        Some(thread)
                    }
                    Err(why) => {
                        worker.settle(Err(why));
                        None
                    }
                };
                worker.run(&inbox);
                if let Some(setup) = setup {
                    // It has caught its own panic.
                    let _ = setup.join();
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

    /// Asks for the tiles `keys`, from any thread.
    ///
    /// # Panics
    ///
    /// If the Planet has no such tile, as `HeightMaker::tiles` does.
    pub fn ask(&self, keys: &[TileKey]) -> Asked {
        for &key in keys {
            assert!(holds(self.radius, key), "no such tile: {key:?}");
        }
        let (sender, tiles) = mpsc::channel();
        // The worker is only gone if it panicked; the ask then ends with tiles left.
        let _ = self.messages.send(Message::Ask(keys.to_vec(), sender));
        Asked {
            tiles,
            left: keys.len(),
        }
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

/// A tile asked for, and where it goes.
struct Job {
    key: TileKey,
    to: Sender<(TileKey, TileHeights)>,
}

impl Job {
    fn send(&self, tile: TileHeights) {
        // Whoever asked may no longer be waiting.
        let _ = self.to.send((self.key, tile));
    }
}

struct Worker<'m> {
    maker: &'m HeightMaker<'m>,
    gpu: Option<Pass>,
    limits: Limits,
    pacer: Pacer,
    waiting: VecDeque<Job>,
    /// The last frame and when it was told, while frames are coming.
    frame: Option<(Frame, Instant)>,
    /// Whether the GPU's setup has ended, and who waits for that.
    settled: bool,
    until_settled: Vec<Sender<()>>,
    /// Tiles the GPU has made, which says which are made by the CPU too.
    made: u64,
    stats: Arc<Mutex<Stats>>,
}

impl<'m> Worker<'m> {
    fn new(maker: &'m HeightMaker<'m>, stats: Arc<Mutex<Stats>>) -> Worker<'m> {
        Worker {
            maker,
            gpu: None,
            limits: Limits { slots: 0, tiles: 0 },
            pacer: Pacer::new(),
            waiting: VecDeque::new(),
            frame: None,
            settled: false,
            until_settled: Vec::new(),
            made: 0,
            stats,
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
        self.until_settled.clear();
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

    /// Takes in one message; `false` to stop. `framed` is set by a frame.
    fn take(&mut self, message: Message, framed: &mut bool) -> bool {
        match message {
            Message::Ask(keys, to) => {
                let jobs = keys.into_iter().map(|key| Job {
                    key,
                    to: to.clone(),
                });
                self.waiting.extend(jobs);
            }
            Message::Frame(frame) => {
                self.frame = Some((frame, Instant::now()));
                *framed = true;
            }
            Message::Gpu(setup) => self.settle(*setup),
            Message::Settled(to) => {
                if !self.settled {
                    self.until_settled.push(to);
                }
            }
            Message::Stop => return false,
        }
        true
    }

    /// Makes what is asked for until told to stop.
    fn run(&mut self, inbox: &Receiver<Message>) {
        loop {
            self.frame = self.frame.filter(|(_, told)| told.elapsed() < NO_FRAME);
            // The GPU makes a batch a frame; without a GPU, or with no frames, one after another.
            let paced = self.frame.filter(|_| self.gpu.is_some());
            let message = match paced {
                _ if self.waiting.is_empty() => {
                    inbox.recv().map_err(|_| RecvTimeoutError::Disconnected)
                }
                Some((_, told)) => inbox.recv_timeout(NO_FRAME.saturating_sub(told.elapsed())),
                None => inbox.try_recv().map_err(|e| match e {
                    TryRecvError::Empty => RecvTimeoutError::Timeout,
                    TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
                }),
            };
            let mut framed = false;
            match message {
                Ok(first) => {
                    if !self.take(first, &mut framed) {
                        return;
                    }
                    while let Ok(next) = inbox.try_recv() {
                        if !self.take(next, &mut framed) {
                            return;
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if (paced.is_some() && !framed) || self.waiting.is_empty() {
                continue;
            }
            if self.gpu.is_some() {
                self.gpu_batch();
            } else {
                let count = self.waiting.len().min(2 * machine::bulk_threads());
                let jobs: Vec<Job> = self.waiting.drain(..count).collect();
                self.on_cpu(&jobs);
            }
        }
    }

    fn on_cpu(&self, jobs: &[Job]) {
        if jobs.is_empty() {
            return;
        }
        let keys: Vec<TileKey> = jobs.iter().map(|j| j.key).collect();
        let tiles = self.maker.tiles(&keys, machine::bulk_threads());
        lock(&self.stats).cpu_tiles += jobs.len() as u64;
        for (job, tile) in jobs.iter().zip(tiles) {
            job.send(tile);
        }
    }

    /// One batch of the waiting tiles, oldest first: as many as the frame's share, the pages on
    /// the GPU and the corner buffer hold. A tile that needs more than all of them goes to the
    /// CPU.
    fn gpu_batch(&mut self) {
        let Some(gpu) = &mut self.gpu else {
            return;
        };
        let want = self
            .pacer
            .tiles(share_ms(self.frame.map(|(frame, _)| frame)))
            .min(self.limits.tiles)
            .min(MOST_TILES);
        let slots = gpu.slots();
        let (mut jobs, mut alone) = (Vec::new(), Vec::new());
        let (mut pages, mut corners) = (Vec::new(), 0_u32);
        while jobs.len() < want {
            let Some(job) = self.waiting.pop_front() else {
                break;
            };
            let mut with: Vec<u32> = self.maker.pages_of(job.key);
            let own = with.len();
            let its_corners = self.maker.corners_of(job.key);
            if own > slots || its_corners > MOST_CORNERS {
                alone.push(job);
                continue;
            }
            with.extend_from_slice(&pages);
            with.sort_unstable();
            with.dedup();
            if with.len() > slots || corners + its_corners > MOST_CORNERS {
                self.waiting.push_front(job);
                break;
            }
            pages = with;
            corners += its_corners;
            jobs.push(job);
        }
        let keys: Vec<TileKey> = jobs.iter().map(|j| j.key).collect();
        let maker = self.maker;
        let made = self.made;
        let ran = caught(|| {
            let ran = gpu.run(maker, &keys, &pages, machine::bulk_threads())?;
            let checks = spot_check(maker, &keys, &ran, made)?;
            Ok((ran, checks))
        });
        match ran {
            Ok((ran, checks)) => {
                if !jobs.is_empty() {
                    self.pacer.ran(jobs.len(), ran.gpu_ms);
                    self.made += jobs.len() as u64;
                    let mut stats = lock(&self.stats);
                    stats.batches += 1;
                    stats.gpu_ms += ran.gpu_ms;
                    stats.worst_gpu_ms = stats.worst_gpu_ms.max(ran.gpu_ms);
                    stats.gpu_tiles += ran.tiles.iter().flatten().count() as u64;
                    stats.spot_checks += checks;
                }
                for (job, tile) in jobs.into_iter().zip(ran.tiles) {
                    match tile {
                        Some(tile) => job.send(tile),
                        None => alone.push(job),
                    }
                }
            }
            Err(why) => {
                // Nothing asked for is lost: these wait again, for the CPU.
                self.on_the_cpu_from_here(why);
                for job in jobs.into_iter().rev() {
                    self.waiting.push_front(job);
                }
            }
        }
        self.on_cpu(&alone);
    }
}
