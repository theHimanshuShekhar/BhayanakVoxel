//! Tile heights on the GPU (#562): the twin of `planet_gen::heights`, which is the definition.
//! Both sides make the same bytes, so which side made a tile changes nothing.
//!
//! [`HeightService`] takes asks from any thread and hands back whole tiles. One worker thread
//! merges what is waiting into one batch of the GPU, at most one batch a frame, sized so that
//! the pass keeps within its share of the frame.

mod pass;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use planet_gen::heights::gpu::holds;
use planet_gen::heights::{HeightMaker, TileHeights, TileKey};
use planet_gen::world_map::WorldMap;

use pass::{MOST_CORNERS, MOST_TILES, PAGE_BYTES, Pass, TILE_BYTES};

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
    /// (`machine::profile()`). It returns at once: the worker thread sets itself up, and asks
    /// wait for that.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        map: Arc<WorldMap>,
        profile: &machine::Profile,
    ) -> HeightService {
        let memory = Memory::Budget(memory_budget(profile));
        Self::start(device, queue, map, memory)
    }

    fn start(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        map: Arc<WorldMap>,
        memory: Memory,
    ) -> HeightService {
        let (messages, inbox) = mpsc::channel();
        let stats = Arc::new(Mutex::new(Stats::default()));
        let radius = map.radius();
        let (device, queue, shared) = (device.clone(), queue.clone(), stats.clone());
        let worker = std::thread::Builder::new()
            .name("tile heights".to_string())
            .spawn(move || {
                let maker = HeightMaker::new(&map);
                Worker::new(&maker, &device, &queue, memory, shared).run(&inbox);
            })
            .expect("a thread for tile heights");
        HeightService {
            messages,
            radius,
            stats,
            worker: Some(worker),
        }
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
    stats: Arc<Mutex<Stats>>,
}

impl<'m> Worker<'m> {
    fn new(
        maker: &'m HeightMaker<'m>,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        memory: Memory,
        stats: Arc<Mutex<Stats>>,
    ) -> Worker<'m> {
        let limits = match memory {
            Memory::Budget(budget) => {
                let pages = 6 * (maker.pages_along() * maker.pages_along()) as usize;
                let ice_bytes = 4 * maker.glaciers().words.len() as u64;
                Limits::within(budget, pages, ice_bytes, &device.limits())
                    .ok_or_else(|| format!("{} MiB of GPU memory are too few", budget >> 20))
            }
            #[cfg(test)]
            Memory::Set(limits) => Ok(limits),
        };
        let made = limits.and_then(|limits| {
            let pass = Pass::new(device, queue, maker, limits.slots)?;
            Ok((pass, limits))
        });
        let (gpu, limits) = match made {
            Ok((pass, limits)) => {
                lock(&stats).limits = Some(limits);
                (Some(pass), limits)
            }
            Err(why) => {
                lock(&stats).fallback = Some(why);
                (None, Limits { slots: 0, tiles: 0 })
            }
        };
        Worker {
            maker,
            gpu,
            limits,
            pacer: Pacer::new(),
            waiting: VecDeque::new(),
            frame: None,
            stats,
        }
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
        match gpu.run(self.maker, &keys, &pages, machine::bulk_threads()) {
            Ok(ran) => {
                if !jobs.is_empty() {
                    self.pacer.ran(jobs.len(), ran.gpu_ms);
                    let mut stats = lock(&self.stats);
                    stats.batches += 1;
                    stats.gpu_ms += ran.gpu_ms;
                    stats.worst_gpu_ms = stats.worst_gpu_ms.max(ran.gpu_ms);
                    stats.gpu_tiles += ran.tiles.iter().flatten().count() as u64;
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
                lock(&self.stats).fallback = Some(why);
                self.gpu = None;
                lock(&self.stats).limits = None;
                for job in jobs.into_iter().rev() {
                    self.waiting.push_front(job);
                }
            }
        }
        self.on_cpu(&alone);
    }
}
