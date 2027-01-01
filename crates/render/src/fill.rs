//! The fill of plain ground bricks on the GPU (#562): the twin of `planet_gen::fill`, which is
//! the definition. Both sides make the same bytes, so which side made a region changes nothing.
//!
//! [`FillService`] takes regions of bricks from any thread and hands back each one's bricks. One
//! worker thread puts waiting regions into batches. A batch is one submission of the height pass
//! and the fill pass, so the heights never come back to the CPU, and then one that copies back
//! the mixed bricks only. Several batches are in flight, and a frame's batches together are sized
//! to its share of the frame.
//!
//! The CPU makes the regions instead while the GPU is being set up, and for good if the GPU lacks
//! something, has too little memory, is lost, or once makes other bytes than the CPU: at the
//! self-check of the start, or at the brick of one region in [`SPOT_CHECK`] that is made both
//! ways after it (ADR 0003). Nothing asked for is lost in any of these.
//!
//! The service does not ask whether a region is plain: `Planet::plain` is the caller's to ask.

mod checks;
mod pass;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

use brick_store::BrickCoord;
use planet_gen::fill::{self, Filled, Place};
use planet_gen::heights::gpu::{PAGE_TEXELS, holds};
use planet_gen::heights::{HeightMaker, TileKey};
use planet_gen::planet::Planet;
use planet_gen::planet::plain::Region;

pub use crate::heights::Side;
use crate::heights::pass::{MOST_CORNERS, MOST_TILES, TILE_BYTES};
use crate::heights::{CORNER_BYTES, LEAST_CORNERS};
use crate::share::{Allowance, Claim, NO_FRAME, Share};
use pass::{AIR, BRICK_WORDS, Batch, Brick, Done, MIXED, NOT_MADE, Pass};

/// A batch that is not back in this long is taken for a lost device.
const GIVE_UP: Duration = Duration::from_secs(5);
/// How long the worker waits before it looks again for time in the budget.
const NAP_FOR_BUDGET: Duration = Duration::from_millis(2);
/// The least bricks of a region that is sent in parts.
const LEAST_PART: usize = 64;
/// How long the worker waits for a message while batches are in flight.
const NAP: Duration = Duration::from_micros(100);

/// The least and the most GPU memory the service holds.
const MEMORY_FLOOR: u64 = 96 << 20;
const MEMORY_CEILING: u64 = 512 << 20;
/// The part of the video memory it takes between them.
const MEMORY_SHARE: u64 = 32;
/// The part of the PC's memory, where the GPU shares it: 16 GB give 256 MiB.
const SHARED_MEMORY_SHARE: u64 = 64;
/// What the height pass holds besides its pages, tiles, ridged corners and ice: strata cells,
/// the batch's numbers and the World's.
const HEIGHTS_REST: u64 = 8 << 20;
/// The part of the budget for a batch's heights, and for its ridged corners.
const HEIGHTS_PART: u64 = 8;
const CORNERS_PART: u64 = 16;
/// Batches in flight, fewer where the memory is too small for them.
const IN_FLIGHT: u64 = 4;
/// Batches in flight before the first has said what one takes.
const FIRST_IN_FLIGHT: usize = 1;
/// The least and the most bricks one batch holds: the dispatch cannot be longer.
const LEAST_CAPACITY: u64 = 4096;
const MOST_CAPACITY: u64 = 65_535;
/// The most tiles of one batch's heights.
const BATCH_TILES: usize = 512;
/// With fewer pages of the World map than this, the CPU does it better.
const LEAST_PAGES: u64 = 256;
/// One region in this many that the GPU makes has a brick made by the CPU too, and compared.
const SPOT_CHECK: u64 = 512;
/// The coarsest level the GPU fills: above it the shader's 32-bit products could overflow.
const GPU_LEVELS: u8 = 16;
/// The most bricks along a region's side.
const MOST_SIDE: u32 = 32;

/// The GPU memory the service may hold on the machine of `profile`: a part of the video memory,
/// or for a GPU that shares the PC's memory (an integrated one, or one not known) of that.
pub fn memory_budget(profile: &machine::Profile) -> u64 {
    profile
        .video_memory
        .map_or(profile.memory / SHARED_MEMORY_SHARE, |video| {
            video / MEMORY_SHARE
        })
        .clamp(MEMORY_FLOOR, MEMORY_CEILING)
}

/// The tiles whose columns are kept, by the machine's memory.
fn columns_kept(profile: &machine::Profile) -> usize {
    (profile.memory >> 20).clamp(1024, 16_384) as usize
}

/// How much of the GPU the service holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Pages of the World map on the GPU at a time.
    pub pages: usize,
    /// Batches in flight.
    pub in_flight: usize,
    /// Bricks of one batch.
    pub bricks: usize,
    /// Height tiles of one batch.
    pub tiles: usize,
    /// Ridged corners of one batch.
    pub corners: u32,
}

impl Limits {
    /// What `budget` bytes hold, of a map of `pages` pages whose Glaciers take `ice_bytes`, on a
    /// device of `device`'s limits; `None` if they are too few for the GPU to be of use. A
    /// batch's heights and ridged corners come first, and of the rest half is for the map's
    /// pages.
    fn within(budget: u64, pages: u64, ice_bytes: u64, device: &wgpu::Limits) -> Option<Limits> {
        let binding = device
            .max_storage_buffer_binding_size
            .min(device.max_buffer_size);
        let page_bytes = PAGE_TEXELS as u64 * 4;
        let tiles = (budget / HEIGHTS_PART / TILE_BYTES)
            .min(binding / TILE_BYTES)
            .min(u64::from(device.max_compute_workgroups_per_dimension) / 64)
            .min(MOST_TILES.min(BATCH_TILES) as u64);
        let corners = (budget / CORNERS_PART / CORNER_BYTES)
            .clamp(u64::from(LEAST_CORNERS), u64::from(MOST_CORNERS))
            .min(binding / CORNER_BYTES);
        let heights = ice_bytes + tiles * TILE_BYTES + corners * CORNER_BYTES + HEIGHTS_REST;
        let budget = budget.saturating_sub(heights);
        let held = (budget / 2 / page_bytes)
            .min(binding / page_bytes)
            .min(pages);
        let a_brick = pass::SLOT_BYTES_A_BRICK + pass::SHARED_BYTES_A_BRICK;
        let room = budget / 2 / a_brick;
        let in_flight = (room / LEAST_CAPACITY).min(IN_FLIGHT);
        if held < LEAST_PAGES.min(pages) || in_flight == 0 {
            return None;
        }
        let bricks = (room / in_flight)
            .min(binding / (BRICK_WORDS as u64 * 4))
            .min(u64::from(device.max_compute_workgroups_per_dimension))
            .min(MOST_CAPACITY);
        (bricks >= LEAST_CAPACITY && tiles > 0 && ice_bytes <= binding).then_some(Limits {
            pages: held as usize,
            in_flight: in_flight as usize,
            bricks: bricks as usize,
            tiles: tiles as usize,
            corners: corners as u32,
        })
    }
}

/// The bricks of one region, in the order of [`Region::coords`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionFill {
    pub region: Region,
    /// [`AIR`], a solid brick's Material, or [`MIXED`] and its place in `voxels`.
    classes: Vec<u32>,
    /// 512 Materials a mixed brick, `x` fastest, in the order of the bricks.
    voxels: Vec<u16>,
}

/// What a brick of a [`RegionFill`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class<'a> {
    Air,
    Solid(u16),
    /// The Material of each Voxel, `x` fastest, 0 for air.
    Mixed(&'a [u16]),
}

impl RegionFill {
    /// A region of which no brick has come yet.
    fn empty(region: Region) -> RegionFill {
        RegionFill {
            region,
            classes: Vec::new(),
            voxels: Vec::new(),
        }
    }

    /// Takes the region's next `count` bricks from those of a finished batch that start at
    /// `first`; `false` if the GPU lacked something for one of them.
    fn decode(&mut self, done: &Done, first: usize, count: usize) -> bool {
        let classes = &done.classes[first..first + count];
        let mixed = classes.iter().filter(|&&c| c & MIXED != 0).count();
        self.classes.reserve(count);
        self.voxels.reserve(512 * mixed);
        for &class in classes {
            if class == NOT_MADE {
                return false;
            }
            self.classes.push(if class & MIXED != 0 {
                let from = (class & !MIXED) as usize * BRICK_WORDS;
                let at = self.voxels.len() / 512;
                self.voxels
                    .extend_from_slice(bytemuck::cast_slice(&done.mixed[from..from + BRICK_WORDS]));
                MIXED | at as u32
            } else {
                class
            });
        }
        true
    }

    fn from_filled(region: Region, bricks: &[Filled]) -> RegionFill {
        let mut out = RegionFill {
            region,
            classes: Vec::with_capacity(bricks.len()),
            voxels: Vec::new(),
        };
        for brick in bricks {
            out.classes.push(match brick {
                Filled::Air => AIR,
                &Filled::Solid(material) => u32::from(material),
                Filled::Mixed(voxels) => {
                    let at = out.voxels.len() / 512;
                    out.voxels.extend_from_slice(&voxels[..]);
                    MIXED | at as u32
                }
            });
        }
        out
    }

    /// The bricks of the region.
    pub fn len(&self) -> usize {
        self.classes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    /// The mixed bricks of the region.
    pub fn mixed(&self) -> usize {
        self.voxels.len() / 512
    }

    pub fn class(&self, brick: usize) -> Class<'_> {
        match self.classes[brick] {
            AIR => Class::Air,
            c if c & MIXED != 0 => {
                let at = (c & !MIXED) as usize * 512;
                Class::Mixed(&self.voxels[at..at + 512])
            }
            material => Class::Solid(material as u16),
        }
    }

    /// The brick as `planet_gen::fill` gives it.
    pub fn filled(&self, brick: usize) -> Filled {
        match self.class(brick) {
            Class::Air => Filled::Air,
            Class::Solid(material) => Filled::Solid(material),
            Class::Mixed(voxels) => Filled::Mixed(Box::new(std::array::from_fn(|i| voxels[i]))),
        }
    }
}

/// The tiles a brick's Voxels read: the least, and the four from it.
fn read_tiles(place: &Place) -> ([i32; 2], [TileKey; 4]) {
    let span: [[i32; 2]; 2] = std::array::from_fn(|a| {
        let cells = place.corners.map(|c| place.origin[a] + (c[a] >> 16));
        let low = cells.iter().copied().min().unwrap_or(0);
        let high = cells.iter().copied().max().unwrap_or(0);
        // A Voxel reads the point after its own too.
        [low.div_euclid(64), (high + 1).div_euclid(64)]
    });
    let keys = std::array::from_fn(|n| TileKey {
        face: place.face as u8,
        level: place.level as u8,
        at: [
            (span[0][0] + (n & 1) as i32).min(span[0][1]),
            (span[1][0] + (n >> 1) as i32).min(span[1][1]),
        ],
    });
    ([span[0][0], span[1][0]], keys)
}

fn places(sea: f64, region: Region, threads: usize) -> Vec<Place> {
    let coords: Vec<BrickCoord> = region.coords().collect();
    // Pieces of a fixed size, each with its own angles.
    let pieces: Vec<&[BrickCoord]> = coords.chunks(512).collect();
    machine::par_map(&pieces, 1, threads, |piece| {
        Place::many(sea, region.level, piece)
    })
    .concat()
}

/// The region made on the CPU, on `threads` threads: what the GPU makes, byte for byte. The
/// Planet keeps the tiles it reads, for the regions beside this one.
pub fn cpu_fill(planet: &Planet, region: Region, threads: usize) -> RegionFill {
    let places = places(planet.sea_radius(), region, threads);
    let bricks = machine::par_map(&places, 8, threads, |place| planet.fill_at_place(place));
    RegionFill::from_filled(region, &bricks)
}

/// What a brick of an edged region of `side` bricks a side is, by its place `i`: 0 inside the
/// shell, 1 on a face of it, 2 on an edge or a corner of it.
fn shell(side: u32, i: usize) -> i32 {
    let side = side as usize;
    let at = [i % side, i / side % side, i / side / side];
    let ends = at.iter().filter(|&&a| a == 0 || a + 1 == side).count();
    ends.min(2) as i32
}

/// `fill` as an edged ask gives it (#562 trial): inside the shell as it is; of a brick on a face
/// of it only whether it is solid all through ([`Class::Solid`] of 1) or not ([`Class::Air`]);
/// [`Class::Air`] of the rest.
fn edged(fill: RegionFill) -> RegionFill {
    let bricks: Vec<Filled> = (0..fill.len())
        .map(|i| match shell(fill.region.bricks, i) {
            0 => fill.filled(i),
            1 if match fill.class(i) {
                Class::Air => false,
                Class::Solid(_) => true,
                Class::Mixed(voxels) => voxels.iter().all(|&v| v != 0),
            } =>
            {
                Filled::Solid(1)
            }
            _ => Filled::Air,
        })
        .collect();
    RegionFill::from_filled(fill.region, &bricks)
}

/// [`cpu_fill`] as [`FillService::ask_edged`] gives it.
pub fn cpu_fill_edged(planet: &Planet, region: Region, threads: usize) -> RegionFill {
    edged(cpu_fill(planet, region, threads))
}

/// A region whose bricks are placed, ready but for where a batch puts its tiles.
struct Prepared {
    /// A brick's `slots` count in `keys` until a batch takes it.
    bricks: Vec<Brick>,
    /// The tiles of the region's bricks, each once, in order.
    keys: Vec<TileKey>,
}

impl Prepared {
    /// Bricks `from..from + count` alone, with only the tiles they read.
    fn part(&self, from: usize, count: usize) -> Prepared {
        let bricks = &self.bricks[from..from + count];
        let used: BTreeSet<u32> = bricks.iter().flat_map(|b| b.slots).collect();
        let used: Vec<u32> = used.into_iter().collect();
        let to = |slot: u32| used.binary_search(&slot).expect("a used tile") as u32;
        Prepared {
            keys: used.iter().map(|&s| self.keys[s as usize]).collect(),
            bricks: (bricks.iter())
                .map(|brick| Brick {
                    slots: brick.slots.map(to),
                    ..*brick
                })
                .collect(),
        }
    }

    fn new(sea: f64, region: Region, is_edged: bool, threads: usize) -> Prepared {
        let places = places(sea, region, threads);
        let tiles: Vec<([i32; 2], [TileKey; 4])> = places.iter().map(read_tiles).collect();
        let keys: BTreeSet<TileKey> = tiles.iter().flat_map(|t| t.1).collect();
        let keys: Vec<TileKey> = keys.into_iter().collect();
        // Neighbours mostly read the same four tiles.
        let mut last = None;
        let bricks = (places.iter().zip(&tiles))
            .enumerate()
            .map(|(i, (place, &(tile0, own)))| {
                let slots = match last {
                    Some((of, slots)) if of == own => slots,
                    _ => own.map(|k| keys.binary_search(&k).expect("a key of the region") as u32),
                };
                last = Some((own, slots));
                Brick {
                    corners: place.corners,
                    origin: place.origin,
                    face: place.face,
                    level: place.level,
                    tile0,
                    pad: [if is_edged { shell(region.bricks, i) } else { 0 }, 0],
                    slots,
                }
            })
            .collect();
        Prepared { bricks, keys }
    }
}

/// What is kept of one tile: what it costs the height pass, and its columns as the shader reads
/// them.
struct Tile {
    pages: Vec<u32>,
    corners: u32,
    columns: Vec<i32>,
    used: u64,
}

/// The tiles of the batches, the ones used longest ago dropped first.
struct Tiles {
    of: BTreeMap<TileKey, Tile>,
    kept: usize,
    now: u64,
}

impl Tiles {
    fn new(kept: usize) -> Tiles {
        Tiles {
            of: BTreeMap::new(),
            kept,
            now: 0,
        }
    }

    /// Holds every key of `keys`, working out what is missing on `threads` threads.
    fn hold(&mut self, planet: &Planet, maker: &HeightMaker<'_>, keys: &[TileKey], threads: usize) {
        self.now += 1;
        let missing: Vec<TileKey> = keys
            .iter()
            .copied()
            .filter(|k| match self.of.get_mut(k) {
                Some(tile) => {
                    tile.used = self.now;
                    false
                }
                None => true,
            })
            .collect();
        let now = self.now;
        let made = machine::par_map(&missing, 1, threads, |&key| {
            let columns = planet
                .fill_columns(key)
                .iter()
                .flat_map(|c| [c.flags as i32, c.turf_from, c.site, c.dip])
                .collect();
            Tile {
                pages: maker.pages_of(key),
                corners: maker.corners_of(key),
                columns,
                used: now,
            }
        });
        self.of.extend(missing.into_iter().zip(made));
    }

    /// Drops down to what is kept.
    fn trim(&mut self) {
        if self.of.len() > self.kept {
            let mut used: Vec<u64> = self.of.values().map(|t| t.used).collect();
            used.sort_unstable();
            let oldest = used[self.of.len() - self.kept];
            self.of.retain(|_, tile| tile.used >= oldest);
        }
    }
}

/// One batch being put together.
#[derive(Default)]
struct Build {
    bricks: Vec<Brick>,
    tiles: Vec<TileKey>,
    at: BTreeMap<TileKey, u32>,
    pages: BTreeSet<u32>,
    corners: u32,
}

impl Build {
    /// Adds `prepared`, whose tiles are held by `tiles`; `false` if the batch cannot hold it too.
    fn add(&mut self, prepared: &Prepared, tiles: &Tiles, limits: Limits) -> bool {
        let new: Vec<TileKey> = (prepared.keys.iter())
            .filter(|k| !self.at.contains_key(k))
            .copied()
            .collect();
        // The pages the batch does not have yet.
        let mut pages: BTreeSet<u32> = BTreeSet::new();
        let mut corners = self.corners;
        for key in &new {
            let tile = &tiles.of[key];
            pages.extend(tile.pages.iter().filter(|p| !self.pages.contains(p)));
            corners = corners.saturating_add(tile.corners);
        }
        if self.bricks.len() + prepared.bricks.len() > limits.bricks
            || self.tiles.len() + new.len() > limits.tiles
            || self.pages.len() + pages.len() > limits.pages
            || corners > limits.corners
        {
            return false;
        }
        self.corners = corners;
        self.pages.extend(pages);
        for key in new {
            self.at.insert(key, self.tiles.len() as u32);
            self.tiles.push(key);
        }
        let to: Vec<u32> = prepared.keys.iter().map(|k| self.at[k]).collect();
        self.bricks
            .extend(prepared.bricks.iter().map(|brick| Brick {
                slots: brick.slots.map(|s| to[s as usize]),
                ..*brick
            }));
        true
    }

    fn submit(
        &self,
        gpu: &mut Pass,
        slot: usize,
        maker: &HeightMaker<'_>,
        tiles: &Tiles,
        threads: usize,
    ) -> Result<(), String> {
        let columns: Vec<i32> = (self.tiles.iter())
            .flat_map(|k| tiles.of[k].columns.iter().copied())
            .collect();
        let pages: Vec<u32> = self.pages.iter().copied().collect();
        let batch = Batch {
            bricks: &self.bricks,
            tiles: &self.tiles,
            pages: &pages,
            columns: &columns,
        };
        gpu.submit(slot, maker, &batch, threads)
    }
}

/// The region whose bricks start at `first` of a finished batch, or `None` where the GPU lacked
/// something for one of them.
fn decode(done: &Done, first: usize, region: Region) -> Option<RegionFill> {
    let count = (region.bricks as usize).pow(3);
    let mut out = RegionFill::empty(region);
    out.decode(done, first, count).then_some(out)
}

/// Makes one brick of `fill` on the CPU too, a mixed one if there is one: an error if it differs.
fn spot_check(planet: &Planet, fill: &RegionFill, is_edged: bool, nth: u64) -> Result<(), String> {
    let count = fill.len();
    let from = (nth as usize * 97 + 11) % count;
    let brick = (0..count)
        .map(|k| (from + k) % count)
        // The shell of an edged region holds no bricks to compare.
        .filter(|&k| !is_edged || shell(fill.region.bricks, k) == 0)
        .find(|&k| matches!(fill.class(k), Class::Mixed(_)))
        .unwrap_or(if is_edged {
            // The first brick inside the shell.
            let side = fill.region.bricks as usize;
            1 + side * (1 + side)
        } else {
            from
        });
    let coord = fill
        .region
        .coords()
        .nth(brick)
        .expect("a brick of the region");
    let place = Place::new(planet.sea_radius(), fill.region.level, coord);
    let want = planet.fill_at_place(&place);
    if fill.filled(brick) == want {
        Ok(())
    } else {
        Err(format!(
            "the GPU made other bytes at level {} {coord:?}",
            fill.region.level
        ))
    }
}

/// What the GPU is given.
#[derive(Debug, Clone, Copy)]
struct Memory {
    budget: u64,
    /// Upload wrong Biome rows, for the test that the self-check sees it.
    #[cfg(test)]
    broken: bool,
    /// Set up slowly, as behind a driver that hangs.
    #[cfg(test)]
    slow: bool,
}

/// Why the CPU serves after [`FillService::give_up`].
const GIVEN_UP: &str = "given up";

/// The GPU's side once it has passed the self-check, or why the CPU serves.
type Setup = Result<(Pass, Limits), String>;

/// What the service has done so far.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    pub gpu_regions: u64,
    pub cpu_regions: u64,
    /// GPU batches.
    pub batches: u64,
    /// The bricks sent to the GPU, together and in the largest batch.
    pub bricks: u64,
    pub most_bricks: usize,
    /// What they took on the GPU, together and the longest, in ms.
    pub gpu_ms: f64,
    pub worst_gpu_ms: f64,
    /// From each batch's submit to having its bricks back, summed over batches, in ms.
    pub readback_ms: f64,
    /// The most batches that were in flight at once.
    pub most_in_flight: usize,
    pub limits: Option<Limits>,
    /// GPU bytes of the service's buffers, the height pass's pages among them.
    pub gpu_bytes: u64,
    pub spot_checks: u64,
    /// Why the GPU makes no regions, if it does not.
    pub fallback: Option<String>,
}

/// Sizes the batches from what the ones before them took.
struct Pacer {
    /// GPU ms a brick, its tiles' heights with it. A guess until the first batch.
    brick_ms: f64,
    /// The bricks of the largest batch measured.
    largest: usize,
}

impl Pacer {
    fn new() -> Pacer {
        Pacer {
            brick_ms: 0.004,
            largest: 0,
        }
    }

    /// Bricks of the next batch: what fits `share_ms`, and at most twice the largest batch so
    /// far.
    fn bricks(&self, share_ms: f64) -> usize {
        ((share_ms / self.brick_ms) as usize).min(self.largest * 2)
    }

    /// Learns from a batch. A dearer brick counts at once and a cheaper one slowly, so that a
    /// batch rarely takes more than its share.
    fn ran(&mut self, bricks: usize, gpu_ms: f64) {
        let brick_ms = (gpu_ms / bricks as f64).max(1e-6);
        self.brick_ms = if brick_ms > self.brick_ms || self.largest == 0 {
            brick_ms
        } else {
            0.75 * self.brick_ms + 0.25 * brick_ms
        };
        self.largest = self.largest.max(bricks);
    }
}

enum Message {
    Ask(Vec<Region>, bool, Sender<RegionFill>, Weak<()>),
    /// The budget has had a frame.
    Frame,
    /// Takes its GPU time from this budget from now on.
    Join(Share),
    Gpu(Box<Setup>),
    Settled(Sender<()>),
    /// A GPU whose setup has not ended is not waited for.
    GiveUp,
    /// Panic at the next region.
    #[cfg(test)]
    Break,
    /// The worker waits until the other end is dropped, so that a test can queue messages that
    /// it then takes in one go.
    #[cfg(test)]
    Hold(Receiver<()>),
    Stop,
}

/// What [`Asked::poll`] found.
#[derive(Debug)]
pub enum Next {
    Ready(RegionFill),
    /// The next region is still being made.
    NotYet,
    /// Every region of the ask has been handed out.
    Done,
    /// The service is gone, or could not make a region of the ask: the regions still to come
    /// never will.
    Gone,
}

/// The regions of one ask, as they come: in the order they are made. Dropping it cancels the
/// regions that are not yet in a batch.
pub struct Asked {
    /// What the service looks at to see that the ask is still wanted.
    _wanted: Arc<()>,
    fills: Receiver<RegionFill>,
    left: usize,
}

impl Asked {
    /// Regions of the ask still to come.
    pub fn left(&self) -> usize {
        self.left
    }

    /// The next region if one is here, without waiting.
    pub fn poll(&mut self) -> Next {
        if self.left == 0 {
            return Next::Done;
        }
        match self.fills.try_recv() {
            Ok(fill) => {
                self.left -= 1;
                Next::Ready(fill)
            }
            Err(TryRecvError::Empty) => Next::NotYet,
            Err(TryRecvError::Disconnected) => Next::Gone,
        }
    }
}

/// Waits for each region. It ends early only if the service is gone.
impl Iterator for Asked {
    type Item = RegionFill;

    fn next(&mut self) -> Option<RegionFill> {
        if self.left == 0 {
            return None;
        }
        let fill = self.fills.recv().ok()?;
        self.left -= 1;
        Some(fill)
    }
}

/// A region the service cannot make: its side is not 1 to [`MOST_SIDE`], or the Planet has no
/// heights for one of its bricks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoRegion(pub Region);

impl std::fmt::Display for NoRegion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no such region, or no heights for it: {:?}", self.0)
    }
}

impl std::error::Error for NoRegion {}

/// Fills regions of plain ground, on the GPU when it can and else on the CPU.
#[derive(Debug)]
pub struct FillService {
    messages: Sender<Message>,
    sea: f64,
    radius: i32,
    stats: Arc<Mutex<Stats>>,
    share: Share,
    worker: Option<JoinHandle<()>>,
}

impl FillService {
    /// The service for `planet` on `device`, on the machine of `profile`
    /// (`machine::profile()`), with the regions made on `side`. It returns at once, and serves
    /// from the CPU until the GPU is set up.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        planet: Arc<Planet>,
        profile: &machine::Profile,
        side: Side,
    ) -> FillService {
        let memory = match side {
            Side::Cpu => Err("the CPU was asked for".to_string()),
            Side::Auto if profile.is_low_end() => Err("a low-end machine".to_string()),
            Side::Auto | Side::Gpu => Ok(Memory {
                budget: memory_budget(profile),
                #[cfg(test)]
                broken: false,
                #[cfg(test)]
                slow: false,
            }),
        };
        Self::start(device, queue, planet, columns_kept(profile), memory)
    }

    fn start(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        planet: Arc<Planet>,
        kept: usize,
        memory: Result<Memory, String>,
    ) -> FillService {
        let (messages, inbox) = mpsc::channel();
        let stats = Arc::new(Mutex::new(Stats::default()));
        let (sea, radius) = (planet.sea_radius(), planet.map().radius());
        let (device, queue, shared) = (device.clone(), queue.clone(), stats.clone());
        let own = messages.clone();
        let share = Share::default();
        let budget = share.clone();
        let worker = std::thread::Builder::new()
            .name("brick fill".to_string())
            .spawn(move || {
                let maker = HeightMaker::new(planet.map());
                let mut worker = Worker::new(&planet, &maker, kept, shared);
                worker.share = budget;
                match memory {
                    Ok(memory) => {
                        let planet = planet.clone();
                        // Never joined: quitting during the setup does not wait for the driver.
                        std::thread::Builder::new()
                            .name("brick fill setup".to_string())
                            .spawn(move || {
                                let made = caught(|| {
                                    let maker = HeightMaker::new(planet.map());
                                    set_up(&device, &queue, &planet, &maker, memory)
                                });
                                // The service may be gone by now.
                                let _ = own.send(Message::Gpu(Box::new(made)));
                            })
                            .expect("a thread to set up the brick fill");
                    }
                    Err(why) => worker.settle(Err(why)),
                }
                // After a panic the CPU serves what is still waiting, and what comes later.
                while let Err(panic) = catch_unwind(AssertUnwindSafe(|| worker.run(&inbox))) {
                    worker.after_panic(format!("the brick fill panicked: {}", said(&*panic)));
                }
            })
            .expect("a thread for the brick fill");
        FillService {
            messages,
            sea,
            radius,
            stats,
            share,
            worker: Some(worker),
        }
    }

    /// Waits until it is settled which side makes the regions from here on;
    /// [`Stats::fallback`] then says why if it is the CPU.
    pub fn wait_until_settled(&self) {
        let (sender, settled) = mpsc::channel();
        let _ = self.messages.send(Message::Settled(sender));
        // An error is a worker that is gone, which has settled it too.
        let _ = settled.recv();
    }

    /// Gives up a GPU whose setup has not ended, from any thread: the CPU serves from here, and
    /// [`FillService::wait_until_settled`] returns. It changes nothing once that is settled.
    pub fn give_up(&self) {
        let _ = self.messages.send(Message::GiveUp);
    }

    /// Asks for `regions`, from any thread. None is made if one of them cannot be.
    pub fn ask(&self, regions: &[Region]) -> Result<Asked, NoRegion> {
        self.send(regions, false)
    }

    /// [`FillService::ask`] for regions whose outer layer of bricks is a shell that is only
    /// classed (#562 trial): see [`cpu_fill_edged`] for what comes back.
    pub fn ask_edged(&self, regions: &[Region]) -> Result<Asked, NoRegion> {
        self.send(regions, true)
    }

    fn send(&self, regions: &[Region], edged: bool) -> Result<Asked, NoRegion> {
        for &region in regions {
            if !(1..=MOST_SIDE).contains(&region.bricks) || region.level >= 20 {
                return Err(NoRegion(region));
            }
            // Every brick: by a cube edge one inside the region can reach farther off its face
            // than the corner ones.
            let held = places(self.sea, region, 1)
                .iter()
                .all(|place| place.tiles().iter().all(|&k| holds(self.radius, k)));
            if !held {
                return Err(NoRegion(region));
            }
        }
        let (sender, fills) = mpsc::channel();
        // The worker is only gone if it panicked; the ask then says so.
        let wanted = Arc::new(());
        let _ = self.messages.send(Message::Ask(
            regions.to_vec(),
            edged,
            sender,
            Arc::downgrade(&wanted),
        ));
        Ok(Asked {
            _wanted: wanted,
            fills,
            left: regions.len(),
        })
    }

    /// Tells the service a frame has passed: `frame_ms` is how long it took, and `loading` says
    /// a loading screen is up, where the GPU is not limited. [`FillService::frame_with_gpu`]
    /// where the frame's GPU time is known.
    pub fn frame(&self, frame_ms: f64, loading: bool) {
        self.frame_with_gpu(frame_ms, None, loading);
    }

    /// [`FillService::frame`] with `gpu_ms`, what the frame's own passes took of the GPU of
    /// late, which says how much of it is free ([`Share`]).
    pub fn frame_with_gpu(&self, frame_ms: f64, gpu_ms: Option<f64>, loading: bool) {
        self.share.frame(frame_ms, gpu_ms, loading);
        let _ = self.messages.send(Message::Frame);
    }

    /// [`Share::wind_down`] for the budget this service takes its GPU time from.
    pub fn wind_down(&self) -> bool {
        self.share.wind_down()
    }

    /// Takes the service's GPU time from `share` from now on, with whatever else does.
    pub fn join(&mut self, share: &Share) {
        self.share = share.clone();
        let _ = self.messages.send(Message::Join(share.clone()));
    }

    pub fn stats(&self) -> Stats {
        lock(&self.stats).clone()
    }
}

impl Drop for FillService {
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
        .unwrap_or_else(|panic| Err(format!("the GPU code panicked: {}", said(&*panic))))
}

/// What a caught panic said.
fn said(panic: &(dyn std::any::Any + Send)) -> &str {
    (panic.downcast_ref::<&str>().copied())
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no reason given")
}

/// The pass with its memory on `device`, if it makes the CPU's bytes.
fn set_up(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    planet: &Planet,
    maker: &HeightMaker<'_>,
    memory: Memory,
) -> Setup {
    let pages = 6 * u64::from(maker.pages_along() * maker.pages_along());
    let ice_bytes = 4 * maker.glaciers().words.len() as u64;
    let limits = Limits::within(memory.budget, pages, ice_bytes, &device.limits())
        .ok_or_else(|| format!("{} MiB of GPU memory are too few", memory.budget >> 20))?;
    #[allow(unused_mut)]
    let mut rows = fill::rows();
    #[cfg(test)]
    if memory.slow {
        std::thread::sleep(Duration::from_secs(30));
    }
    #[cfg(test)]
    if memory.broken {
        // Every Biome's bedrock and first layer: any ground shows one of the layers.
        for row in rows.chunks_mut(fill::ROW_WORDS) {
            row[3] ^= 1;
            row[14] ^= 1;
        }
    }
    let mut pass = Pass::new(
        device,
        queue,
        maker,
        &rows,
        &planet.fill_beds(),
        limits.pages,
        limits.in_flight,
        limits.bricks,
    )?;
    self_check(&mut pass, planet, maker, limits)?;
    Ok((pass, limits))
}

/// Makes a few small regions both ways ([`checks::regions`]): an error if any byte differs.
fn self_check(
    gpu: &mut Pass,
    planet: &Planet,
    maker: &HeightMaker<'_>,
    limits: Limits,
) -> Result<(), String> {
    let threads = machine::bulk_threads();
    let mut tiles = Tiles::new(64);
    let mut checked = 0;
    for region in checks::regions(planet, maker, threads) {
        let prepared = Prepared::new(planet.sea_radius(), region, false, threads);
        tiles.hold(planet, maker, &prepared.keys, threads);
        let mut build = Build::default();
        // A batch the pool cannot hold is one the CPU makes anyway.
        if !build.add(&prepared, &tiles, limits) {
            continue;
        }
        build.submit(gpu, 0, maker, &tiles, threads)?;
        let done = loop {
            if let Some(done) = gpu.poll(GIVE_UP)?.pop() {
                break done;
            }
            std::thread::sleep(NAP);
        };
        if let Some(got) = decode(&done, 0, region) {
            if got != cpu_fill(planet, region, threads) {
                return Err(format!(
                    "self-check: the GPU makes other bytes at {region:?}"
                ));
            }
            checked += 1;
        }
    }
    if checked == 0 {
        return Err("self-check: the GPU made no region".to_string());
    }
    Ok(())
}

/// A region asked for, and where it goes.
struct Job {
    region: Region,
    edged: bool,
    to: Sender<RegionFill>,
    /// Dead once the ask is dropped.
    wanted: Weak<()>,
}

/// What is in a batch.
enum Load {
    /// Whole regions, in the order of their bricks.
    Whole(Vec<Job>),
    /// The next bricks of the region that is sent in parts.
    Part,
}

/// A batch in flight, and its place in the budget.
struct Flying {
    load: Load,
    /// Until the batch is back.
    claim: Option<Claim>,
}

/// A region that takes more than what is left of a frame's share, sent a part at a time.
struct Split {
    job: Job,
    prepared: Prepared,
    /// What has come back.
    fill: RegionFill,
    /// Whether a part is in flight: no more than one is.
    flying: bool,
}

struct Worker<'m> {
    planet: &'m Planet,
    maker: &'m HeightMaker<'m>,
    gpu: Option<Pass>,
    limits: Option<Limits>,
    pacer: Pacer,
    waiting: VecDeque<Job>,
    /// The first waiting jobs' bricks, placed: in their order, from the front.
    ready: VecDeque<Prepared>,
    /// The batch in each slot.
    flying: Vec<Option<Flying>>,
    split: Option<Split>,
    tiles: Tiles,
    /// The GPU time the batches may take.
    share: Share,
    settled: bool,
    until_settled: Vec<Sender<()>>,
    /// Regions the GPU has made, which says which are made by the CPU too.
    made: u64,
    stats: Arc<Mutex<Stats>>,
    /// A test asked for a panic at the next region.
    #[cfg(test)]
    breaks: std::cell::Cell<bool>,
}

impl<'m> Worker<'m> {
    fn new(
        planet: &'m Planet,
        maker: &'m HeightMaker<'m>,
        kept: usize,
        stats: Arc<Mutex<Stats>>,
    ) -> Worker<'m> {
        Worker {
            planet,
            maker,
            gpu: None,
            limits: None,
            pacer: Pacer::new(),
            waiting: VecDeque::new(),
            ready: VecDeque::new(),
            flying: Vec::new(),
            tiles: Tiles::new(kept),
            share: Share::default(),
            split: None,
            settled: false,
            until_settled: Vec::new(),
            made: 0,
            stats,
            #[cfg(test)]
            breaks: Default::default(),
        }
    }

    /// The setup has ended: the GPU serves, or the CPU for good.
    fn settle(&mut self, setup: Setup) {
        // A GPU whose setup ends after the worker has given it up stays given up.
        if self.settled {
            return;
        }
        match setup {
            Ok((pass, limits)) => {
                lock(&self.stats).limits = Some(limits);
                self.flying = (0..limits.in_flight).map(|_| None).collect();
                self.gpu = Some(pass);
                self.limits = Some(limits);
            }
            Err(why) => self.on_the_cpu_from_here(why),
        }
        self.settled = true;
        self.until_settled.clear();
    }

    /// Gives the GPU up and frees its memory. What was in flight waits again.
    fn on_the_cpu_from_here(&mut self, why: String) {
        // A side asked for, or chosen for the machine, is nothing wrong.
        if ![GIVEN_UP, "the CPU was asked for", "a low-end machine"].contains(&why.as_str()) {
            eprintln!("warning: plain ground is filled on the CPU: {why}");
        }
        self.gpu = None;
        self.ready.clear();
        // The oldest last, so that it is first again.
        for flying in self.flying.drain(..).rev().flatten() {
            if let Load::Whole(jobs) = flying.load {
                for job in jobs.into_iter().rev() {
                    self.waiting.push_front(job);
                }
            }
        }
        if let Some(split) = self.split.take() {
            self.waiting.push_front(split.job);
        }
        let mut stats = lock(&self.stats);
        stats.limits = None;
        stats.gpu_bytes = 0;
        stats.fallback = Some(why);
    }

    /// Falls back after a panic of [`Worker::run`]. A region the CPU was making is lost, and its
    /// ask ends in [`Next::Gone`]; every other one waits for the CPU.
    fn after_panic(&mut self, why: String) {
        // Its tiles may be half taken in.
        self.tiles = Tiles::new(self.tiles.kept);
        self.on_the_cpu_from_here(why);
        self.settled = true;
        self.until_settled.clear();
    }

    /// Takes in one message; `false` to stop.
    fn take(&mut self, message: Message) -> bool {
        match message {
            Message::Ask(regions, edged, to, wanted) => {
                self.waiting.extend(regions.into_iter().map(|region| Job {
                    region,
                    edged,
                    to: to.clone(),
                    wanted: wanted.clone(),
                }));
            }
            Message::Frame => {}
            Message::Join(share) => self.share = share,
            Message::Gpu(setup) => self.settle(*setup),
            Message::GiveUp => self.settle(Err(GIVEN_UP.to_string())),
            Message::Settled(to) => {
                if !self.settled {
                    self.until_settled.push(to);
                }
            }
            #[cfg(test)]
            Message::Break => self.breaks.set(true),
            #[cfg(test)]
            Message::Hold(released) => {
                let _ = released.recv();
            }
            Message::Stop => return false,
        }
        true
    }

    /// Whether there is something that a batch could take.
    fn has_work(&self) -> bool {
        match &self.split {
            // What waits behind it may go while its part is out.
            Some(split) => !split.flying || !self.waiting.is_empty(),
            None => !self.waiting.is_empty(),
        }
    }

    /// Whether the GPU may have another batch now, and what of the budget it may take.
    fn may_submit(&self) -> Option<Allowance> {
        let gpu = self.gpu.as_ref()?;
        // Few before the first batch says what one takes.
        let too_many = self.pacer.largest == 0 && gpu.in_flight() >= FIRST_IN_FLIGHT;
        if !self.has_work() || gpu.free().is_none() || too_many {
            return None;
        }
        let allow = self.share.allow(gpu.in_flight() == 0)?;
        if allow.loading {
            return Some(allow);
        }
        let fits = self.pacer.bricks(allow.ms);
        if self.split.as_ref().is_some_and(|split| split.flying) {
            // While a part is out, only a region that the share holds, even a whole one.
            let fits = fits.min(self.limits?.bricks);
            return (fits >= self.waiting_bricks()).then_some(allow);
        }
        if allow.whole {
            return Some(allow);
        }
        let next = match &self.split {
            Some(split) => split.prepared.bricks.len() - split.fill.len(),
            None => self.waiting_bricks(),
        };
        // A region in one, or a part of it.
        (fits >= next || fits >= LEAST_PART).then_some(allow)
    }

    fn waiting_bricks(&self) -> usize {
        (self.waiting.front()).map_or(0, |job| (job.region.bricks as usize).pow(3))
    }

    /// Forgets the waiting regions of asks that have been dropped.
    fn drop_cancelled(&mut self) {
        self.split
            .take_if(|s| !s.flying && s.job.wanted.strong_count() == 0);
        if self.waiting.iter().all(|job| job.wanted.strong_count() > 0) {
            return;
        }
        // `ready` goes with the front of `waiting`, one for one.
        let mut ready = std::mem::take(&mut self.ready).into_iter();
        for job in std::mem::take(&mut self.waiting) {
            let prepared = ready.next();
            if job.wanted.strong_count() > 0 {
                self.ready.extend(prepared);
                self.waiting.push_back(job);
            }
        }
    }

    /// Makes what is asked for until told to stop.
    fn run(&mut self, inbox: &Receiver<Message>) {
        loop {
            let in_flight = self.gpu.as_ref().map_or(0, Pass::in_flight);
            let work = match self.gpu {
                Some(_) => self.may_submit().is_some(),
                None => !self.waiting.is_empty(),
            };
            let first = if work {
                match inbox.try_recv() {
                    Ok(message) => Ok(Some(message)),
                    Err(TryRecvError::Empty) => Ok(None),
                    Err(TryRecvError::Disconnected) => Err(()),
                }
            } else if in_flight > 0 {
                // Batches in flight are looked for. A sleep, not a timed receive: on Windows
                // the receive's timer can be many ms late, and the GPU then stands idle.
                std::thread::sleep(NAP);
                match inbox.try_recv() {
                    Ok(message) => Ok(Some(message)),
                    Err(TryRecvError::Empty) => Ok(None),
                    Err(TryRecvError::Disconnected) => Err(()),
                }
            } else if self.gpu.is_some() && self.has_work() {
                // Until the next frame, or until frames have stopped. Not for long: the budget
                // may be another's, whose frames wake only it.
                match inbox.recv_timeout(NAP_FOR_BUDGET.min(NO_FRAME)) {
                    Ok(message) => Ok(Some(message)),
                    Err(RecvTimeoutError::Timeout) => Ok(None),
                    Err(RecvTimeoutError::Disconnected) => Err(()),
                }
            } else {
                inbox.recv().map(Some).map_err(|_| ())
            };
            let Ok(first) = first else {
                return;
            };
            if let Some(first) = first {
                if !self.take(first) {
                    return;
                }
                while let Ok(next) = inbox.try_recv() {
                    if !self.take(next) {
                        return;
                    }
                }
            }
            self.drop_cancelled();
            if self.gpu.is_some() {
                self.finish_batches();
                if let Some(allow) = self.may_submit() {
                    self.gpu_batch(allow);
                }
            } else if let Some(job) = self.waiting.pop_front() {
                self.on_cpu(job);
            }
        }
    }

    #[cfg(test)]
    fn break_if_asked(&self) {
        assert!(!self.breaks.replace(false), "a test's panic");
    }

    fn on_cpu(&self, job: Job) {
        #[cfg(test)]
        self.break_if_asked();
        let threads = machine::bulk_threads();
        let mut fill = cpu_fill(self.planet, job.region, threads);
        if job.edged {
            fill = edged(fill);
        }
        lock(&self.stats).cpu_regions += 1;
        // Whoever asked may no longer be waiting.
        let _ = job.to.send(fill);
    }

    /// Places the bricks of the waiting regions that a batch of `want` bricks takes: a region a
    /// thread, or the threads within it if it is the only one. It stops before a region that no
    /// batch can hold.
    fn prepare(&mut self, want: usize, limits: Limits, threads: usize) {
        let mut bricks = 0;
        let mut regions = Vec::new();
        for (n, job) in self.waiting.iter().enumerate() {
            let count = (job.region.bricks as usize).pow(3);
            bricks += count;
            if (n > 0 && bricks > want) || job.region.level >= GPU_LEVELS || count > limits.bricks {
                break;
            }
            if n >= self.ready.len() {
                regions.push((job.region, job.edged));
            }
        }
        let sea = self.planet.sea_radius();
        match regions[..] {
            [] => {}
            [(region, edged)] => self
                .ready
                .push_back(Prepared::new(sea, region, edged, threads)),
            _ => self.ready.extend(machine::par_map(
                &regions,
                1,
                threads,
                |&(region, edged)| Prepared::new(sea, region, edged, 1),
            )),
        };
    }

    /// One batch: the next part of the region in parts, or else the waiting regions, oldest
    /// first, as many as the batch's time holds and at least one. In play a region that takes
    /// more than that is sent in parts; a region that no batch can hold goes to the CPU.
    fn gpu_batch(&mut self, allow: Allowance) {
        #[cfg(test)]
        self.break_if_asked();
        let (Some(limits), Some(slot)) = (self.limits, self.gpu.as_ref().and_then(Pass::free))
        else {
            return;
        };
        // The loading screen may have gone, or be going, since it was allowed.
        let Some(mut claim) = self.share.claim(allow) else {
            return;
        };
        let threads = machine::bulk_threads();
        let want = self.pacer.bricks(allow.ms).min(limits.bricks);
        let mut build = Build::default();
        // The batch's whole regions stay at the front of `waiting`, and the region in parts in
        // `split`, until it is submitted: a panic loses neither.
        let mut jobs = 0;
        let mut alone = None;
        let in_parts = self.split.as_ref().is_some_and(|split| !split.flying);
        if !in_parts {
            self.prepare(want, limits, threads);
            // Start on parts: in play, one region alone that takes more than what is left.
            let next = self.waiting_bricks();
            if !allow.loading
                && self.split.is_none()
                && next > want.max(LEAST_PART)
                && let Some(prepared) = self.ready.pop_front()
                && let Some(job) = self.waiting.pop_front()
            {
                self.split = Some(Split {
                    fill: RegionFill::empty(job.region),
                    job,
                    prepared,
                    flying: false,
                });
            }
        }
        let part = self.split.as_ref().is_some_and(|split| !split.flying);
        if let Some(split) = self.split.as_ref().filter(|_| part) {
            let from = split.fill.len();
            let left = split.prepared.bricks.len() - from;
            // All that is left behind a loading screen.
            let count = if allow.loading {
                left
            } else {
                want.max(LEAST_PART).min(left)
            };
            let prepared = split.prepared.part(from, count);
            self.tiles
                .hold(self.planet, self.maker, &prepared.keys, threads);
            if !build.add(&prepared, &self.tiles, limits) {
                alone = self.split.take().map(|split| split.job);
            }
        } else {
            // Behind a part that is out, in play, not even the first region goes over.
            let behind_part =
                !allow.loading && self.split.as_ref().is_some_and(|split| split.flying);
            build.bricks.reserve(want);
            while let Some(job) = self.waiting.get(jobs) {
                let count = (job.region.bricks as usize).pow(3);
                // Else the first region goes in whatever its size.
                if (behind_part || jobs > 0) && build.bricks.len() + count > want {
                    break;
                }
                let Some(prepared) = self.ready.front() else {
                    // One that no batch can hold.
                    if jobs == 0 {
                        alone = self.waiting.pop_front();
                    }
                    break;
                };
                self.tiles
                    .hold(self.planet, self.maker, &prepared.keys, threads);
                if !build.add(prepared, &self.tiles, limits) {
                    if jobs == 0 {
                        self.ready.pop_front();
                        alone = self.waiting.pop_front();
                    }
                    break;
                }
                self.ready.pop_front();
                jobs += 1;
            }
        }
        if !build.bricks.is_empty() {
            let Some(gpu) = &mut self.gpu else {
                return;
            };
            let (maker, tiles) = (self.maker, &self.tiles);
            let estimated_ms = build.bricks.len() as f64 * self.pacer.brick_ms;
            let submitted = caught(|| build.submit(gpu, slot, maker, tiles, threads));
            let in_flight = gpu.in_flight();
            let bytes = gpu.bytes() + gpu.heights().bytes();
            let load = match self.split.as_mut().filter(|_| part) {
                Some(split) => {
                    split.flying = true;
                    Load::Part
                }
                None => Load::Whole(self.waiting.drain(..jobs).collect()),
            };
            if submitted.is_ok() {
                claim.send(estimated_ms);
            }
            // Recorded either way, so that nothing is lost.
            let claim = Some(claim);
            self.flying[slot] = Some(Flying { load, claim });
            match submitted {
                Ok(()) => {
                    let mut stats = lock(&self.stats);
                    stats.batches += 1;
                    stats.bricks += build.bricks.len() as u64;
                    stats.most_bricks = stats.most_bricks.max(build.bricks.len());
                    stats.most_in_flight = stats.most_in_flight.max(in_flight);
                    stats.gpu_bytes = bytes;
                }
                Err(why) => self.on_the_cpu_from_here(why),
            }
        }
        self.tiles.trim();
        if let Some(job) = alone {
            self.on_cpu(job);
        }
    }

    /// Hands out the regions of the batches that have come back.
    fn finish_batches(&mut self) {
        let Some(gpu) = &mut self.gpu else {
            return;
        };
        let done = match caught(|| gpu.poll(GIVE_UP)) {
            Ok(done) => done,
            Err(why) => return self.on_the_cpu_from_here(why),
        };
        for done in done {
            if self.flying.is_empty() {
                // The GPU was given up at an earlier batch, and these wait for the CPU.
                return;
            }
            // The jobs stay in `flying`, or in `split`, until their bricks are read and checked.
            let Some(flying) = &mut self.flying[done.slot] else {
                continue;
            };
            self.pacer.ran(done.classes.len(), done.gpu_ms);
            if let Some(claim) = flying.claim.take() {
                claim.ran(done.gpu_ms);
            }
            {
                let mut stats = lock(&self.stats);
                stats.readback_ms += done.readback_ms;
                stats.gpu_ms += done.gpu_ms;
                stats.worst_gpu_ms = stats.worst_gpu_ms.max(done.gpu_ms);
            }
            // The fills of the batch's regions, and which of them are shelled.
            let (fills, shelled): (Vec<Option<RegionFill>>, Vec<bool>) = match &flying.load {
                Load::Whole(jobs) => {
                    let mut first = 0;
                    let parts: Vec<(usize, Region)> = jobs
                        .iter()
                        .map(|job| {
                            let part = (first, job.region);
                            first += (job.region.bricks as usize).pow(3);
                            part
                        })
                        .collect();
                    let threads = machine::bulk_threads();
                    let fills = machine::par_map(&parts, 4, threads, |&(first, region)| {
                        decode(&done, first, region)
                    });
                    (fills, jobs.iter().map(|job| job.edged).collect())
                }
                Load::Part => {
                    let Some(split) = &mut self.split else {
                        self.flying[done.slot] = None;
                        continue;
                    };
                    split.flying = false;
                    let read = split.fill.decode(&done, 0, done.classes.len());
                    if !read || split.fill.len() < split.prepared.bricks.len() {
                        self.flying[done.slot] = None;
                        // One that cannot be read is all the CPU's.
                        if !read && let Some(split) = self.split.take() {
                            self.on_cpu(split.job);
                        }
                        continue;
                    }
                    let empty = RegionFill::empty(split.job.region);
                    let whole = std::mem::replace(&mut split.fill, empty);
                    (vec![Some(whole)], vec![split.job.edged])
                }
            };
            // No region of a batch is handed out before its checks.
            let mut checks = 0;
            for ((n, fill), is_edged) in (self.made..).zip(&fills).zip(shelled) {
                if let Some(fill) = fill
                    && n.is_multiple_of(SPOT_CHECK)
                {
                    let checked = spot_check(self.planet, fill, is_edged, n);
                    if let Err(why) = checked {
                        self.on_the_cpu_from_here(why);
                        return;
                    }
                    checks += 1;
                }
            }
            self.made += fills.len() as u64;
            {
                let mut stats = lock(&self.stats);
                stats.spot_checks += checks;
                stats.gpu_regions += fills.iter().flatten().count() as u64;
            }
            let jobs: Vec<Job> = match self.flying[done.slot].take().map(|flying| flying.load) {
                Some(Load::Whole(jobs)) => jobs,
                Some(Load::Part) => self
                    .split
                    .take()
                    .map(|split| split.job)
                    .into_iter()
                    .collect(),
                None => continue,
            };
            for (job, fill) in jobs.into_iter().zip(fills) {
                match fill {
                    // Whoever asked may no longer be waiting.
                    Some(fill) => {
                        let _ = job.to.send(fill);
                    }
                    None => self.on_cpu(job),
                }
            }
        }
    }
}
