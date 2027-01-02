//! The ring loader (#86): generates the Planet's bricks on worker threads, as the LOD bands ask
//! for them, so that the frame thread never generates one.
//!
//! The scene draws a brick whole, a coarser frame, until its children (the eight bricks of the
//! level below that it covers) are resident (see [`brick_store::BrickStore::stream_from`]), and
//! says which it is waiting for: [`render::Scene::take_wanted`]. Those are
//! [`Loader::request`]ed, nearest the camera first. The workers read the Planet's generator
//! ([`BrickSource`]) for each one's children and send them back, and the frame thread takes in a
//! bounded number per frame ([`Loader::receive`]) and tells the scene, which splits the brick.
//! That brings new bricks to be wanted, a level finer: the world fills in outward and downward
//! until the resident set is complete for the bands, and then nothing is wanted and the workers
//! sleep. Whether or not the camera moves: moving only changes which are nearest, and which are
//! wanted at all.
//!
//! **Classes** (#143, ADR 0004): the scene also wants the children of bricks that the bands do not
//! split yet, the margin about the camera and, at the lowest priority, the places it is going. A job
//! is of the class of what wants it ([`render::lod::Class`]): the bricks the bands split first,
//! then the margin, then prefetch.
//!
//! **Steps in a class** (#587, #562, see [`step`]). First the near bubble (a share of the bands'
//! first levels, about 25 m at rest: the ground at the camera's feet), nearest first (#459, #544).
//! Then what is in the view cone within [`NEAR_VIEW`] (200 m), ground and trees, nearest first.
//! Then what is in the view cone and drawn more than [`COARSE_FIRST_OVER`] whole levels too coarse
//! against the bands at its distance, coarsest first (#430). Then the ground behind within
//! [`AROUND`] (50 m), the rest of the view within [`VIEW_WIDE`] (400 m) and the ground behind
//! within [`AROUND_WIDE`] (100 m), each nearest first. Then all the rest: the bricks too coarse out
//! of view, coarsest first, and all others nearest first (#544), so that the whole world is roughly
//! there before it is finished outward from the player. A steady walk or flight keeps the nearest
//! first order it had, because its drawn bricks are all about one level too coarse. A step only orders
//! the work: a brick stays drawn until its children come, so there is no hole and no fine brick
//! without its coarse cover.
//!
//! **What the player looks at first** (#544, ADR 0004). The view cone is about the way the player
//! looks ([`Loader::look`], [`out_of_view`]). It makes the middle step, and in the last step, among
//! the jobs as far too coarse, those in the cone come before those outside it. The direction only
//! orders the work: the whole circle stays wanted and resident, the ground at the camera's feet
//! comes first whatever it is, and coarse ground all round still comes before fine ground far off,
//! so turning round shows no hole. The queue is put in order again once the player has turned
//! [`VIEW_TURN`], and the middle step follows the view.
//!
//! **Coarse to fine, end to end.** The workers run only [`MAX_AHEAD`] jobs ahead of what the frame
//! thread has taken in. Past that they wait, and the jobs stay in the queue, which is in the order
//! above and put in order again as the camera moves. So a brick that is wanted newly and is near or
//! far too coarse is generated within a few frames, not after everything that was asked for before.
//! (Without the bound the workers finish far faster than a frame can take bricks in, and what is
//! finished piles up in the channel in the order it was asked for.)
//!
//! The queue is millions of jobs in a fill, so it is kept in shards ([`Queue`]) that the workers
//! put in order one each, taking jobs from the others meanwhile (#544).
//!
//! **Only what can be drawn.** A job generates the children that the source does not prove air
//! or buried ([`brick_store::children_to_generate`]); those read as they would if generated, but
//! cost nothing, which at 5 cm is most of a split's eight (#142).
//!
//! A job is dropped, not run, if the scene no longer wants it: the camera has gone from where the
//! bands would split its brick, or its brick was merged or buried ([`Loader::cancel`]). So
//! nothing is generated beyond the bands. The workers run at the lowest priority
//! ([`crate::priority`]), and there are two fewer of them than cores, for the simulation and the
//! frame thread. A worker that panics is reported on the frame thread, which panics too.
//!
//! **Stepped** (#180, #181): [`Loader::stepped`] has no workers, and [`Loader::step`] does the jobs
//! of the queue on the calling thread, by [`poll`], [`generate`] and [`complete`], which are what a
//! worker's loop is made of. So a test, or the streaming mode of `client bench`, gets the same
//! bricks in the same order every time, with nothing to wait for. The game starts workers and never
//! steps; a stepped loader is one more field, which is `None` there.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering as Atomic};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, TryLockError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use brick_store::{
    BRICK_SIZE, Brick, BrickCoord, BrickSource, BrickStore, ChildAnswers, Family, FamilyAsk,
    Region, RegionAsk, RegionMaker, TableSize, VOXELS_PER_METRE, WaterEntry, guard_water,
};
use render::lod::{Bands, Class, LEVELS, Placed, Reach, brick_distance};
use render::scene::select::Key;

use crate::intake;
use outside::Outside;

pub mod gpu_maker;
mod made;
mod outside;

/// The families of bricks of level 0 that the CPU's workers made, and the ns they took in
/// [`Family::make`] (#562's trial, to set beside the GPU's).
pub static CPU_FAMILIES: AtomicU64 = AtomicU64::new(0);
pub static CPU_MAKE_NS: AtomicU64 = AtomicU64::new(0);

pub use render::lod::GUARD_FIRST;

/// Most jobs that the workers have taken from the queue and the frame thread has not yet taken
/// in: being generated, or finished and waiting in the channel. A brick wanted newly waits for at
/// most this many to be taken in before it is taken. The frame takes in a hundred or so a frame.
pub const MAX_AHEAD: usize = 512;

/// How many jobs given up on the loader lets pile up before it takes them out of the queue.
const PRUNE_FROM: usize = 256;

/// How many jobs a shard of the queue holds at most ([`Queue`]): the piece that one worker puts in
/// order at a time, a few milliseconds of work. A fixed size, so the order in which jobs are taken
/// does not depend on the number of threads.
const SHARD: usize = 32 * 1024;

/// After the queue was put in order the next time waits this many times as long as it took the
/// workers that were at it side by side (one, for a queue of one shard), so that a camera that
/// never stops does not keep them at it back to back (#544): at most a quarter of the time. A
/// stepped loader does not wait: it orders when it is stale, so that it makes the same bricks
/// every time.
const REST_AFTER_SORT: u32 = 3;

/// `--region-jobs`: ground is asked for, made and handed over by region (#768). Without the flag
/// a loader works by region only where the GPU makes ground (`main::load_with_save`): on the
/// processor alone it is not yet at least as fast as a job for each family.
static REGION_JOBS: AtomicBool = AtomicBool::new(false);

/// Takes `--region-jobs` out of `args`, for the loaders this process makes from now on.
pub fn take_region_jobs_flag(args: &mut Vec<String>) {
    let before = args.len();
    args.retain(|arg| arg != "--region-jobs");
    if args.len() < before {
        REGION_JOBS.store(true, Atomic::Relaxed);
    }
}

/// Turns region jobs on for the loaders made from now on, for a switch that needs them.
pub(crate) fn turn_region_jobs_on() {
    REGION_JOBS.store(true, Atomic::Relaxed);
}

/// Whether a new loader works by region: the switch, or, in a test,
/// `BHAYANAK_TEST_REGION_JOBS` in the environment, to run the loading tests with it on.
fn region_jobs_by_default() -> bool {
    REGION_JOBS.load(Atomic::Relaxed)
        || (cfg!(test) && std::env::var_os("BHAYANAK_TEST_REGION_JOBS").is_some())
}

/// Regions of bricks of this level and coarser are made a family at a time: a region of the
/// coarsest levels holds one thread for 0.7 to 2.2 s (#768's trial), which a new job would wait.
const SPLIT_FROM_LEVEL: usize = 7;

/// The most jobs looked past in the queue for ones that an outside maker may have.
const MOST_PASSED_OVER: usize = 256;

/// The Guard: the whole Planet at the levels from `first` to the top of `store`'s pyramid, held
/// in it; from then on the store streams, and a brick of level `first` is split when its children
/// are resident. Returns how many bricks it holds. The bricks, and whether each is solid all the
/// way down, are worked out on all the cores; holding them is serial.
pub fn hold_guard(
    store: &mut BrickStore,
    planet: &planet_gen::planet::Planet,
    first: usize,
) -> usize {
    let top = store.level_count() - 1;
    #[cfg(test)]
    let guard = planet_gen::test_cache::guard(planet, first..=top);
    #[cfg(not(test))]
    let guard = planet.guard(first..=top);
    let held = guard.len();
    let water = guard_entries(planet, &guard);
    for (level, coord, brick, solid) in guard {
        store.hold(level, coord, brick, solid);
    }
    for (level, coord, entry) in water {
        store.hold_water(level, coord, entry);
    }
    store.stream_from(first);
    held
}

/// The water entries (#366) of the bricks of a Guard, `(level, coordinate, entry)`, worked out on all
/// the cores in pieces of a fixed size and in the order of `guard`.
fn guard_entries(
    planet: &planet_gen::planet::Planet,
    guard: &[(usize, BrickCoord, Brick, bool)],
) -> Vec<(usize, BrickCoord, WaterEntry)> {
    machine::par_map(
        guard,
        256,
        machine::threads(),
        |(level, coord, brick, _)| {
            planet
                .water_entry(*level, *coord, brick)
                .map(|entry| (*level, *coord, entry))
        },
    )
    .into_iter()
    .flatten()
    .collect()
}

/// How many of the loader's workers at most make cells of the Guard while there is other work to do
/// (#220): the rest of the Guard is made in the background, 2 of the 6 workers at eight cores, and
/// the ring's children are not made later for it. Never more than all but one of the workers
/// ([`guard_may_start`]), so that the streaming queue always has one: with 4 or 5 cores that is 1
/// of 2 or 3 workers. This is the least of it, which is a stepped loader's, so that the stepped
/// counts do not depend on the machine; with more than six workers it is a third of them
/// ([`guard_share`]), so that the Guard on a 16-thread machine is made in the background by four
/// workers and not by two (#264).
pub const GUARD_WORKERS: usize = 2;

/// How many of `workers` make cells of the Guard beside the queue's jobs: [`GUARD_WORKERS`], and a
/// third of the workers when that is more. The floor is the two that were always given, the
/// ceiling is the third that leaves the ring's children their share.
pub fn guard_share(workers: usize) -> usize {
    GUARD_WORKERS.max(workers / 3)
}

/// With a single worker (three cores or fewer) the Guard has no share while there is other work, so
/// it is given a cell after this many of the queue's families, not to wait for a fill that takes
/// minutes. What a worker took of a region's job (#768) is made first.
const GUARD_EVERY: usize = 16;

/// Whether a worker may take a cell of the Guard now, with `workers` threads, `guarding` of them on
/// cells, the queue's jobs `queue_empty` or not, and `since` families of the queue taken since the last
/// cell (#220). With other work to do the Guard has [`GUARD_WORKERS`] of the workers and at most
/// all but one, so that streaming is never left with none (a single worker has a cell in
/// [`GUARD_EVERY`] families instead). With none, it has all but one too: a job that comes in does not
/// wait behind a cell on every worker, and a single worker has the lot.
fn guard_may_start(workers: usize, guarding: usize, queue_empty: bool, since: usize) -> bool {
    let all_but_one = workers.saturating_sub(1);
    if queue_empty {
        guarding < all_but_one.max(1)
    } else {
        let share = guard_share(workers).min(all_but_one);
        guarding < share || (share == 0 && since >= GUARD_EVERY)
    }
}

/// The Guard, in part (#220): the cells `now` of the Guard (bricks of the top level of the store's
/// pyramid, see [`plan_guard`]) held in `store` and the cells `later` said to be pending
/// ([`BrickStore::defer_guard`]), and the store made to stream from `first`, so that a brick of the
/// level `first` is split when its children are resident. The bricks of the cells are worked out
/// on all the cores. Returns how many bricks it holds. [`Loader::request_guard`] asks for the
/// cells that are pending.
pub fn hold_guard_cells(
    store: &mut BrickStore,
    planet: &planet_gen::planet::Planet,
    first: usize,
    now: &[BrickCoord],
    later: &[BrickCoord],
) -> usize {
    let top = store.level_count() - 1;
    let guard = planet.guard_in(first..=top, top, now);
    let held = guard.len();
    let water = guard_entries(planet, &guard);
    for (level, coord, brick, solid) in guard {
        store.hold(level, coord, brick, solid);
    }
    for (level, coord, entry) in water {
        store.hold_water(level, coord, entry);
    }
    store.defer_guard(later.iter().copied());
    store.stream_from(first);
    held
}

/// What a coarse voxel of the Guard that is drawn may be out by, in Voxels, in judging what a
/// camera could see of it: one voxel of the Guard's finest level, 8 192 Voxels (410 m). Such a
/// voxel can stand about that far over the Planet's highest radius, and the sea's sphere, which
/// hides what is behind it, about that far under its radius.
pub const GUARD_MARGIN: f64 = (1u64 << GUARD_FIRST) as f64;

/// The Guard's cells that lie in what a camera within `reach` Voxels of `spawn` could see, and the
/// others: the cells of `planet` (bricks of the top level of a pyramid of `levels` levels, see
/// [`planet_gen::planet::Planet::guard_cells`]) split by [`render::lod::Horizon::could_see`], seen
/// at the Planet's highest radius with `margin` Voxels to spare (a coarse voxel that is drawn can
/// stand that far over it, or under the sea's sphere: [`GUARD_MARGIN`]), each in the order of the
/// distance from `spawn` to its box. The first part is what the window waits for (#220), the
/// second is made in the background.
pub fn plan_guard(
    planet: &planet_gen::planet::Planet,
    levels: usize,
    spawn: [f64; 3],
    reach: f64,
    margin: f64,
) -> (Vec<BrickCoord>, Vec<BrickCoord>) {
    let top = levels - 1;
    let horizon = render::lod::Horizon::new(planet.sea_radius());
    let highest = f64::from(planet.max_radius());
    let mut cells = planet.guard_cells(top);
    cells.sort_by(|&a, &b| {
        brick_distance(spawn, top, a)
            .total_cmp(&brick_distance(spawn, top, b))
            .then(a.cmp(&b))
    });
    cells
        .into_iter()
        .partition(|&cell| horizon.could_see(spawn, reach, top, cell, highest, margin))
}

/// The families of one region that one job of the queue makes (#768).
#[derive(Clone)]
struct Batch {
    /// Nearest first when the job is made; a split takes the most urgent of them for where the
    /// camera is then ([`split_after`]). Never empty.
    parts: Vec<Part>,
    /// An outside maker would not make it: only the CPU takes it.
    cpu_only: bool,
    /// Split off another job of the region ([`split_after`]), which counts it.
    rest: bool,
}

/// One family of a [`Batch`]: what a job for one family has in [`Job`].
#[derive(Clone, Copy)]
struct Part {
    key: Key,
    ticket: u64,
    held: u8,
}

/// One brick's children to generate, or, with `--region-jobs`, those of the bricks of one region
/// (#768): then its order is that of the most urgent of them.
#[derive(Clone)]
struct Job {
    /// Who wants the children of `key`, when this was queued or last ordered: the bands, the
    /// margin about the camera, or only where it is going (B1: drawn first, then margin, then
    /// prefetch).
    class: Class,
    /// How far `key` was from the camera when this was queued or last ordered.
    distance: f64,
    /// Whether this job is in the near bubble ([`near`]): the ground at the camera's feet, which
    /// comes before every other job of its class by distance (#459). A share of the bands, so it
    /// follows the camera's speed and the machine's profile.
    near: bool,
    /// Whether this job is outside the near bubble and out of the view cone ([`out_of_view`]),
    /// when it was queued or last ordered: it waits behind those of its class and coarse rank that
    /// are in the cone (#544).
    outside: bool,
    /// How many whole levels coarser than the bands ask `key`'s brick is drawn at `distance`, at
    /// least 0 (#430). A whole number, so that ties fall through to [`Job::distance`].
    too_coarse: u8,
    /// Whether this is the Plant pass of `key` (#431), which runs after the ground jobs of its
    /// class that are as near or far too coarse ([`plant_waits`]). Its class, distance and `too_coarse` are its parent's,
    /// the brick whose ground pass asked for it (see [`order_key`]).
    plant: bool,
    key: Key,
    /// Which request this is: a brick can be asked for again after it was given up on.
    ticket: u64,
    /// The children that are held already, which are not generated: bit `i` for the `i`th of
    /// [`BrickCoord::children`].
    held: u8,
    /// When the scene thread asked for it, and when [`Loader::sync`] put it in the workers' queue
    /// (#251: [`Latency`]).
    asked: Instant,
    synced: Instant,
    /// The families of a region's job: then `key`, `ticket` and `held` are those of the most
    /// urgent, and are not read. None for a job for one family, and for a Plant pass.
    region: Option<Box<Batch>>,
}

impl Job {
    /// How many families it makes.
    fn families(&self) -> usize {
        self.region.as_ref().map_or(1, |batch| batch.parts.len())
    }

    fn part(&self, i: usize) -> Part {
        match &self.region {
            Some(batch) => batch.parts[i],
            None => Part {
                key: self.key,
                ticket: self.ticket,
                held: self.held,
            },
        }
    }

    fn has(&self, ticket: u64) -> bool {
        (0..self.families()).any(|i| self.part(i).ticket == ticket)
    }

    /// Takes the family of `ticket` out: false if the job has no other and is to be dropped.
    fn remove(&mut self, ticket: u64) -> bool {
        match &mut self.region {
            Some(batch) => {
                batch.parts.retain(|part| part.ticket != ticket);
                !batch.parts.is_empty()
            }
            None => false,
        }
    }

    /// Keeps the families whose tickets are `wanted`: false if none is left and the job is to be
    /// dropped.
    fn keep(&mut self, mut wanted: impl FnMut(u64) -> bool) -> bool {
        match &mut self.region {
            Some(batch) => {
                batch.parts.retain(|part| wanted(part.ticket));
                !batch.parts.is_empty()
            }
            None => wanted(self.ticket),
        }
    }

    /// Takes the family under `key` out of a region's job: its ticket, if it had it.
    fn take(&mut self, key: Key) -> Option<u64> {
        let batch = self.region.as_mut()?;
        let at = batch.parts.iter().position(|part| part.key == key)?;
        Some(batch.parts.remove(at).ticket)
    }

    fn only_the_cpu(&mut self) {
        if let Some(batch) = &mut self.region {
            batch.cpu_only = true;
        }
    }

    /// What an outside maker is asked for it.
    fn ask(&self, id: u64, shift: u32, epoch: u64, urgency: u64) -> RegionAsk {
        let (level, coord) = self.part(0).key;
        RegionAsk {
            id,
            region: Region::of_family(level, coord, shift + 1),
            epoch,
            urgency,
            families: (0..self.families())
                .map(|i| self.part(i))
                .map(|part| FamilyAsk {
                    parent: part.key.1,
                    held: part.held,
                })
                .collect(),
        }
    }

    /// Its place in the queue's order as one number, less being sooner, for an outside maker: as
    /// [`Job::cmp`] orders ground, by the class, the near bubble, the [`step`], how far too coarse
    /// ([`coarse_rank`]), the view cone and the distance.
    fn urgency_number(&self) -> u64 {
        ((Class::Drawn as u64 - self.class as u64) << 62)
            | (u64::from(!self.near) << 61)
            | (u64::from(SOONEST_STEP - step(self)) << 58)
            | (u64::from(u8::MAX - coarse_rank(self)) << 50)
            | (u64::from(self.outside) << 49)
            | (self.distance as u64).min((1 << 49) - 1)
    }
}

/// The job of a region, from the jobs for its families, at least one: ordered as the most urgent
/// of them, and made in their order unless the job is split ([`split_after`]).
fn region_job(mut jobs: Vec<Job>) -> Job {
    jobs.sort_by(|a, b| b.cmp(a));
    let parts = jobs
        .iter()
        .map(|job| Part {
            key: job.key,
            ticket: job.ticket,
            held: job.held,
        })
        .collect();
    let mut lead = jobs.swap_remove(0);
    lead.region = Some(Box::new(Batch {
        parts,
        cpu_only: false,
        rest: false,
    }));
    lead
}

impl PartialEq for Job {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Job {}

impl PartialOrd for Job {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// How many whole levels too coarse a brick outside the near bubble may be drawn and still wait
/// its turn by distance alone (#544). A brick coarser than that is far from what the bands ask,
/// and is refined first, coarsest first (#430); one within it is ordered nearest first, so that the
/// ground a few hundred metres out does not wait for the whole far ring to come within a level.
/// A count of band levels, not a distance, so it follows the speed and the machine's profile.
///
/// Four (#562), it was two. What is two to four levels too coarse far out is no longer a huge block
/// on the screen, and there is so much of it on the 4090 PC that the ground behind the player and
/// the view past 200 m waited minutes for it (`docs/research/region-jobs-slow-562.md`).
pub const COARSE_FIRST_OVER: u8 = 4;

/// How far out what the player looks at is made sharp before all else but the near bubble (#587):
/// 200 m in view. The step is nearest first, so the 100 m the user wants first still comes first.
/// It reaches 200 m (#551) because the ground just past it is at most [`COARSE_FIRST_OVER`] levels
/// too coarse, so it waited for every brick anywhere that was more than that: on the 4090 PC 100 m
/// was complete after 63 s and 200 m after 695 s. A distance of the game, not a budget of the
/// machine: a small machine takes the jobs in the same order, only later, and the order holds no
/// memory (the queue is as long either way, and the workers run [`MAX_AHEAD`] jobs ahead).
const NEAR_VIEW: f64 = 200.0 * VOXELS_PER_METRE;

/// Whether `job` is of the middle step: outside the near bubble, in the view cone and within
/// [`NEAR_VIEW`]. Without a view (a stepped loader) all the circle counts as in view, as
/// [`out_of_view`] has it.
fn seen_near(job: &Job) -> bool {
    !job.near && !job.outside && job.distance < NEAR_VIEW
}

/// How near the camera, all round, ground is made before anything farther than [`NEAR_VIEW`] or
/// ahead and coarser (#562): 50 m, the ground that fills the frame when the player turns. A brick
/// behind the camera and outside the near bubble would else wait for every brick in the view cone,
/// anywhere on the Planet: about 1,200 bricks within 50 m stood coarse all through the fill. A
/// distance of the game, as [`NEAR_VIEW`] is.
const AROUND: f64 = 50.0 * VOXELS_PER_METRE;

/// Whether `job` is of the step after [`seen_near`]: out of the view cone (so outside the near
/// bubble) and within [`AROUND`]. Without a view (a stepped loader) no job is.
fn close_behind(job: &Job) -> bool {
    job.outside && job.distance < AROUND
}

/// How far out the view is filled, nearest first, before the ground behind out to
/// [`AROUND_WIDE`] (#562): 400 m.
const VIEW_WIDE: f64 = 400.0 * VOXELS_PER_METRE;

/// How near the camera, all round, ground is made before the rest (#562): 100 m, so that nothing
/// this near behind the camera waits for the far field.
const AROUND_WIDE: f64 = 100.0 * VOXELS_PER_METRE;

/// The [`step`] of the near bubble's jobs and of the middle step ([`seen_near`]).
const SOONEST_STEP: u8 = 5;

/// The step of a class that `job` is of, a greater one sooner (#562). In the near bubble, and then
/// [`seen_near`] ([`SOONEST_STEP`]). Then, in the view cone, what is drawn more than
/// [`COARSE_FIRST_OVER`] levels too coarse, at any distance (4): it shows as huge blocks. Then what
/// is [`close_behind`] (3), the view within [`VIEW_WIDE`] (2), the ground behind within
/// [`AROUND_WIDE`] (1), and the rest (0). Without a view (a stepped loader) everything counts as in
/// view, and the steps order as the coarse rank and the distance do.
fn step(job: &Job) -> u8 {
    if job.near || seen_near(job) {
        SOONEST_STEP
    } else if !job.outside && job.too_coarse > COARSE_FIRST_OVER {
        4
    } else if close_behind(job) {
        3
    } else if !job.outside && job.distance < VIEW_WIDE {
        2
    } else {
        u8::from(job.outside && job.distance < AROUND_WIDE)
    }
}

/// The levels by which `job` is coarser than [`COARSE_FIRST_OVER`] allows: what orders it
/// coarsest first, in the view cone ([`step`] 4) and among the rest (0). The other steps are by
/// distance alone (#459, #587, #562).
fn coarse_rank(job: &Job) -> u8 {
    match step(job) {
        0 | 4 => job.too_coarse.saturating_sub(COARSE_FIRST_OVER),
        _ => 0,
    }
}

/// Whether `job` is a Plant pass that waits for all the ground of its class, bubble and coarse rank
/// (#431), and not only for the ground nearer than it. So it is in the near bubble and among the
/// bricks far too coarse, where the ground is what the view lacks. The rest, and the middle step
/// ([`seen_near`], #587: the trees in view are part of it), is ordered by distance,
/// and a cold fill has millions of ground jobs there: a Plant pass behind them all would leave the
/// trees out of the view until the fill ends (#544).
fn plant_waits(job: &Job) -> bool {
    job.plant && (job.near || coarse_rank(job) > 0)
}

/// The most urgent class, in it the near bubble, then the soonest [`step`], then the highest
/// [`coarse_rank`], then in the view cone, then the nearest,
/// is greatest, for the max-heap that [`BinaryHeap`] is (#430, #459, #544, #587). A Plant pass
/// (#431) that [`plant_waits`] comes after the ground jobs beside it whatever their distance, and
/// any other after the ground at its own distance.
impl Ord for Job {
    fn cmp(&self, other: &Self) -> Ordering {
        self.class
            .cmp(&other.class)
            .then_with(|| self.near.cmp(&other.near))
            .then_with(|| step(self).cmp(&step(other)))
            .then_with(|| coarse_rank(self).cmp(&coarse_rank(other)))
            .then_with(|| other.outside.cmp(&self.outside))
            .then_with(|| plant_waits(other).cmp(&plant_waits(self)))
            .then_with(|| other.distance.total_cmp(&self.distance))
            .then_with(|| other.plant.cmp(&self.plant))
            .then_with(|| other.key.cmp(&self.key))
    }
}

/// A brick's place in the queue's order ([`Loader::urgency`]).
#[derive(Clone)]
pub struct Urgency(Job);

impl Urgency {
    /// Whether the brick is in the near bubble, the ground at the camera's feet (#459).
    pub fn near(&self) -> bool {
        self.0.near
    }
}

impl PartialEq for Urgency {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Urgency {}

impl PartialOrd for Urgency {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Urgency {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.cmp(&other.0)
    }
}

/// The brick whose distance and class order `job`: the brick itself for a ground job, and the
/// brick over it for a Plant pass of one of its children (#431).
fn order_key(job: &Job) -> Key {
    if job.plant {
        (job.key.0 + 1, job.key.1.parent())
    } else {
        job.key
    }
}

/// How many whole levels coarser than the bands ask the brick at `level` and `distance` is drawn,
/// at least 0 (#430). A brick the bands would draw finer has 0.
fn too_coarse(bands: Bands, level: usize, distance: f64) -> u8 {
    u8::try_from(level.saturating_sub(bands.level_at(distance, LEVELS - 1))).unwrap_or(u8::MAX)
}

/// The near bubble as a share of `Bands::scaled_d0`: an eighth of the first two levels' reach by
/// the near bias (`4 · d0`).
const NEAR_SHARE: f64 = 0.5;

/// Whether a job at `distance` is in the near bubble, the ground at the camera's feet (#459): an
/// eighth of the way to where the bands stop wanting levels 0 and 1, which is 25.7 m at rest on the
/// default bands. A share of the bands and not a fixed radius, so it follows the speed and the
/// machine's profile. The far view's larger Voxels ([`Bands::coarser_past`]) do not make it smaller.
///
/// **All of the bubble comes before anything outside it, so it must be small** (#544). Out to
/// `floor(2)` (205 m, as it was) it holds more bricks of levels 0 and 1 than a cold fill makes in
/// minutes, and until they were done nothing farther out was refined at all: the world beyond 200 m
/// stood as the coarsest blocks.
fn near(bands: Bands, distance: f64) -> bool {
    distance < bands.scaled_d0() * NEAR_SHARE
}

/// The half angle, in degrees, of the view cone that orders the queue (#544). Wider than the
/// frame: at 16:9 and a 70° vertical field of view its corners are 55° off the middle, so after a
/// turn of up to [`VIEW_TURN`] all the frame shows is still in the cone that the queue was put in
/// order for.
const VIEW_CONE: f64 = 70.0;

/// How far, in degrees, the player turns before the queue is put in order again for the way they
/// look (#544): [`VIEW_CONE`] less the frame's corners. Putting millions of jobs in order costs
/// the workers time, so it is not done for every move of the mouse.
const VIEW_TURN: f64 = 15.0;

/// Whether the whole of the brick at `level` and `coord` (of the sphere about it) is outside the
/// view cone from `camera` along `view`, a unit vector. Without a view nothing is.
pub(crate) fn out_of_view(
    view: Option<[f64; 3]>,
    camera: [f64; 3],
    level: usize,
    coord: BrickCoord,
) -> bool {
    let Some(view) = view else {
        return false;
    };
    let size = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    let to: [f64; 3] = std::array::from_fn(|a| (f64::from(coord.0[a]) + 0.5) * size - camera[a]);
    let distance = dot(to, to).sqrt();
    let radius = size * 3f64.sqrt() / 2.0;
    if distance <= radius {
        return false;
    }
    // The angle to the brick's middle is over the cone's half angle and the sphere's together.
    let sin = radius / distance;
    let cos = (1.0 - sin * sin).sqrt();
    let (cone_sin, cone_cos) = VIEW_CONE.to_radians().sin_cos();
    dot(to, view) / distance < cone_cos * cos - cone_sin * sin
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Whether the player has turned far enough from `ordered`, the way the queue was put in order
/// for, to `view`, the way they look now, for it to be put in order again.
fn turned(view: Option<[f64; 3]>, ordered: Option<[f64; 3]>) -> bool {
    match (view, ordered) {
        (Some(now), Some(then)) => dot(now, then) < VIEW_TURN.to_radians().cos(),
        (now, then) => now != then,
    }
}

/// The queue: max-heaps of at most [`SHARD`] jobs each. The greatest of their tops is the next job,
/// so jobs are taken in the order that one heap would give them, whatever is in which shard.
///
/// Shards so that the queue of millions of jobs that a fill makes is never one thread's to put in
/// order (#544): every worker takes a shard of its own ([`Queue::take_stale`]), and the next job
/// is taken from the others meanwhile.
#[derive(Default)]
struct Queue {
    /// In order for the camera that the last [`Pass`] was for, or asked for since. Jobs are
    /// pushed to the last one.
    shards: Vec<BinaryHeap<Job>>,
    /// Shards that the pass in progress has not come to. Jobs are taken from them too.
    stale: Vec<BinaryHeap<Job>>,
    /// Jobs in the queue, with those of the shards that workers have out.
    len: usize,
}

impl Queue {
    fn len(&self) -> usize {
        self.len
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The jobs that there is room for: those of the shards held here, and no fewer than there
    /// are, for the ones that workers have out.
    fn capacity(&self) -> usize {
        let held: usize = self
            .shards
            .iter()
            .chain(&self.stale)
            .map(BinaryHeap::capacity)
            .sum();
        held.max(self.len)
    }

    fn extend(&mut self, jobs: impl IntoIterator<Item = Job>) {
        let mut jobs = jobs.into_iter().peekable();
        while jobs.peek().is_some() {
            if self.shards.last().is_none_or(|shard| shard.len() >= SHARD) {
                self.shards.push(BinaryHeap::new());
            }
            let shard = self.shards.last_mut().expect("one was just made");
            let before = shard.len();
            shard.extend(jobs.by_ref().take(SHARD - before));
            self.len += shard.len() - before;
        }
    }

    /// Takes the greatest job of all the shards that are here: none if there is none, which may be
    /// while workers have shards out.
    fn pop(&mut self) -> Option<Job> {
        let (_, stale, at) = [&self.shards, &self.stale]
            .into_iter()
            .enumerate()
            .flat_map(|(stale, list)| {
                list.iter()
                    .enumerate()
                    .filter_map(move |(at, shard)| Some((shard.peek()?, stale == 1, at)))
            })
            .max_by(|a, b| a.0.cmp(b.0))?;
        let list = if stale {
            &mut self.stale
        } else {
            &mut self.shards
        };
        let job = list[at].pop();
        if list[at].is_empty() {
            // `remove` and not `swap_remove`: the last shard stays the one that is pushed to.
            list.remove(at);
        }
        self.len -= 1;
        job
    }

    /// Every shard is to be put in order again.
    fn mark_stale(&mut self) {
        self.stale.append(&mut self.shards);
    }

    /// Takes a shard that is to be put in order, and with it those after it that fit in one: the
    /// small ones are joined, so that the queue does not end up in thousands of them. Empty if
    /// there is none left.
    fn take_stale(&mut self) -> Vec<BinaryHeap<Job>> {
        let mut taken: Vec<BinaryHeap<Job>> = Vec::new();
        let mut jobs = 0;
        while let Some(shard) = self.stale.pop_if(|shard| {
            jobs += shard.len();
            jobs <= SHARD || taken.is_empty()
        }) {
            taken.push(shard);
        }
        taken
    }

    /// Puts back what became of the shards that [`Queue::take_stale`] gave, `dropped` jobs
    /// fewer. In front, so that the shard that is pushed to stays the last one.
    fn put_back(&mut self, shard: BinaryHeap<Job>, dropped: usize) {
        self.len -= dropped;
        if !shard.is_empty() {
            self.shards.insert(0, shard);
        }
    }
}

/// The queue being gone through, shard by shard, by the workers ([`work_on_queue`]).
struct Pass {
    /// What it is put in order for; none if the pass only takes out the jobs given up on.
    order: Option<Viewpoint>,
    /// Tickets given up on before the pass: their jobs are taken out as their shards are come to,
    /// and are not run if they come to the front first.
    cancelled: Arc<HashSet<u64>>,
    /// Workers that have a shard out.
    out: usize,
    /// How many shards have been taken, those joined into one counted once.
    pieces: u32,
    /// The workers' time on the shards that are back.
    busy: Duration,
}

struct State {
    queue: Queue,
    camera: [f64; 3],
    /// The camera that [`Loader::sync`] last brought; none before the first.
    synced_camera: Option<[f64; 3]>,
    /// When it last brought one a short way from the one before (see [`State::moving`]).
    moved_at: Option<Instant>,
    bands: Bands,
    reach: Reach,
    /// The camera that the queue was last ordered for.
    ordered_for: [f64; 3],
    /// Which way the player looks, and looked when the queue was last put in order (#544).
    view: Option<[f64; 3]>,
    ordered_view: Option<[f64; 3]>,
    /// Set when the camera has gone far enough that the queue is no longer in order.
    stale: bool,
    /// Set when so many of the queue's jobs are given up on that they are to be taken out.
    prune: bool,
    /// The pass that the workers are making through the queue, if one is: one at a time.
    pass: Option<Pass>,
    /// Until when a stale queue is not put in order again (see [`REST_AFTER_SORT`]).
    rest_until: Option<Instant>,
    /// Tickets of jobs that were given up on: skipped when they come to the front. A ticket of a
    /// job that had gone to a worker already stays until the queue is empty.
    cancelled: HashSet<u64>,
    shutdown: bool,
    /// The cells of the Guard that nothing has taken yet, the nearest first.
    guard: VecDeque<GuardJob>,
    /// Families of the queue taken since the last cell of the Guard ([`GUARD_EVERY`]).
    since_guard: usize,
    /// The most jobs the queue has held at once, with those in the outbox about to join it.
    peak_queue: usize,
}

impl State {
    /// Whether the camera has been on its way lately ([`MOVING_FOR`]); a jump ends that.
    fn moving(&self) -> bool {
        self.moved_at.is_some_and(|at| at.elapsed() < MOVING_FOR)
    }
}

/// How long after the camera last moved it still counts as moving (#562): longer than from one
/// [`Loader::sync`] to the next, many of which bring the same camera.
const MOVING_FOR: Duration = Duration::from_millis(500);

/// How much memory a loader's queue and tables take now, in bytes and counts. The queue is the
/// biggest part: a [`Job`] is `job_bytes`, and `queue_peak_jobs` jobs were queued at the most.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoaderMemory {
    pub queue_jobs: usize,
    pub queue_bytes: u64,
    pub queue_peak_jobs: usize,
    pub queue_peak_bytes: u64,
    pub job_bytes: u64,
    pub outbox_bytes: u64,
    pub requested_bytes: u64,
    pub plant_requested_bytes: u64,
    pub cancelled_bytes: u64,
    pub guard_bytes: u64,
    pub total_bytes: u64,
}

/// One cell of the Guard to generate (#220).
#[derive(Clone, Copy)]
struct GuardJob {
    cell: BrickCoord,
    ticket: u64,
    /// The Guard's finest level, and the top of the pyramid.
    first: usize,
    top: usize,
}

struct Shared {
    state: Mutex<State>,
    /// How many threads make the loader's jobs (a stepped loader's `GUARD_WORKERS + 1`: as many as
    /// the Guard may have, and one more).
    workers: usize,
    /// No threads: the jobs are done by [`Loader::step`].
    stepped: bool,
    wake: Condvar,
    source: Arc<dyn BrickSource>,
    /// Bricks the workers have asked the generator for.
    generated: AtomicU64,
    /// Region jobs the workers have made.
    regions_made: AtomicU64,
    /// Jobs taken from the queue that the frame thread has not taken in (see [`MAX_AHEAD`]).
    ahead: AtomicUsize,
    /// Jobs a worker has taken and not yet sent the arrival of: the ones that are in flight.
    working: AtomicUsize,
    /// Jobs of the Guard that a worker has taken and not yet sent the arrival of (see
    /// [`GUARD_WORKERS`]).
    guarding: AtomicUsize,
    /// When the source was last asked to trim its pages (see [`PAGES_TRIMMED_EVERY`]).
    trimmed: Mutex<Option<Instant>>,
    /// What an outside maker of regions has, for an idle worker to take back ([`outside`]).
    lent: outside::Book,
    /// Whether an outside maker makes some of the ground ([`Loader::set_maker`]), until it is lost.
    has_maker: AtomicBool,
    /// The Edit epoch (#144): how many times the loader has been told of Edits
    /// ([`Loader::edited`]). A job carries the epoch it was generated under, the one read before
    /// its generator ran.
    epoch: AtomicU64,
    /// Nanoseconds the workers have spent generating (summed over them), and waiting with jobs
    /// queued because they were [`MAX_AHEAD`] ahead: how much of their time the frame thread's
    /// taking in is what limits (see [`Loader::busy`]).
    generating_ns: AtomicU64,
    held_back_ns: AtomicU64,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("a ring loader thread panicked")
    }
}

/// Where a job's time went, from the scene thread asking for it to the scene thread taking in what
/// the workers made of it (#251): the instants a job passed, which [`Latency`] sorts into bins.
#[derive(Clone, Copy)]
struct Stamps {
    class: Class,
    asked: Instant,
    synced: Instant,
    started: Instant,
    finished: Instant,
}

/// The classes of a job, in the order of [`Class`] (the least urgent first).
pub const LATENCY_CLASSES: [&str; 3] = ["prefetch", "margin", "drawn"];
/// The parts of a job's time: in the scene thread's outbox until a sync handed it over, in the
/// workers' queue until one took it, being generated, in the channel until the scene thread took
/// it in, and all of them.
pub const LATENCY_PHASES: [&str; 5] = ["outbox", "queued", "made", "waited", "total"];
/// Upper bounds, in milliseconds, of the bins of [`Latency`]; a last bin takes what is over.
pub const LATENCY_BINS_MS: [f64; 9] = [0.5, 1.0, 2.5, 5.0, 10.0, 25.0, 50.0, 100.0, 250.0];
/// The bins of [`Latency`], the last one open.
pub const LATENCY_BINS: usize = LATENCY_BINS_MS.len() + 1;

/// How long the loader's jobs waited, by class and by part (#251), as of the jobs the scene thread
/// has taken in since the start: counts in bins, and the sum of the times (in microseconds, for
/// the mean). Counters only, so that the report of a path is the difference of two of these
/// ([`Latency::since`]). Not deterministic: it is of the machine's clock, and no test of counts
/// reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Latency {
    /// By class, part and bin.
    pub bins: [[[u64; LATENCY_BINS]; LATENCY_PHASES.len()]; LATENCY_CLASSES.len()],
    pub sum_us: [[u64; LATENCY_PHASES.len()]; LATENCY_CLASSES.len()],
}

impl Default for Latency {
    fn default() -> Self {
        Self {
            bins: [[[0; LATENCY_BINS]; LATENCY_PHASES.len()]; LATENCY_CLASSES.len()],
            sum_us: [[0; LATENCY_PHASES.len()]; LATENCY_CLASSES.len()],
        }
    }
}

impl Latency {
    /// Counts a job that was taken in at `taken`.
    fn add(&mut self, stamps: &Stamps, taken: Instant) {
        let phase = |from: Instant, to: Instant| to.saturating_duration_since(from);
        let parts: [Duration; LATENCY_PHASES.len()] = [
            phase(stamps.asked, stamps.synced),
            phase(stamps.synced, stamps.started),
            phase(stamps.started, stamps.finished),
            phase(stamps.finished, taken),
            phase(stamps.asked, taken),
        ];
        let class = stamps.class as usize;
        for (at, time) in parts.into_iter().enumerate() {
            let ms = time.as_secs_f64() * 1e3;
            let bin = LATENCY_BINS_MS
                .iter()
                .position(|&upper| ms <= upper)
                .unwrap_or(LATENCY_BINS - 1);
            self.bins[class][at][bin] += 1;
            self.sum_us[class][at] += time.as_micros() as u64;
        }
    }

    /// What was counted after `earlier` was.
    pub fn since(&self, earlier: &Latency) -> Latency {
        let mut out = *self;
        for class in 0..LATENCY_CLASSES.len() {
            for phase in 0..LATENCY_PHASES.len() {
                out.sum_us[class][phase] =
                    self.sum_us[class][phase].saturating_sub(earlier.sum_us[class][phase]);
                for bin in 0..LATENCY_BINS {
                    out.bins[class][phase][bin] = self.bins[class][phase][bin]
                        .saturating_sub(earlier.bins[class][phase][bin]);
                }
            }
        }
        out
    }

    /// The jobs of `class` counted.
    pub fn jobs(&self, class: usize) -> u64 {
        self.bins[class][0].iter().sum()
    }

    /// The mean time of `phase` of the jobs of `class`, in milliseconds (0 for none).
    pub fn mean_ms(&self, class: usize, phase: usize) -> f64 {
        self.sum_us[class][phase] as f64 / 1e3 / self.jobs(class).max(1) as f64
    }

    /// The upper bound of the bin that holds the 99th percentile of `phase` of the jobs of
    /// `class`, in milliseconds: the last bin has no bound, and says twice the last one's. 0 for
    /// none.
    pub fn p99_ms(&self, class: usize, phase: usize) -> f64 {
        let jobs = self.jobs(class);
        if jobs == 0 {
            return 0.0;
        }
        let need = (jobs * 99).div_ceil(100);
        let mut seen = 0;
        for (bin, &count) in self.bins[class][phase].iter().enumerate() {
            seen += count;
            if seen >= need {
                return LATENCY_BINS_MS
                    .get(bin)
                    .copied()
                    .unwrap_or(LATENCY_BINS_MS[LATENCY_BINS_MS.len() - 1] * 2.0);
            }
        }
        0.0
    }

    /// How many jobs of `class` took more than the last bin's bound but one, 100 ms, in `phase`
    /// (the jobs that were late for a camera at 50 m/s: 5 m, a few bricks).
    pub fn over_100_ms(&self, class: usize, phase: usize) -> u64 {
        self.bins[class][phase][LATENCY_BINS - 2..].iter().sum()
    }
}

/// What a worker sends back.
pub enum Arrival {
    /// The children of `key` that are not air, were not held and can be drawn (see
    /// [`brick_store::children_to_generate`]), as
    /// [`brick_store::BrickStore::hold_children_solid`] takes them.
    Children {
        key: Key,
        bricks: Vec<(BrickCoord, Brick, bool)>,
        /// The water entries of those bricks that have one (#366), worked out on the worker
        /// ([`brick_store::children_water`]): for [`brick_store::BrickStore::hold_water`] at the level
        /// below `key`'s.
        water: Vec<(BrickCoord, WaterEntry)>,
        /// The children whose ground is held (or air) and that have a Plant pass to come (#431),
        /// in [`BrickCoord::children`] order: [`brick_store::BrickStore::hold_ground_children_with_water`]
        /// holds their ground and marks them pending.
        plants: Vec<BrickCoord>,
        /// What the source says of the eight, held or not (#544):
        /// [`brick_store::BrickStore::set_children_answers`].
        answers: ChildAnswers,
    },
    /// The Plant pass of the brick at `key` (#431), rewritten with its Plants: what
    /// [`brick_store::BrickStore::apply_plant`] takes. Never dropped for the reach: a ground-only
    /// brick is still drawn, and the brick is made full from the source.
    Plant { key: Key, brick: Brick, solid: bool },
    /// The camera went before the children of `key` were generated: they were not.
    Dropped(Key),
    /// The children of the brick were generated before an Edit under it (#144): they are thrown
    /// away, and to be asked for again ([`Loader::request`]).
    Stale(Key),
    /// The Guard under `cell`, a brick of the top level, as
    /// [`brick_store::BrickSource::guard_cell`] makes it, which
    /// [`brick_store::BrickStore::hold_guard_cell`] takes (#220).
    Guard {
        cell: BrickCoord,
        bricks: Vec<(usize, BrickCoord, Brick, bool)>,
        /// The water entries of the bricks that have one, with their levels (#366).
        water: Vec<(usize, BrickCoord, WaterEntry)>,
    },
}

impl Arrival {
    /// The arrival of the family under `key`, as a maker made it.
    fn of(key: Key, family: Family) -> Self {
        Self::Children {
            key,
            bricks: family.bricks,
            water: family.water,
            plants: family.plants,
            answers: family.answers,
        }
    }
}

/// What a loader is made of before it has workers: the state they share and the two ends of the
/// channel their arrivals go through.
type Parts = (Arc<Shared>, Sender<Sent>, Receiver<Sent>);

/// What a worker sends: the job's ticket, the Edit epoch it was generated under, what it made, and
/// when the job was asked for, taken from the queue and done, if it was one of the queue's (a cell
/// of the Guard is not timed).
struct Sent {
    ticket: u64,
    epoch: u64,
    arrival: Arrival,
    stamps: Option<Stamps>,
    /// The job's place in the queue's order ([`Job::urgency_number`]), less being sooner; 0 for
    /// what is no job of the queue.
    urgency: u64,
    /// Whether it counts in `ahead` until it is taken in: a worker's.
    ahead: bool,
}

impl Sent {
    /// A worker's bricks of a cell of the Guard, which are taken in before any ground.
    fn guard(ticket: u64, epoch: u64, arrival: Arrival) -> Self {
        Sent {
            ticket,
            epoch,
            arrival,
            stamps: None,
            urgency: 0,
            ahead: true,
        }
    }
}

/// A request for the children of a brick.
#[derive(Clone, Copy)]
struct Request {
    ticket: u64,
    /// The Edit epoch of the last Edit that changed a brick under this one since it was asked for,
    /// 0 for none: an arrival generated under an older one is not taken in.
    edited: u64,
    /// The region job it was asked for in, with `--region-jobs`: the job's key in
    /// [`Loader::jobs`].
    job: Option<u64>,
}

/// The workers, and the work they have been asked for. Lives on the frame thread, which is the
/// only one that talks to it.
pub struct Loader {
    shared: Arc<Shared>,
    arrivals: Receiver<Sent>,
    workers: Vec<JoinHandle<()>>,
    /// Where a stepped loader's jobs send what they make (see [`Loader::stepped`]); it has no workers.
    stepper: Option<Sender<Sent>>,
    /// Jobs not yet handed to the workers, for when they are busy with the lock.
    outbox: Vec<Job>,
    /// Tickets given up on that the workers have not been told of yet.
    cancels: Vec<u64>,
    /// Bricks asked for whose children have not been received, and the request.
    requested: HashMap<Key, Request>,
    /// How many of [`Loader::requested`] lie in each loading region ([`intake::region_of`]):
    /// while there are any, the region's bricks are still coming (#577).
    in_region: HashMap<intake::Region, u32>,
    /// The regions that came to have none, for the scene thread ([`Loader::stopped_waiting`]).
    stopped_waiting: Vec<intake::Region>,
    /// How many of [`Loader::requested`] each region job still has, by the ticket of its first
    /// family.
    jobs: HashMap<u64, u32>,
    /// The loading regions of the jobs that have none left, for the scene thread
    /// ([`Loader::handed_over`]).
    handed_over: Vec<intake::Region>,
    /// What the urgencies are made of as they were last ([`Loader::order_version`]).
    ordered: Option<Viewpoint>,
    order_version: u64,
    /// Coarse bricks asked for whose Plant pass (#431) has not been received: the ground pass
    /// came, the Plants are still to come. A Plant pass is never given up on.
    plant_requested: HashMap<Key, u64>,
    /// Cells of the Guard not handed to the workers yet.
    guard_outbox: Vec<GuardJob>,
    /// Cells of the Guard asked for whose bricks have not been received (#220).
    guard_asked: HashSet<BrickCoord>,
    next_ticket: u64,
    /// The loading region's size for a job ([`intake::JOB_REGION_SHIFT`]) with `--region-jobs`;
    /// none with a job for each family.
    region_jobs: Option<u32>,
    /// A maker of regions besides the CPU, such as the GPU (#562).
    outside: Option<Outside>,
    /// What was made and has not been taken in: the workers' and an outside maker's.
    made: made::Made,
    counts: RegionCounts,
    /// The bands and reach that jobs are classed by (the workers' are in their state).
    bands: Bands,
    reach: Reach,
    /// Which way the player looks ([`Loader::look`]), which the workers are told at
    /// [`Loader::sync`].
    view: Option<[f64; 3]>,
    /// How long the jobs taken in waited, by class and where (#251).
    latency: Latency,
    /// A test says the loader is backed up whatever its workers are doing (a stepped one has none).
    #[cfg(test)]
    pretend_backed_up: bool,
}

/// What a loader has done by region since the start (#768).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RegionCounts {
    /// Region jobs queued: a region asked for again is counted again.
    pub regions: u64,
    /// Regions an outside maker made, and those it refused.
    pub made_outside: u64,
    pub refused: u64,
    /// Outside makers that were lost.
    pub lost: u64,
    /// Regions that idle workers took back from an outside maker.
    pub taken_back: u64,
    /// Region jobs that the loader's own workers made.
    pub made_here: u64,
}

/// Workers for `cores` cores: two fewer, so that the simulation and the frame thread always have
/// one each, and at least one. `cores` is [`machine::threads`], which is the machine's, held to the
/// constrained profile if there is one (#264).
pub fn workers_for(cores: usize) -> usize {
    machine::loader_workers_for(cores)
}

impl Loader {
    /// A loader with `workers` threads, generating from `source`, for a camera at `camera` and
    /// the LOD `bands`.
    pub fn new(
        source: Arc<dyn BrickSource>,
        camera: [f64; 3],
        bands: Bands,
        workers: usize,
    ) -> Self {
        let workers = workers.max(1);
        let (shared, sender, arrivals) = Self::parts(source, camera, bands, workers, false);
        let workers = (0..workers)
            .map(|n| {
                let (shared, sender) = (Arc::clone(&shared), sender.clone());
                std::thread::Builder::new()
                    .name(format!("ring loader {n}"))
                    .spawn(move || work(&shared, &sender))
                    .expect("a thread for the loader")
            })
            .collect();
        Self::with(shared, arrivals, workers, bands)
    }

    /// A loader with no threads, for a test or the bench: its jobs are done on the calling thread, a
    /// step at a time ([`Loader::step`]), by the code that the threads run, so the same bricks come
    /// in the same order every time.
    pub fn stepped(source: Arc<dyn BrickSource>, camera: [f64; 3], bands: Bands) -> Self {
        Self::stepped_for(source, camera, bands, GUARD_WORKERS + 1)
    }

    /// [`Loader::stepped`] that the Guard's share is worked out for `workers` threads of.
    fn stepped_for(
        source: Arc<dyn BrickSource>,
        camera: [f64; 3],
        bands: Bands,
        workers: usize,
    ) -> Self {
        let (shared, sender, arrivals) = Self::parts(source, camera, bands, workers, true);
        let mut loader = Self::with(shared, arrivals, Vec::new(), bands);
        // Kept, so that the channel is open for as long as the loader is.
        loader.stepper = Some(sender);
        loader
    }

    /// Does up to `most` jobs of the queue on the calling thread, the nearest first, as a worker
    /// would, and stops when the queue has none that it may take (it is empty, or the workers are
    /// [`MAX_AHEAD`] ahead of what has been taken in). Returns how many it did, a region's job
    /// counting as its families: what is taken of it ([`families_a_take`]) is made whole, so this
    /// may pass `most` by part of that.
    /// Only a stepped loader is stepped; one with threads has no work to do here.
    pub fn step(&mut self, most: usize) -> usize {
        let Some(arrivals) = self.stepper.as_ref() else {
            return 0;
        };
        let mut done = 0;
        while done < most {
            match poll(&self.shared, self.shared.lock()) {
                // A region's job counts as its families, so that a step does about the same.
                Next::Job(job, camera, bands, reach) => {
                    make(&self.shared, arrivals, &job, camera, bands, reach);
                    done += job.families() - 1;
                }
                // Nothing is made beside it here: the Guard's cells come before the queue's jobs,
                // which a loader with threads does only while less than [`GUARD_WORKERS`] are on
                // them.
                Next::Guard(job) => {
                    let epoch = self.shared.epoch.load(Atomic::Acquire);
                    let arrival = guard_cell(&self.shared, job);
                    complete(
                        &self.shared,
                        arrivals,
                        Sent::guard(job.ticket, epoch, arrival),
                    );
                }
                Next::Idle(_) | Next::Shutdown => break,
            }
            done += 1;
        }
        done
    }

    fn parts(
        source: Arc<dyn BrickSource>,
        camera: [f64; 3],
        bands: Bands,
        workers: usize,
        stepped: bool,
    ) -> Parts {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                queue: Queue::default(),
                camera,
                bands,
                reach: Reach::NONE,
                synced_camera: None,
                moved_at: None,
                ordered_for: camera,
                view: None,
                ordered_view: None,
                stale: false,
                prune: false,
                pass: None,
                rest_until: None,
                cancelled: HashSet::new(),
                shutdown: false,
                guard: VecDeque::new(),
                since_guard: 0,
                peak_queue: 0,
            }),
            workers,
            stepped,
            wake: Condvar::new(),
            source,
            generated: AtomicU64::new(0),
            regions_made: AtomicU64::new(0),
            ahead: AtomicUsize::new(0),
            epoch: AtomicU64::new(0),
            generating_ns: AtomicU64::new(0),
            held_back_ns: AtomicU64::new(0),
            working: AtomicUsize::new(0),
            guarding: AtomicUsize::new(0),
            trimmed: Mutex::new(None),
            lent: outside::Book::default(),
            has_maker: AtomicBool::new(false),
        });
        let (sender, arrivals) = mpsc::channel();
        (shared, sender, arrivals)
    }

    fn with(
        shared: Arc<Shared>,
        arrivals: Receiver<Sent>,
        workers: Vec<JoinHandle<()>>,
        bands: Bands,
    ) -> Self {
        Self {
            shared,
            arrivals,
            workers,
            stepper: None,
            outbox: Vec::new(),
            cancels: Vec::new(),
            requested: HashMap::new(),
            in_region: HashMap::new(),
            stopped_waiting: Vec::new(),
            jobs: HashMap::new(),
            handed_over: Vec::new(),
            ordered: None,
            order_version: 0,
            plant_requested: HashMap::new(),
            guard_outbox: Vec::new(),
            guard_asked: HashSet::new(),
            next_ticket: 0,
            region_jobs: region_jobs_by_default().then_some(intake::JOB_REGION_SHIFT),
            outside: None,
            made: made::Made::default(),
            counts: RegionCounts::default(),
            bands,
            reach: Reach::NONE,
            view: None,
            latency: Latency::default(),
            #[cfg(test)]
            pretend_backed_up: false,
        }
    }

    /// Turns region jobs on or off (`--region-jobs`), before anything is asked for.
    pub fn set_region_jobs(&mut self, on: bool) {
        assert!(self.requested.is_empty(), "set before the first request");
        self.region_jobs = on.then_some(intake::JOB_REGION_SHIFT);
    }

    /// Has `maker` make what regions it can, beside the CPU. Only with region jobs on.
    pub fn set_maker(&mut self, maker: Box<dyn RegionMaker>) {
        assert!(self.region_jobs.is_some(), "a maker is asked by region");
        self.outside = Some(Outside::new(maker, Arc::clone(&self.shared.lent)));
        self.shared.has_maker.store(true, Atomic::Relaxed);
    }

    /// Whether ground is asked for, made and handed over by region (`--region-jobs`): the scene
    /// thread takes it in by region only then ([`intake::Intake`]).
    pub fn by_region(&self) -> bool {
        self.region_jobs.is_some()
    }

    /// What has been done by region since the start.
    pub fn region_counts(&self) -> RegionCounts {
        RegionCounts {
            made_here: self.shared.regions_made.load(Atomic::Relaxed),
            ..self.counts
        }
    }

    /// Sets what the jobs are classed by besides the bands: the margins and where the camera is
    /// going. The workers are told by the next [`Loader::sync`].
    pub fn set_reach(&mut self, reach: Reach) {
        self.reach = reach;
    }

    /// Panics if a worker has stopped, which only a panic in the generator does: loading would
    /// otherwise stop without a word, with bricks asked for and never coming.
    fn assert_alive(&self) {
        assert!(
            !self.workers.iter().any(JoinHandle::is_finished),
            "a ring loader thread panicked"
        );
    }

    /// Makes room for `n` bricks asked for at once in the tables, so that they do not double in
    /// the middle of a frame. The queue grows a shard at a time ([`SHARD`]) and needs none.
    pub fn reserve(&mut self, n: usize) {
        self.requested.reserve(n);
        self.plant_requested.reserve(n / 8);
        self.outbox.reserve(n.min(1 << 16));
    }

    /// The size of the tables [`Loader::reserve`] makes room in: the bricks asked for, and the
    /// workers' queue.
    pub fn table_sizes(&self) -> Vec<TableSize> {
        let state = self.shared.lock();
        vec![
            TableSize::hash::<(Key, Request)>(
                "loader requested",
                self.requested.len(),
                self.requested.capacity(),
            ),
            TableSize::hash::<(Key, u64)>(
                "loader plant requested",
                self.plant_requested.len(),
                self.plant_requested.capacity(),
            ),
            TableSize::list::<Job>("loader queue", state.queue.len(), state.queue.capacity()),
        ]
    }

    /// How much memory the loader's queue and tables take now, and the most jobs ever queued.
    pub fn memory_bytes(&self) -> LoaderMemory {
        let state = self.shared.lock();
        let job_bytes = std::mem::size_of::<Job>() as u64;
        let guard_job_bytes = std::mem::size_of::<GuardJob>() as u64;
        let queue_bytes = state.queue.capacity() as u64 * job_bytes;
        let outbox_bytes = self.outbox.capacity() as u64 * job_bytes;
        let requested_bytes = TableSize::hash::<(Key, Request)>(
            "loader requested",
            self.requested.len(),
            self.requested.capacity(),
        )
        .bytes as u64;
        let plant_requested_bytes = TableSize::hash::<(Key, u64)>(
            "loader plant requested",
            self.plant_requested.len(),
            self.plant_requested.capacity(),
        )
        .bytes as u64;
        let cancelled_bytes = TableSize::hash::<u64>(
            "loader cancelled",
            state.cancelled.len(),
            state.cancelled.capacity(),
        )
        .bytes as u64;
        let guard_bytes = (state.guard.capacity() + self.guard_outbox.capacity()) as u64
            * guard_job_bytes
            + TableSize::hash::<BrickCoord>(
                "loader guard asked",
                self.guard_asked.len(),
                self.guard_asked.capacity(),
            )
            .bytes as u64;
        let total_bytes = queue_bytes
            + outbox_bytes
            + requested_bytes
            + plant_requested_bytes
            + cancelled_bytes
            + guard_bytes
            + self.cancels.capacity() as u64 * std::mem::size_of::<u64>() as u64;
        let peak_jobs = state.peak_queue;
        LoaderMemory {
            queue_jobs: state.queue.len(),
            queue_bytes,
            queue_peak_jobs: peak_jobs,
            queue_peak_bytes: peak_jobs as u64 * job_bytes,
            job_bytes,
            outbox_bytes,
            requested_bytes,
            plant_requested_bytes,
            cancelled_bytes,
            guard_bytes,
            total_bytes,
        }
    }

    /// Asks for the children of `keys`, the bricks that [`render::Scene::take_wanted`] says wait
    /// for them. The jobs are ordered by class, then in the near bubble by distance, then outside
    /// it by how many whole levels too coarse the brick is drawn, then distance (`Job::cmp`). A
    /// brick already asked for is not asked for again.
    pub fn request(
        &mut self,
        store: &BrickStore,
        keys: impl IntoIterator<Item = Key>,
        camera: [f64; 3],
    ) {
        let asked = Instant::now();
        // By region, in the regions' order.
        let mut regions: BTreeMap<Region, Vec<Job>> = BTreeMap::new();
        for key in keys {
            if self.requested.contains_key(&key) {
                continue;
            }
            let ticket = self.next_ticket;
            self.next_ticket += 1;
            let (level, coord) = key;
            let region = self
                .region_jobs
                .map(|shift| Region::of_family(level, coord, shift + 1));
            let job = region.map(|region| {
                let first = regions.get(&region).and_then(|jobs| jobs.first());
                let job = first.map_or(ticket, |job| job.ticket);
                *self.jobs.entry(job).or_default() += 1;
                job
            });
            let request = Request {
                ticket,
                edited: 0,
                job,
            };
            self.requested.insert(key, request);
            *self.in_region.entry(intake::region_of(key)).or_default() += 1;
            let held = coord
                .children()
                .into_iter()
                .enumerate()
                .filter(|&(_, child)| store.holds(level - 1, child))
                .fold(0u8, |mask, (i, _)| mask | 1 << i);
            let job = Job {
                ticket,
                held,
                ..self.job_at(key, camera, asked)
            };
            if let Some(region) = region {
                regions.entry(region).or_default().push(job);
            } else {
                self.outbox.push(job);
            }
        }
        self.counts.regions += regions.len() as u64;
        self.outbox.extend(regions.into_values().map(region_job));
    }

    /// The ground job of the brick `key` as the queue orders it now, asked for at `asked`: its
    /// ticket and held children are for the caller to set.
    fn job_at(&self, key: Key, camera: [f64; 3], asked: Instant) -> Job {
        let (level, coord) = key;
        // A brick the scene asked for that nothing wants by now (it was wanted a moment ago) is
        // as urgent as any: it is dropped when a worker comes to it.
        let class = self
            .reach
            .class(self.bands, camera, level, coord)
            .unwrap_or(Class::Drawn);
        let distance = brick_distance(camera, level, coord);
        let near = near(self.bands, distance);
        Job {
            class,
            distance,
            near,
            outside: !near && out_of_view(self.view, camera, level, coord),
            too_coarse: too_coarse(self.bands, level, distance),
            plant: false,
            key,
            ticket: 0,
            held: 0,
            asked,
            synced: asked,
            region: None,
        }
    }

    /// How urgent the children of `key` are for a camera at `camera`, in the queue's own order
    /// (#544): the greater comes first. The scene takes in regions by it (#577). `asked` is one
    /// reading of the clock for all the keys of a batch; the order does not depend on it.
    pub fn urgency(&self, key: Key, camera: [f64; 3], asked: Instant) -> Urgency {
        Urgency(self.job_at(key, camera, asked))
    }

    /// Whether children asked for in the loading region `region` have not been received.
    pub fn waiting_in(&self, region: intake::Region) -> bool {
        self.in_region.contains_key(&region)
    }

    /// The regions of which nothing is still coming, since this was last asked.
    pub fn stopped_waiting(&mut self) -> std::vec::Drain<'_, intake::Region> {
        self.stopped_waiting.drain(..)
    }

    /// The loading regions of which a region job has handed all over, since this was last asked.
    pub fn handed_over(&mut self) -> std::vec::Drain<'_, intake::Region> {
        self.handed_over.drain(..)
    }

    /// Changes when [`Loader::urgency`] would order bricks otherwise, as far as the queue is put in
    /// order again for it: the bands or the reach changed, the player turned, or the camera went
    /// a part of the first band. [`Loader::sync`] moves it.
    pub fn order_version(&self) -> u64 {
        self.order_version
    }

    /// No longer waits for the children of `key`: its ticket, if it was waited for.
    fn forget_requested(&mut self, key: Key) -> Option<Request> {
        let request = self.requested.remove(&key)?;
        let region = intake::region_of(key);
        if let Some(job) = request.job
            && let Some(left) = self.jobs.get_mut(&job)
        {
            *left -= 1;
            if *left == 0 {
                self.jobs.remove(&job);
                // A loading region larger than a job's (`--region-shift`) is not whole with it.
                if intake::region_shift() <= intake::JOB_REGION_SHIFT {
                    self.handed_over.push(region);
                }
            }
        }
        if let Some(count) = self.in_region.get_mut(&region) {
            *count -= 1;
            if *count == 0 {
                self.in_region.remove(&region);
                self.stopped_waiting.push(region);
            }
        }
        Some(request)
    }

    /// Asks for the Plant passes (#431) of the bricks at `keys`, the children of bricks whose
    /// ground passes came in ([`brick_store::BrickStore::hold_ground_children_with_water`]
    /// returned them). A child's Plant pass is ordered by its parent's class, distance and
    /// levels too coarse (`Job::cmp` puts it after the ground jobs of its class and levels too
    /// coarse), and is never cancelled: a ground-only brick is a valid drawn brick, and the pass
    /// rewrites it when it comes. One already asked for is not asked for again.
    pub fn request_plants(&mut self, keys: impl IntoIterator<Item = Key>, camera: [f64; 3]) {
        let asked = Instant::now();
        for key in keys {
            if self.plant_requested.contains_key(&key) {
                continue;
            }
            let ticket = self.next_ticket;
            self.next_ticket += 1;
            self.plant_requested.insert(key, ticket);
            let (level, coord) = (key.0 + 1, key.1.parent());
            let class = self
                .reach
                .class(self.bands, camera, level, coord)
                .unwrap_or(Class::Drawn);
            let distance = brick_distance(camera, level, coord);
            let near = near(self.bands, distance);
            self.outbox.push(Job {
                class,
                distance,
                near,
                outside: !near && out_of_view(self.view, camera, level, coord),
                too_coarse: too_coarse(self.bands, level, distance),
                plant: true,
                key,
                ticket,
                held: 0,
                asked,
                synced: asked,
                region: None,
            });
        }
    }

    /// Asks for the Guard under each of `cells` (bricks of the top level, `top`, of a pyramid
    /// whose Guard starts at level `first`), in the order given, which the workers keep to: the
    /// cells of a Guard that is held in part (#220, [`brick_store::BrickStore::defer_guard`]).
    /// They make them beside the queue's jobs ([`GUARD_WORKERS`]); each comes back as
    /// [`Arrival::Guard`]. A cell asked for already is not asked for again.
    pub fn request_guard(
        &mut self,
        first: usize,
        top: usize,
        cells: impl IntoIterator<Item = BrickCoord>,
    ) {
        for cell in cells {
            if !self.guard_asked.insert(cell) {
                continue;
            }
            let ticket = self.next_ticket;
            self.next_ticket += 1;
            self.guard_outbox.push(GuardJob {
                cell,
                ticket,
                first,
                top,
            });
        }
    }

    /// Gives up on the children of `keys`, bricks of [`render::Scene::take_cancelled`]: they are
    /// not generated if they have not been started. They may be asked for again.
    pub fn cancel(&mut self, keys: impl IntoIterator<Item = Key>) {
        for key in keys {
            let Some(Request { ticket, .. }) = self.forget_requested(key) else {
                continue;
            };
            match self.outbox.iter().position(|job| job.has(ticket)) {
                Some(at) => {
                    if !self.outbox[at].remove(ticket) {
                        self.outbox.swap_remove(at);
                    }
                }
                None => {
                    let outside = self.outside.as_mut();
                    if !outside.is_some_and(|outside| outside.cancel(ticket)) {
                        self.cancels.push(ticket);
                    }
                }
            }
        }
    }

    /// Says that an Edit changed the level-0 `bricks` of a store of `levels` levels (#144): the
    /// next Edit epoch begins, and the children asked for over one of those bricks that were
    /// generated before now come back as [`Arrival::Stale`], to be asked for again. A Plant
    /// pass and a cell of the Guard need nothing here: the store does not take either over a
    /// brick an Edit changed ([`BrickStore::apply_plant`], [`BrickStore::hold_guard_cell`]).
    ///
    /// The epochs take no memory of their own: they are kept with the requests in flight.
    pub fn edited(&mut self, bricks: &[BrickCoord], levels: usize) {
        let epoch = self.shared.epoch.fetch_add(1, Atomic::AcqRel) + 1;
        if self.requested.is_empty() {
            return;
        }
        let mut units = bricks.to_vec();
        for level in 1..levels {
            units.iter_mut().for_each(|c| *c = c.parent());
            units.sort_unstable();
            units.dedup();
            for &coord in &units {
                if let Some(request) = self.requested.get_mut(&(level, coord)) {
                    request.edited = epoch;
                }
            }
        }
    }

    /// Which way the player looks, a unit vector: the queue's jobs in the view cone about it come
    /// first (#544, [`out_of_view`]). A stepped loader takes no notice of it, so that its order,
    /// and the counts of a run, do not depend on where anything looks.
    pub fn look(&mut self, view: [f64; 3]) {
        if !self.shared.stepped {
            self.view = Some(view);
        }
    }

    /// Tells the workers where the camera is and what the bands are, and hands them the jobs
    /// asked for and the ones given up on. If they are busy with the queue it waits for the next
    /// frame, rather than holding up this one.
    pub fn sync(&mut self, camera: [f64; 3], bands: Bands) {
        self.assert_alive();
        // A handle of its own, as the offer to a maker needs the loader while the lock is held.
        let shared = Arc::clone(&self.shared);
        let mut state = match shared.state.try_lock() {
            Ok(state) => state,
            Err(TryLockError::WouldBlock) => return,
            Err(TryLockError::Poisoned(_)) => panic!("a ring loader thread panicked"),
        };
        // A move within the near ground's reach is the camera on its way. A longer one is a jump,
        // after which nothing is at hand yet, as at a load.
        if let Some(was) = state.synced_camera.replace(camera) {
            let step = (0..3)
                .map(|a| (camera[a] - was[a]).powi(2))
                .sum::<f64>()
                .sqrt();
            if step > 0.0 {
                state.moved_at = near(bands, step).then(Instant::now);
            }
        }
        state.camera = camera;
        state.view = self.view;
        // What the classes are made of changed: the queue is put in order again for it.
        let reclass = state.bands != bands || state.reach != self.reach;
        state.bands = bands;
        state.reach = self.reach;
        self.bands = bands;
        let now = Viewpoint {
            camera,
            view: self.view,
            bands,
            reach: self.reach,
        };
        if self.ordered.is_none_or(|then| now.reorders(&then)) {
            self.ordered = Some(now);
            self.order_version += 1;
        }
        let moved = (0..3)
            .map(|a| (camera[a] - state.ordered_for[a]).powi(2))
            .sum::<f64>()
            .sqrt();
        // Moving only puts the work in another order: the workers sort the queue again once the
        // camera has gone a little way, not on every Voxel.
        let queued = !state.queue.is_empty() || !self.outbox.is_empty();
        let turned = turned(state.view, state.ordered_view);
        if (reclass || turned || moved > reorder_distance(bands)) && queued {
            state.stale = true;
        }
        state.cancelled.extend(self.cancels.drain(..));
        // Workers skip a cancelled job only when they come to it, which they do not while they
        // are as far ahead as they may be: so what was given up on is taken out of the queue
        // once it is a share of it, in time that is a share of what was queued since. A ticket
        // of a job that a worker has taken is of no use any more either.
        // Going through millions of jobs is not for the frame thread: the workers do it (#544).
        if state.pass.is_none()
            && state.cancelled.len() >= PRUNE_FROM
            && state.cancelled.len() * 4 >= state.queue.len()
        {
            state.prune = true;
        }
        let pushed = !self.outbox.is_empty() || !self.guard_outbox.is_empty();
        let queued_before = state.queue.len() + self.outbox.len();
        let synced = Instant::now();
        state
            .queue
            .extend(self.outbox.drain(..).map(|job| Job { synced, ..job }));
        state.guard.extend(self.guard_outbox.drain(..));
        state.peak_queue = state.peak_queue.max(queued_before.max(state.queue.len()));
        // Under the same lock, so that the maker has the most urgent jobs before the workers.
        let batch = self.offer(&mut state);
        let prune = state.prune;
        // A stepped loader has no workers to leave it to, and may not be stepped again for a
        // while.
        if prune && self.shared.stepped {
            start_pass(&mut state, false);
            while state.pass.is_some() {
                state = work_on_queue(&self.shared, state);
            }
        }
        drop(state);
        // Also for a batch alone: a worker with nothing else to do takes a region of it back.
        if pushed || prune || !batch.is_empty() {
            self.shared.wake.notify_all();
        }
        if let Some(outside) = &mut self.outside
            && !batch.is_empty()
        {
            outside.maker.ask(batch);
        }
    }

    /// Takes from the queue the regions that the outside maker has room for, the most urgent
    /// first: the asks for them. A family that nothing wants by now is dropped, as a worker would
    /// drop it.
    fn offer(&mut self, state: &mut State) -> Vec<RegionAsk> {
        let mut batch = Vec::new();
        let (Some(shift), Some(outside)) = (self.region_jobs, &mut self.outside) else {
            return batch;
        };
        let room = outside.room();
        // The workers begin at once on the most urgent jobs, one each: the maker has what is
        // behind those, so that a slow maker holds back nothing the CPU could start now. A
        // stepped loader has no workers waiting.
        let keep = if self.shared.stepped {
            0
        } else {
            self.shared.workers
        };
        if room == 0 || state.queue.len() <= keep {
            return batch;
        }
        let mut kept = Vec::with_capacity(keep);
        while kept.len() < keep {
            let Some(job) = state.queue.pop() else { break };
            kept.push(job);
        }
        let mut passed_over = Vec::new();
        let epoch = self.shared.epoch.load(Atomic::Acquire);
        while batch.len() < room && passed_over.len() < MOST_PASSED_OVER {
            let Some(mut job) = state.queue.pop() else {
                break;
            };
            // While the camera moves the near ground is the processor's (#562): the maker answers
            // a region only when its batch is through the GPU and built, and a fast flight had
            // coarse ground under the camera. A family's key is its parent's, one level above the
            // bricks.
            if (job.near && state.moving())
                || job.region.as_ref().is_none_or(|region| {
                    region.cpu_only
                        || (region.parts.first()).is_some_and(|p| !outside.maker.takes(p.key.0 - 1))
                })
            {
                passed_over.push(job);
                continue;
            }
            if !keep_wanted(state, &mut job) {
                continue;
            }
            let (camera, bands, reach) = (state.camera, state.bands, state.reach);
            if let Some(region) = &mut job.region {
                region.parts.retain(|part| {
                    let (level, coord) = part.key;
                    let wanted = reach.class(bands, camera, level, coord).is_some();
                    if !wanted {
                        let dropped = Arrival::Dropped(part.key);
                        self.made.push(Sent {
                            ticket: part.ticket,
                            epoch,
                            arrival: dropped,
                            stamps: None,
                            urgency: 0,
                            ahead: false,
                        });
                    }
                    wanted
                });
            }
            if job.families() == 0 {
                continue;
            }
            let urgency = job.urgency_number();
            batch.push(outside.give(job, shift, epoch, urgency));
        }
        state.queue.extend(kept);
        state.queue.extend(passed_over);
        batch
    }

    /// Takes what the outside maker has finished; what it will not make goes back to the CPU at
    /// the next [`Loader::sync`].
    fn collect(&mut self) {
        let Some(outside) = &mut self.outside else {
            return;
        };
        let collected = outside.collect(&mut self.made);
        self.counts.made_outside += collected.made;
        self.counts.refused += collected.refused;
        self.counts.taken_back += collected.taken_back;
        self.outbox.extend(collected.back);
        if collected.lost {
            self.counts.lost += 1;
            self.outside = None;
            self.shared.has_maker.store(false, Atomic::Relaxed);
            eprintln!("loader: the outside maker of ground is gone; the CPU makes all of it");
        }
    }

    /// Takes the children that have been generated, at most `most` of them (and the jobs that
    /// were dropped, which are not counted). The caller holds them
    /// ([`brick_store::BrickStore::hold_children`]). Taking them in lets the workers go on.
    pub fn receive(&mut self, most: usize) -> Vec<Arrival> {
        self.assert_alive();
        self.collect();
        loop {
            match self.arrivals.try_recv() {
                Ok(sent) => self.made.push(sent),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => panic!("the ring loader's threads are gone"),
            }
        }
        let mut out = Vec::new();
        let mut counted = 0;
        let mut taken = 0;
        while counted < most {
            let Some(sent) = self.made.pop() else { break };
            taken += usize::from(sent.ahead);
            counted += usize::from(self.take_in(sent, &mut out));
        }
        if taken > 0 {
            self.shared.ahead.fetch_sub(taken, Atomic::Relaxed);
            // A worker that checked `ahead` and is about to wait must not miss this.
            drop(self.shared.lock());
            self.shared.wake.notify_all();
        }
        out
    }

    /// Takes in one arrival, to the end of `out` if it still counts. Whether it counts against
    /// what may be taken in at once: a job that was dropped or thrown away does not.
    fn take_in(&mut self, sent: Sent, out: &mut Vec<Arrival>) -> bool {
        let Sent {
            ticket,
            epoch,
            arrival,
            stamps,
            ..
        } = sent;
        // A job that was dropped is not made: its near-zero `made` would pull the
        // means down, so only what was generated is in the latency (#251).
        if let Some(stamps) = stamps.filter(|_| !matches!(arrival, Arrival::Dropped(_))) {
            self.latency.add(&stamps, Instant::now());
        }
        match arrival {
            Arrival::Children {
                key,
                bricks,
                water,
                plants,
                answers,
            } => {
                match self.requested.get(&key) {
                    Some(request) if request.ticket == ticket => {
                        let stale = epoch < request.edited;
                        self.forget_requested(key);
                        if stale {
                            // Older than an Edit under it: asked for again.
                            out.push(Arrival::Stale(key));
                            return false;
                        }
                    }
                    // Given up on, or asked for again since: held all the same, the
                    // children being what the generator makes, unless an Edit came
                    // while they were on their way.
                    _ if epoch < self.shared.epoch.load(Atomic::Acquire) => return false,
                    _ => {}
                }
                out.push(Arrival::Children {
                    key,
                    bricks,
                    water,
                    plants,
                    answers,
                });
                true
            }
            Arrival::Plant { key, brick, solid } => {
                if self.plant_requested.get(&key) == Some(&ticket) {
                    self.plant_requested.remove(&key);
                    out.push(Arrival::Plant { key, brick, solid });
                }
                true
            }
            Arrival::Dropped(key) => {
                // A brick asked for again since is not given up on by the old
                // request's end.
                if self.requested.get(&key).is_some_and(|r| r.ticket == ticket) {
                    self.forget_requested(key);
                    out.push(Arrival::Dropped(key));
                }
                false
            }
            Arrival::Stale(_) => unreachable!("made here, not by a worker"),
            Arrival::Guard {
                cell,
                bricks,
                water,
            } => {
                self.guard_asked.remove(&cell);
                out.push(Arrival::Guard {
                    cell,
                    bricks,
                    water,
                });
                true
            }
        }
    }

    /// How long the jobs that were taken in waited, by class and part, since the start (#251).
    pub fn latency(&self) -> Latency {
        self.latency
    }

    /// Bricks asked for whose children have not been received, and cells of the Guard asked for
    /// whose bricks have not: queued, being generated, or waiting to be taken in. Nothing is queued
    /// once it is zero and the scene waits for nothing.
    pub fn pending(&self) -> usize {
        self.requested.len() + self.plant_requested.len() + self.guard_asked.len()
    }

    /// Cells of the Guard asked for whose bricks have not been received (#220): part of
    /// [`Loader::pending`].
    pub fn guard_pending(&self) -> usize {
        self.guard_asked.len()
    }

    /// Whether the children of `key` are asked for and not received, or its Plant pass is
    /// (#431): what eviction keeps a unit for (see [`Loader::pending`]).
    pub fn is_requested(&self, key: Key) -> bool {
        self.requested.contains_key(&key) || self.plant_requested.contains_key(&key)
    }

    /// Bricks the workers have asked the generator for, since the start.
    pub fn generated(&self) -> u64 {
        self.shared.generated.load(Atomic::Relaxed)
    }

    /// Whether the workers are as far ahead as they may be ([`MAX_AHEAD`]): they wait for the frame
    /// thread to take in what they made. Never for a stepped loader, which has no workers to wait.
    pub fn backed_up(&self) -> bool {
        #[cfg(test)]
        if self.pretend_backed_up {
            return true;
        }
        !self.workers.is_empty() && self.shared.ahead.load(Atomic::Relaxed) >= MAX_AHEAD
    }

    /// Has [`Loader::backed_up`] say yes, for a test of what the scene thread does while it is.
    #[cfg(test)]
    pub fn pretend_backed_up(&mut self, backed_up: bool) {
        self.pretend_backed_up = backed_up;
    }

    /// What the workers have done with their time since the start, summed over them: seconds
    /// spent generating, and seconds spent waiting with jobs queued because they were
    /// [`MAX_AHEAD`] ahead, which is the frame thread's taking in being what limits the loader.
    pub fn busy(&self) -> (f64, f64) {
        let seconds = |ns: &AtomicU64| ns.load(Atomic::Relaxed) as f64 * 1e-9;
        (
            seconds(&self.shared.generating_ns),
            seconds(&self.shared.held_back_ns),
        )
    }

    /// Jobs that the workers have taken and the frame thread has not taken in.
    pub fn ahead(&self) -> usize {
        self.shared.ahead.load(Atomic::Acquire)
    }

    /// Jobs that a worker has taken and has not finished (sent the arrival of). Read it after
    /// [`Loader::ahead`]: a job that `ahead` counts is in flight from before it is counted until
    /// its arrival is sent, so zero here, read after `ahead` has reached [`MAX_AHEAD`], means the
    /// workers have stopped and will not go on until something is taken in.
    #[cfg(test)]
    pub fn in_flight(&self) -> usize {
        self.shared.working.load(Atomic::Acquire)
    }

    /// Jobs in the workers' queue, and tickets marked as given up on there.
    #[cfg(test)]
    pub fn queue_sizes(&self) -> (usize, usize) {
        let state = self.shared.lock();
        (state.queue.len(), state.cancelled.len())
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        // A worker that panicked poisoned nothing it holds (it generates outside the lock), but
        // be sure of getting the flag in.
        match self.shared.state.lock() {
            Ok(mut state) => state.shutdown = true,
            Err(poisoned) => poisoned.into_inner().shutdown = true,
        }
        self.shared.wake.notify_all();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

/// What a queue is put in order for.
#[derive(Clone, Copy)]
struct Viewpoint {
    camera: [f64; 3],
    /// Which way the player looks ([`Loader::look`]); none before it is told, and for a stepped
    /// loader.
    view: Option<[f64; 3]>,
    bands: Bands,
    reach: Reach,
}

impl Viewpoint {
    /// Whether the order for this is not the order for `then` ([`Loader::order_version`]).
    fn reorders(&self, then: &Self) -> bool {
        let moved = (0..3)
            .map(|a| (self.camera[a] - then.camera[a]).powi(2))
            .sum::<f64>()
            .sqrt();
        self.bands != then.bands
            || self.reach != then.reach
            || turned(self.view, then.view)
            || moved > reorder_distance(self.bands)
    }
}

/// How far the camera goes before the queue is put in order again.
fn reorder_distance(bands: Bands) -> f64 {
    bands.d0() / 16.0
}

/// `jobs` in order for `from` (see [`Job`]'s order): a shard of the queue, which a worker does
/// with the lock let go of.
fn reordered(mut jobs: Vec<Job>, from: Viewpoint) -> BinaryHeap<Job> {
    let at = from.reach.from(from.camera);
    for job in &mut jobs {
        place(job, &from, at);
    }
    BinaryHeap::from(jobs)
}

/// Sets what orders `job` for `from`, whose reach as the classes are made of it is `at`: for a
/// region's job, that of the most urgent of its families.
fn place(job: &mut Job, from: &Viewpoint, at: Placed) {
    let Some(batch) = &job.region else {
        let key = order_key(job);
        rank(job, key, from, at);
        return;
    };
    let lead = batch
        .parts
        .iter()
        .map(|&part| family_job(job, part, from, at))
        .max()
        .expect("a region's job has a family");
    *job = Job {
        region: job.region.take(),
        ..lead
    };
}

/// Sets what orders `job` to that of the brick `(level, coord)` for `from`.
fn rank(job: &mut Job, (level, coord): Key, from: &Viewpoint, at: Placed) {
    let Viewpoint {
        camera,
        view,
        bands,
        ..
    } = *from;
    job.distance = brick_distance(camera, level, coord);
    job.too_coarse = too_coarse(bands, level, job.distance);
    // One that nothing wants now keeps the class it had: a worker drops it.
    job.class = at.class(bands, level, coord).unwrap_or(job.class);
    job.near = near(bands, job.distance);
    job.outside = !job.near && out_of_view(view, camera, level, coord);
}

/// The family `part` of the region's job `job` as a job of its own, ranked for `from`.
fn family_job(job: &Job, part: Part, from: &Viewpoint, at: Placed) -> Job {
    let mut family = Job {
        key: part.key,
        region: None,
        ..*job
    };
    rank(&mut family, part.key, from, at);
    family
}

/// What a worker finds when it looks at the queue.
// A value that is made and matched once for each job, never kept: the job's stamps (#251) make
// the variant larger than the others, and boxing it would allocate for every job.
#[allow(clippy::large_enum_variant)]
enum Next<'a> {
    /// A job it has taken (it is counted in flight and ahead), and the camera, bands and reach to
    /// do it for.
    Job(Job, [f64; 3], Bands, Reach),
    /// A cell of the Guard it has taken (counted in flight, ahead and guarding).
    Guard(GuardJob),
    /// Nothing that it may do now: a thread waits for a change, a stepped loader stops.
    Idle(MutexGuard<'a, State>),
    Shutdown,
}

/// Starts a pass through the queue: to put it in order for where the camera is now, if `order`,
/// and to take out the jobs given up on, if that is asked ([`State::prune`]).
fn start_pass(state: &mut State, order: bool) {
    let order = order.then(|| {
        state.stale = false;
        state.ordered_for = state.camera;
        state.ordered_view = state.view;
        Viewpoint {
            camera: state.camera,
            view: state.view,
            bands: state.bands,
            reach: state.reach,
        }
    });
    let cancelled = if state.prune {
        std::mem::take(&mut state.cancelled)
    } else {
        HashSet::new()
    };
    state.prune = false;
    state.queue.mark_stale();
    state.pass = Some(Pass {
        order,
        cancelled: Arc::new(cancelled),
        out: 0,
        pieces: 0,
        busy: Duration::ZERO,
    });
}

/// One worker's part of the pass in progress: a shard of the queue gone through, with the lock let
/// go of, and put back. Ends the pass when the last is back.
fn work_on_queue<'a>(
    shared: &'a Shared,
    mut state: MutexGuard<'a, State>,
) -> MutexGuard<'a, State> {
    if state.pass.is_none() {
        return state;
    }
    let mut shards = state.queue.take_stale();
    if !shards.is_empty() {
        let pass = state.pass.as_mut().expect("there is one");
        pass.out += 1;
        pass.pieces += 1;
        let (order, cancelled) = (pass.order, Arc::clone(&pass.cancelled));
        drop(state);
        let began = Instant::now();
        let mut jobs = shards.swap_remove(0).into_vec();
        for shard in shards {
            jobs.append(&mut shard.into_vec());
        }
        let before = jobs.len();
        if !cancelled.is_empty() {
            jobs.retain_mut(|job| job.keep(|ticket| !cancelled.contains(&ticket)));
        }
        let dropped = before - jobs.len();
        let shard = match order {
            Some(from) => reordered(jobs, from),
            None => BinaryHeap::from(jobs),
        };
        let busy = began.elapsed();
        state = shared.lock();
        state.queue.put_back(shard, dropped);
        let pass = state.pass.as_mut().expect("the pass goes on");
        pass.out -= 1;
        pass.busy += busy;
        // The next job may have been in the shard.
        shared.wake.notify_all();
    }
    let pass = state.pass.as_ref().expect("the pass goes on");
    if pass.out == 0 && state.queue.stale.is_empty() {
        if pass.order.is_some() && !shared.stepped {
            let workers = u32::try_from(shared.workers).unwrap_or(u32::MAX);
            let side_by_side = workers.min(pass.pieces).max(1);
            state.rest_until = Some(Instant::now() + pass.busy * REST_AFTER_SORT / side_by_side);
        }
        state.pass = None;
    }
    state
}

/// What a worker does when it looks at the queue with `state` locked: the queue is put in order
/// again if the camera has gone far enough, and the nearest job is taken, if the frame thread is
/// not too far behind. This is the whole of a worker's deciding. A thread calls it and waits on
/// [`Next::Idle`]; a stepped loader (see [`Loader::step`]) calls it on the calling thread and stops.
///
/// While the queue is being put in order a worker does a shard of it and then takes a job, so that
/// bricks go on being made (#544), and does more of it while it has no job to take. A stepped
/// loader does all of it before a job, so that it takes its jobs in the same order every time.
fn poll<'a>(shared: &'a Shared, mut state: MutexGuard<'a, State>) -> Next<'a> {
    // Whether it has done its shard of the pass, so that a job comes next.
    let mut sorted = false;
    loop {
        if state.shutdown {
            return Next::Shutdown;
        }
        if state.pass.is_none() {
            let order = state.stale && state.rest_until.is_none_or(|at| Instant::now() >= at);
            if order || state.prune {
                start_pass(&mut state, order);
                // The others help.
                shared.wake.notify_all();
            }
        }
        if state.pass.is_some() && (!sorted || shared.stepped) {
            state = work_on_queue(shared, state);
            sorted = true;
            continue;
        }
        // No region waits for an outside maker while a worker has nothing else to do (#562). Cells
        // of the Guard are work for it only if one may start now: they can wait while the
        // Guard has all the workers it may have.
        if !shared.stepped
            && state.queue.is_empty()
            && (state.guard.is_empty()
                || !guard_may_start(
                    shared.workers,
                    shared.guarding.load(Atomic::Relaxed),
                    true,
                    state.since_guard,
                ))
            && shared.ahead.load(Atomic::Relaxed) < MAX_AHEAD
        {
            let taken = shared.lent.lock().expect("no holder panics").take_back();
            state.queue.extend(taken);
        }
        if state.queue.is_empty() && state.guard.is_empty() {
            // Whatever is left was for jobs that are gone.
            state.cancelled.clear();
        } else if shared.ahead.load(Atomic::Relaxed) < MAX_AHEAD {
            // The Guard has [`GUARD_WORKERS`] while there is other work, and all but one when
            // there is not ([`guard_may_start`]).
            if !state.guard.is_empty()
                && guard_may_start(
                    shared.workers,
                    shared.guarding.load(Atomic::Relaxed),
                    state.queue.is_empty(),
                    state.since_guard,
                )
            {
                let job = state.guard.pop_front().expect("it is not empty");
                state.since_guard = 0;
                shared.working.fetch_add(1, Atomic::AcqRel);
                shared.guarding.fetch_add(1, Atomic::AcqRel);
                shared.ahead.fetch_add(1, Atomic::AcqRel);
                return Next::Guard(job);
            }
            let Some(job) = state.queue.pop() else {
                // Only cells of the Guard are left, and the workers it may have are on them, or
                // the rest of the queue is in shards that workers have out.
                return Next::Idle(state);
            };
            let mut job = job;
            if !keep_wanted(&mut state, &mut job) {
                continue;
            }
            split_coarse(&mut state, &mut job);
            // A region's job takes no more than there is room for. Only this thread adds to
            // `ahead` while it holds the lock, so the room is at least what it reads.
            let room = MAX_AHEAD.saturating_sub(shared.ahead.load(Atomic::Relaxed));
            let kept_near = job.near && state.moving() && shared.has_maker.load(Atomic::Relaxed);
            let most = families_a_take(kept_near, shared.workers);
            split_after(&mut state, &mut job, most.min(room).max(1));
            let families = job.families();
            // By families, as `GUARD_EVERY` counts them.
            state.since_guard += families;
            // In flight before ahead, so that no one who sees the job counted in
            // `ahead` can see it not in flight (see `Loader::in_flight`).
            shared.working.fetch_add(families, Atomic::AcqRel);
            shared.ahead.fetch_add(families, Atomic::AcqRel);
            return Next::Job(job, state.camera, state.bands, state.reach);
        }
        // No job to take: there is time for more of the pass.
        if state.pass.is_some() && !state.queue.stale.is_empty() {
            sorted = false;
            continue;
        }
        return Next::Idle(state);
    }
}

/// The most families of a region's job that one of `workers` takes at a time (#562). It makes them
/// one after another, and all that it takes count against [`MAX_AHEAD`] at once.
///
/// **One of the near ground that is kept from an outside maker** (`kept_near`), so that every
/// worker that is free makes it, as with a job for each family, and not one family after another by
/// a single one. Else a worker's share of [`MAX_AHEAD`], so that some workers with whole regions
/// cannot fill it with ground not yet made while the rest stand idle. Up to eight workers that
/// share is a whole region of 64 families.
fn families_a_take(kept_near: bool, workers: usize) -> usize {
    if kept_near {
        1
    } else {
        (MAX_AHEAD / workers.max(1)).max(1)
    }
}

/// Takes out of `job`, taken from the queue, the families that have been given up on: false if
/// none is left.
fn keep_wanted(state: &mut State, job: &mut Job) -> bool {
    let State {
        cancelled, pass, ..
    } = state;
    job.keep(|ticket| {
        let given_up = pass
            .as_ref()
            .is_some_and(|pass| pass.cancelled.contains(&ticket));
        !cancelled.remove(&ticket) && !given_up
    })
}

/// Leaves `job`, a job of a coarse region, with its most urgent family, and queues the rest
/// again.
fn split_coarse(state: &mut State, job: &mut Job) {
    let coarse = job
        .region
        .as_ref()
        .is_some_and(|batch| batch.parts[0].key.0 > SPLIT_FROM_LEVEL);
    if coarse {
        split_after(state, job, 1);
    }
}

/// Leaves `job` with its `keep` most urgent families, at least one, the most urgent first, and
/// queues the rest of a region's job again, in the order they had. Urgent as the queue ranks jobs,
/// for where the camera is now: the job is ranked by its most urgent family, which may be anywhere
/// in a list that was made for where the camera was.
fn split_after(state: &mut State, job: &mut Job, keep: usize) {
    let Some(batch) = &job.region else {
        return;
    };
    if batch.parts.len() <= keep {
        return;
    }
    let from = Viewpoint {
        camera: state.camera,
        view: state.view,
        bands: state.bands,
        reach: state.reach,
    };
    let at = from.reach.from(from.camera);
    let ranked: Vec<Job> = (batch.parts.iter())
        .map(|&part| family_job(job, part, &from, at))
        .collect();
    // Only what is taken is put in order, so that with one family taken nothing is sorted under
    // the lock. The keys of a job differ, so the order is total and the choice is not chance.
    let mut order: Vec<usize> = (0..ranked.len()).collect();
    let most_urgent_first = |&a: &usize, &b: &usize| ranked[b].cmp(&ranked[a]);
    order.select_nth_unstable_by(keep, most_urgent_first);
    let (taken, left) = order.split_at_mut(keep);
    taken.sort_unstable_by(most_urgent_first);
    let lead = (left.iter().map(|&i| &ranked[i]).max())
        .expect("more than are taken")
        .clone();
    let kept: Vec<Part> = taken.iter().map(|&i| batch.parts[i]).collect();
    let mut is_taken = vec![false; ranked.len()];
    for &i in taken.iter() {
        is_taken[i] = true;
    }
    let Some(batch) = &mut job.region else {
        return;
    };
    let mut parts = std::mem::replace(&mut batch.parts, kept);
    let mut taken_in_turn = is_taken.into_iter();
    parts.retain(|_| taken_in_turn.next() == Some(false));
    let cpu_only = batch.cpu_only;
    let rest = Job {
        region: Some(Box::new(Batch {
            parts,
            cpu_only,
            rest: true,
        })),
        ..lead
    };
    state.queue.extend([rest]);
}

/// Makes the families of `job` one after another and sends each as it is made, so that none waits
/// for the rest. False if nobody is there to take them.
fn make(
    shared: &Shared,
    arrivals: &Sender<Sent>,
    job: &Job,
    camera: [f64; 3],
    bands: Bands,
    reach: Reach,
) -> bool {
    if job.region.as_ref().is_some_and(|batch| !batch.rest) {
        shared.regions_made.fetch_add(1, Atomic::Relaxed);
    }
    (0..job.families()).all(|i| {
        let part = job.part(i);
        let started = Instant::now();
        let epoch = shared.epoch.load(Atomic::Acquire);
        let arrival = generate(shared, part, job.plant, camera, bands, reach);
        let finished = Instant::now();
        shared.generating_ns.fetch_add(
            u64::try_from((finished - started).as_nanos()).unwrap_or(u64::MAX),
            Atomic::Relaxed,
        );
        let stamps = Stamps {
            class: job.class,
            asked: job.asked,
            synced: job.synced,
            started,
            finished,
        };
        let urgency = job.urgency_number();
        complete(
            shared,
            arrivals,
            Sent {
                ticket: part.ticket,
                epoch,
                arrival,
                stamps: Some(stamps),
                urgency,
                ahead: true,
            },
        )
    })
}

/// What a worker makes of one family: the children of its brick, or the news that the camera has
/// gone from it; with `plant`, a Plant pass. Runs with no lock held.
fn generate(
    shared: &Shared,
    part: Part,
    plant: bool,
    camera: [f64; 3],
    bands: Bands,
    reach: Reach,
) -> Arrival {
    let (level, coord) = part.key;
    if plant {
        // A Plant pass is never dropped: the brick is ground-only and drawn until it comes,
        // and it is made from the source, whatever the camera has done since.
        let brick = shared.source.plant_brick(level, coord);
        let solid = level > 0 && shared.source.solid_below(level, coord);
        shared.generated.fetch_add(1, Atomic::Relaxed);
        return Arrival::Plant {
            key: part.key,
            brick,
            solid,
        };
    }
    // The bands split a brick nearer than its level is used from, and the margin and the lead
    // want its children before; with the hysteresis that a brick that is split keeps (see
    // `Bands::split`), so that a job is only dropped for a brick that the camera has really
    // left.
    if reach.class(bands, camera, level, coord).is_some() {
        // The CPU maker of regions (#768), and of a family by itself.
        let making = Instant::now();
        let family = Family::make(&*shared.source, level, coord, part.held);
        if level == 1 {
            let ns = u64::try_from(making.elapsed().as_nanos()).unwrap_or(u64::MAX);
            CPU_FAMILIES.fetch_add(1, Atomic::Relaxed);
            CPU_MAKE_NS.fetch_add(ns, Atomic::Relaxed);
        }
        shared
            .generated
            .fetch_add(family.generated as u64, Atomic::Relaxed);
        Arrival::of(part.key, family)
    } else {
        Arrival::Dropped(part.key)
    }
}

/// Sends the `arrival` of the job `ticket` and ends its time in flight. False if nobody is there
/// to take it.
fn complete(shared: &Shared, arrivals: &Sender<Sent>, sent: Sent) -> bool {
    let guard = matches!(sent.arrival, Arrival::Guard { .. });
    let sent = arrivals.send(sent);
    trim_pages(shared);
    if guard {
        shared.guarding.fetch_sub(1, Atomic::Release);
    }
    shared.working.fetch_sub(1, Atomic::Release);
    sent.is_ok()
}

/// How long at least between two asks that the source give back the pages it holds to read again
/// ([`BrickSource::trim_pages`]). How much it may hold is the machine's budget, which the source
/// knows; this is only how often it is looked at.
const PAGES_TRIMMED_EVERY: Duration = Duration::from_millis(250);

/// Asks the source to trim its pages, unless it was asked less than [`PAGES_TRIMMED_EVERY`] ago or
/// another worker is asking. Runs with the queue's lock not held.
fn trim_pages(shared: &Shared) {
    let Ok(mut last) = shared.trimmed.try_lock() else {
        return;
    };
    if last.is_some_and(|at| at.elapsed() < PAGES_TRIMMED_EVERY) {
        return;
    }
    shared.source.trim_pages();
    *last = Some(Instant::now());
}

/// What a worker makes of a cell of the Guard: its bricks. Runs with no lock held.
fn guard_cell(shared: &Shared, job: GuardJob) -> Arrival {
    let bricks = shared.source.guard_cell(job.first, job.top, job.cell);
    let water = guard_water(&*shared.source, &bricks);
    Arrival::Guard {
        cell: job.cell,
        bricks,
        water,
    }
}

/// Nanoseconds since `began`.
fn nanos(began: Instant) -> u64 {
    u64::try_from(began.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

/// A worker: takes the nearest job when the frame thread is not too far behind, drops it if the
/// camera has gone from it, and generates it.
fn work(shared: &Shared, arrivals: &Sender<Sent>) {
    crate::priority::lower_current_thread();
    loop {
        let (job, camera, bands, reach) = {
            let mut state = shared.lock();
            loop {
                match poll(shared, state) {
                    Next::Job(job, camera, bands, reach) => break (job, camera, bands, reach),
                    Next::Guard(job) => {
                        let began = Instant::now();
                        let epoch = shared.epoch.load(Atomic::Acquire);
                        let arrival = guard_cell(shared, job);
                        shared
                            .generating_ns
                            .fetch_add(nanos(began), Atomic::Relaxed);
                        if !complete(shared, arrivals, Sent::guard(job.ticket, epoch, arrival)) {
                            return;
                        }
                        state = shared.lock();
                        continue;
                    }
                    Next::Shutdown => return,
                    Next::Idle(idle) => {
                        // Waiting with jobs queued is waiting for the frame thread to take in,
                        // unless it is for shards that other workers have out.
                        let held_back = idle.pass.is_none() && !idle.queue.is_empty();
                        let began = Instant::now();
                        state = shared
                            .wake
                            .wait(idle)
                            .expect("a ring loader thread panicked");
                        if held_back {
                            shared.held_back_ns.fetch_add(nanos(began), Atomic::Relaxed);
                        }
                    }
                }
            }
        };
        if !make(shared, arrivals, &job, camera, bands, reach) {
            return;
        }
    }
}

#[cfg(test)]
mod region_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn job(distance: f64, x: i32) -> Job {
        Job {
            class: Class::Drawn,
            distance,
            near: false,
            outside: false,
            too_coarse: 0,
            plant: false,
            key: (3, BrickCoord([x, 0, 0])),
            ticket: 0,
            held: 0,
            asked: Instant::now(),
            synced: Instant::now(),
            region: None,
        }
    }

    /// A job of `level` at `distance`, with its near bubble and levels too coarse worked out from
    /// `bands` as [`Loader::request`] does.
    fn job_for(bands: Bands, class: Class, level: usize, distance: f64, x: i32) -> Job {
        Job {
            class,
            distance,
            near: near(bands, distance),
            outside: false,
            too_coarse: too_coarse(bands, level, distance),
            key: (level, BrickCoord([x, 0, 0])),
            ..job(distance, x)
        }
    }

    #[test]
    fn the_nearest_job_is_taken_first_and_a_new_camera_puts_the_queue_in_order_again() {
        let mut state = State {
            queue: Queue::default(),
            camera: [0.0; 3],
            bands: Bands::with_d0(64.0),
            reach: Reach::NONE,
            synced_camera: None,
            moved_at: None,
            ordered_for: [0.0; 3],
            view: None,
            ordered_view: None,
            stale: false,
            prune: false,
            pass: None,
            rest_until: None,
            cancelled: HashSet::new(),
            shutdown: false,
            guard: VecDeque::new(),
            since_guard: 0,
            peak_queue: 0,
        };
        let jobs = [job(300.0, 30), job(10.0, 1), job(100.0, 10)];
        state.queue.extend(jobs.clone());
        let order: Vec<i32> = BinaryHeap::from(jobs.clone())
            .into_sorted_vec()
            .iter()
            .rev()
            .map(|j| j.key.1.0[0])
            .collect();
        assert_eq!(order, [1, 10, 30]);
        // The camera went to brick 30: it is now the nearest (a level 3 brick is 64 Voxels).
        state.camera = [30.0 * 64.0, 0.0, 0.0];
        let jobs = std::iter::from_fn(|| state.queue.pop()).collect();
        state.queue.extend(reordered(
            jobs,
            Viewpoint {
                camera: state.camera,
                view: None,
                bands: state.bands,
                reach: state.reach,
            },
        ));
        let nearest = state.queue.pop().unwrap();
        assert_eq!(nearest.key.1.0[0], 30);
        assert!(nearest.near, "the reorder worked out the near bubble");
        let next = state.queue.pop().unwrap();
        assert_eq!(next.key.1.0[0], 10);
        assert!(!next.near);
    }

    #[test]
    fn the_number_an_outside_maker_orders_by_follows_the_queues_order() {
        let mut jobs = Vec::new();
        for class in [Class::Prefetch, Class::Margin, Class::Drawn] {
            for (near, outside) in [(true, false), (false, false), (false, true)] {
                for too_coarse in [0, COARSE_FIRST_OVER, 3, 8, u8::MAX] {
                    for distance in [
                        0.0,
                        100.0,
                        AROUND,
                        AROUND_WIDE,
                        NEAR_VIEW - 1.0,
                        NEAR_VIEW,
                        VIEW_WIDE,
                        1e7,
                    ] {
                        jobs.push(Job {
                            class,
                            near,
                            outside,
                            too_coarse,
                            ..job(distance, jobs.len() as i32)
                        });
                    }
                }
            }
        }
        jobs.sort_by(|a, b| b.cmp(a));
        for pair in jobs.windows(2) {
            let [sooner, later] = [&pair[0], &pair[1]].map(Job::urgency_number);
            assert!(sooner <= later, "{sooner:x} after {later:x}");
        }
    }

    #[test]
    fn the_drawn_set_comes_first_then_the_margin_then_prefetch_and_by_distance_in_each() {
        let with = |class, distance, x| Job {
            class,
            ..job(distance, x)
        };
        let mut queue = BinaryHeap::from([
            with(Class::Prefetch, 1.0, 1),
            with(Class::Margin, 5.0, 2),
            with(Class::Drawn, 900.0, 3),
            with(Class::Margin, 2.0, 4),
            with(Class::Drawn, 800.0, 5),
        ]);
        let order: Vec<i32> = std::iter::from_fn(|| queue.pop())
            .map(|j| j.key.1.0[0])
            .collect();
        assert_eq!(order, [5, 3, 4, 2, 1]);
    }

    #[test]
    fn a_coarser_far_brick_comes_before_a_finer_near_one_in_the_same_class() {
        let with = |too_coarse, distance, x| Job {
            too_coarse,
            ..job(distance, x)
        };
        // 7 levels too coarse, 3 km out, against 1 level too coarse at 260 m (past NEAR_VIEW):
        // 0.05 m a Voxel.
        let mut queue = BinaryHeap::from([with(1, 260.0 * 20.0, 1), with(7, 3_000.0 * 20.0, 2)]);
        assert_eq!(queue.pop().unwrap().key.1.0[0], 2);
        assert_eq!(queue.pop().unwrap().key.1.0[0], 1);
    }

    #[test]
    fn equal_levels_too_coarse_fall_back_to_nearest_first_then_the_key() {
        let with = |distance, x| job(distance, x);
        let mut queue = BinaryHeap::from([with(300.0, 30), with(10.0, 10), with(10.0, 1)]);
        let order: Vec<i32> = std::iter::from_fn(|| queue.pop())
            .map(|j| j.key.1.0[0])
            .collect();
        assert_eq!(order, [1, 10, 30]);
    }

    #[test]
    fn the_cold_fill_ground_in_the_near_bubble_comes_before_the_guard_ring() {
        // With the real bands (d0 = 51.4 m, 1 028 Voxels), a level-1 brick at 20 m is in the near
        // bubble and 1 level too coarse, and a Guard-level-13 brick 3 km out is level 5's, 8 levels
        // too coarse and outside the bubble. The bubble's ground goes first (#459).
        let bands = Bands::standard(1.0);
        let ground = job_for(bands, Class::Drawn, 1, 20.0 * 20.0, 1);
        let guard = job_for(bands, Class::Drawn, 13, 3_000.0 * 20.0, 2);
        assert_eq!(bands.level_at(ground.distance, LEVELS - 1), 0);
        assert_eq!(ground.too_coarse, 1);
        assert!(ground.near);
        assert_eq!(bands.level_at(guard.distance, LEVELS - 1), 5);
        assert_eq!(guard.too_coarse, 8);
        assert!(!guard.near);
        let mut queue = BinaryHeap::from([guard, ground]);
        assert_eq!(queue.pop().unwrap().key.0, 1);
        assert_eq!(queue.pop().unwrap().key.0, 13);
    }

    #[test]
    fn the_guard_ring_still_comes_before_a_one_level_too_coarse_brick_outside_the_bubble() {
        let bands = Bands::standard(1.0);
        // 600 m is in level 3's band (floor(3) is 411 m, floor(4) is 823 m): a level-4 brick
        // there is 1 level too coarse and outside the bubble, and the Guard-level brick 3 km out
        // is 8 levels too coarse. Outside the bubble #440's coarse-to-fine order stands (#459).
        let finer = job_for(bands, Class::Drawn, 4, 600.0 * 20.0, 1);
        let guard = job_for(bands, Class::Drawn, 13, 3_000.0 * 20.0, 2);
        assert_eq!(bands.level_at(finer.distance, LEVELS - 1), 3);
        assert_eq!(finer.too_coarse, 1);
        assert!(!finer.near);
        assert!(!guard.near);
        let mut queue = BinaryHeap::from([finer, guard]);
        assert_eq!(queue.pop().unwrap().key.0, 13);
        assert_eq!(queue.pop().unwrap().key.0, 4);
    }

    #[test]
    fn a_far_brick_past_the_limit_too_coarse_does_not_wait_behind_the_level_two_band() {
        // The low end's bands (bias 1.95): `floor(2)` is 105 m, `floor(3)` 211 m. A level-3 brick
        // at 205 m (past NEAR_VIEW) is 1 level too coarse, in the level-2 band; a level-11 brick of
        // the far ring at 2 km is 5 levels too coarse, and comes before it. Ground in the near
        // bubble (10 m) comes before both (#459).
        let bands = Bands::standard(1.95);
        let ground = job_for(bands, Class::Drawn, 1, 10.0 * 20.0, 1);
        let middle = job_for(bands, Class::Drawn, 3, 205.0 * 20.0, 2);
        let far = job_for(bands, Class::Drawn, 11, 2_000.0 * 20.0, 3);
        assert_eq!(bands.level_at(ground.distance, LEVELS - 1), 0);
        assert_eq!(bands.level_at(middle.distance, LEVELS - 1), 2);
        assert_eq!(middle.too_coarse, 1);
        assert_eq!(far.too_coarse, COARSE_FIRST_OVER + 1);
        assert!(ground.near && !middle.near && !far.near);
        let mut queue = BinaryHeap::from([middle, far, ground]);
        let order: Vec<i32> = std::iter::from_fn(|| queue.pop())
            .map(|j| j.key.1.0[0])
            .collect();
        assert_eq!(order, [1, 3, 2]);
    }

    #[test]
    fn ground_within_the_limit_of_its_band_comes_nearest_first_outside_the_bubble() {
        // With the real bands, 300 m is level 2's and 2 km level 5's. A level-3 brick at 300 m
        // (1 level too coarse) comes before a level-9 brick at 2 km (4 too coarse), so the middle
        // distance does not wait for the far ring to come within a level (#544); a level-10 brick
        // at 2 km (5 too coarse) is still refined first.
        let bands = Bands::standard(1.0);
        let middle = job_for(bands, Class::Drawn, 3, 300.0 * 20.0, 1);
        let within = job_for(bands, Class::Drawn, 9, 2_000.0 * 20.0, 2);
        let over = job_for(bands, Class::Drawn, 10, 2_000.0 * 20.0, 3);
        assert_eq!(
            (middle.too_coarse, within.too_coarse, over.too_coarse),
            (1, COARSE_FIRST_OVER, COARSE_FIRST_OVER + 1)
        );
        assert!(!middle.near && !within.near && !over.near);
        let mut queue = BinaryHeap::from([within, middle, over]);
        let order: Vec<i32> = std::iter::from_fn(|| queue.pop())
            .map(|j| j.key.1.0[0])
            .collect();
        assert_eq!(order, [3, 1, 2]);
    }

    #[test]
    fn near_bubble_jobs_come_before_coarser_far_jobs_and_by_distance_in_each_class() {
        let with = |too_coarse, near, distance, x| Job {
            too_coarse,
            near,
            ..job(distance, x)
        };
        let mut queue = BinaryHeap::from([
            with(7, false, 60_000.0, 1),
            with(1, true, 1_200.0, 2),
            with(1, true, 800.0, 3),
            with(2, false, 4_000.0, 4),
        ]);
        let order: Vec<i32> = std::iter::from_fn(|| queue.pop())
            .map(|j| j.key.1.0[0])
            .collect();
        // The bubble's jobs first, nearest first, whatever the far jobs' levels too coarse; then
        // the ones outside it, coarsest first, then nearest.
        assert_eq!(order, [3, 2, 1, 4]);
    }

    #[test]
    fn the_near_bubble_is_a_share_of_the_bands_and_follows_the_speed_and_the_profile() {
        let rest = Bands::standard(1.0);
        let fast = rest.speed_scaled(1.0);
        let low_end = Bands::standard(3.0);
        assert!(low_end.d0() < rest.d0());
        for bands in [rest, fast, low_end, bands()] {
            let edge = bands.scaled_d0() * NEAR_SHARE;
            assert!(near(bands, 0.0));
            assert!(near(bands, edge - 1.0));
            assert!(!near(bands, edge));
            assert_eq!(bands.level_at(edge, LEVELS - 1), 0, "well inside level 0");
        }
        // 25.7 m at rest, half of it one level of speed on.
        let edge = rest.scaled_d0() * NEAR_SHARE;
        assert!((edge / 20.0 - 25.7).abs() < 0.1);
        let between = 1.5 * fast.scaled_d0() * NEAR_SHARE;
        assert!(near(rest, between) && !near(fast, between));
        // The far view's larger Voxels leave it as it was, even from where the bubble ends.
        let far = rest.coarser_past(edge, 2.0);
        assert!(far.floor(2) < rest.floor(2));
        assert!(near(far, edge - 1.0) && !near(far, edge));
    }

    #[test]
    fn the_far_view_does_not_wait_for_the_ground_just_past_the_near_bubble() {
        // #544: at 210 m, just past NEAR_VIEW, a level-3 brick is 1 level too coarse, and a
        // level-12 brick at 3 km is 7.
        let bands = Bands::standard(1.0);
        let feet = job_for(bands, Class::Drawn, 1, 10.0 * 20.0, 1);
        let ground = job_for(bands, Class::Drawn, 3, 210.0 * 20.0, 2);
        assert_eq!(ground.too_coarse, 1);
        let far = job_for(bands, Class::Drawn, 12, 3_000.0 * 20.0, 3);
        let mut queue = BinaryHeap::from([ground, far, feet]);
        let order: Vec<i32> = std::iter::from_fn(|| queue.pop())
            .map(|j| j.key.1.0[0])
            .collect();
        assert_eq!(order, [1, 3, 2]);
    }

    #[test]
    fn ground_between_100_and_200_m_does_not_wait_for_the_far_field() {
        // #551: a brick 150 m out is only a few levels too coarse, so it came after every brick
        // and tree pass anywhere that was more than that.
        let bands = Bands::standard(1.0);
        let near = job_for(bands, Class::Drawn, 1, 90.0 * 20.0, 1);
        let ring = job_for(bands, Class::Drawn, 3, 150.0 * 20.0, 2);
        let far = job_for(bands, Class::Drawn, 12, 3_000.0 * 20.0, 3);
        let trees = Job {
            plant: true,
            ..job_for(bands, Class::Drawn, 9, 1_000.0 * 20.0, 4)
        };
        assert!(ring.too_coarse <= COARSE_FIRST_OVER);
        assert!(far.too_coarse > trees.too_coarse && trees.too_coarse > COARSE_FIRST_OVER);
        let mut queue = BinaryHeap::from([trees, far, ring, near]);
        let order: Vec<i32> = std::iter::from_fn(|| queue.pop())
            .map(|j| j.key.1.0[0])
            .collect();
        assert_eq!(order, [1, 2, 3, 4]);
    }

    #[test]
    fn ground_close_behind_waits_only_for_the_view_to_200_m_and_what_is_far_too_coarse_in_it() {
        // The camera looks along +x. A brick 40 m behind it was made after every brick in the
        // view cone anywhere: it stood coarse for as long as the world was filling (#562).
        let bands = Bands::standard(1.0);
        let at = |level: usize, metres: f64, x: u64| {
            // The brick of `level` whose middle is `metres` along x, known by `x` in `ticket`.
            let size = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
            let coord = (metres * VOXELS_PER_METRE / size).floor() as i32;
            Job {
                key: (level, BrickCoord([coord, 0, 0])),
                ticket: x,
                ..job(0.0, 0)
            }
        };
        let jobs = vec![
            at(5, 900.0, 8),     // ahead, past VIEW_WIDE, about at its level
            at(11, -3_000.0, 7), // behind, far too coarse
            at(1, -80.0, 6),     // behind, not close
            at(3, 300.0, 5),     // ahead, past NEAR_VIEW, about at its level
            at(1, -40.0, 4),     // close behind
            at(11, 3_000.0, 3),  // ahead, far too coarse
            at(3, 150.0, 2),     // ahead, within NEAR_VIEW
            at(1, 10.0, 1),      // in the near bubble
        ];
        let mut queue = reordered(
            jobs,
            Viewpoint {
                camera: [0.0; 3],
                view: Some([1.0, 0.0, 0.0]),
                bands,
                reach: Reach::NONE,
            },
        );
        let order: Vec<u64> = std::iter::from_fn(|| queue.pop())
            .map(|j| j.ticket)
            .collect();
        assert_eq!(order, [1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn a_walking_camera_does_not_keep_the_ground_close_behind_waiting() {
        // What is far too coarse in view goes ahead of the ground close behind. That is the
        // backlog of the fill: walking on asks for bricks that are at most one level too coarse
        // (`walking_asks_for_nothing_far_too_coarse` holds that), which go after it, however
        // fast they come. Here two come for each job taken.
        let bands = Bands::standard(1.0);
        let at = |level: usize, metres: f64, ticket: u64, z: i32| {
            let size = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
            let coord = (metres * VOXELS_PER_METRE / size).floor() as i32;
            Job {
                key: (level, BrickCoord([coord, 0, z])),
                ticket,
                ..job(0.0, 0)
            }
        };
        const BACKLOG: u64 = 30;
        const BEHIND: u64 = 10;
        // The backlog, 3 km and more ahead, and the ground 30 m to 48 m behind.
        let mut jobs: Vec<Job> = (0..BACKLOG)
            .map(|i| at(11, 3_000.0 + 820.0 * (i / 6) as f64, i, (i % 6) as i32 - 3))
            .collect();
        jobs.extend((0..BEHIND).map(|i| at(1, -30.0 - 2.0 * i as f64, 100 + i, 0)));
        let mut queue = BinaryHeap::from(jobs);
        let (mut taken, mut behind) = (0, 0);
        while behind < BEHIND {
            // 6 m/s, a job taken every 10 ms.
            let camera = 0.06 * taken as f64;
            for i in 0..2 {
                // A level 3 brick in view at 450 m, where level 3 is about what is wanted.
                let z = (taken * 2 + i) as i32 % 64 - 32;
                queue.push(at(3, camera + 450.0, 1_000 + taken * 2 + i, z));
            }
            queue = reordered(
                queue.into_vec(),
                Viewpoint {
                    camera: [camera * VOXELS_PER_METRE, 0.0, 0.0],
                    view: Some([1.0, 0.0, 0.0]),
                    bands,
                    reach: Reach::NONE,
                },
            );
            let job = queue.pop().expect("the queue has jobs");
            behind += u64::from((100..1_000).contains(&job.ticket));
            taken += 1;
            assert!(
                taken <= BACKLOG + BEHIND,
                "{behind} of {BEHIND} behind taken"
            );
        }
    }

    #[test]
    fn turning_and_stepping_back_do_not_keep_the_far_ground_waiting() {
        // Only ground within 50 m goes ahead of the far ground because it is close behind, and
        // that is a set made once: however often the camera turns, a far brick waits for no more
        // jobs than there are near ones.
        let bands = Bands::standard(1.0);
        let at = |level: usize, metres: f64, ticket: u64| {
            let size = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
            let coord = (metres * VOXELS_PER_METRE / size).floor() as i32;
            Job {
                key: (level, BrickCoord([coord, 0, 0])),
                ticket,
                ..job(0.0, 0)
            }
        };
        // Ten near bricks ahead and ten behind, and one far brick each way.
        let near = 20;
        let mut jobs: Vec<Job> = (0..near)
            .map(|i| {
                let side = if i % 2 == 0 { 1.0 } else { -1.0 };
                at(1, side * (5.0 + 2.0 * i as f64), i as u64)
            })
            .collect();
        jobs.push(at(11, 3_000.0, 100));
        jobs.push(at(11, -3_000.0, 101));
        let mut turns = 0;
        let mut first_far = None;
        let mut queue = BinaryHeap::from(jobs);
        while !queue.is_empty() {
            let way = if turns % 2 == 0 { 1.0 } else { -1.0 };
            queue = reordered(
                queue.into_vec(),
                Viewpoint {
                    camera: [way * VOXELS_PER_METRE, 0.0, 0.0],
                    view: Some([way, 0.0, 0.0]),
                    bands,
                    reach: Reach::NONE,
                },
            );
            let taken = queue.pop().expect("the queue has jobs");
            if taken.ticket >= 100 {
                first_far.get_or_insert(turns);
            }
            turns += 1;
        }
        assert!(
            first_far.is_some_and(|jobs_before| jobs_before <= near),
            "{first_far:?} jobs before the first far brick"
        );
    }

    #[test]
    fn a_plant_pass_near_its_level_waits_only_for_the_ground_nearer_than_it() {
        let with = |too_coarse, near, plant, distance, x| Job {
            too_coarse,
            near,
            plant,
            ..job(distance, x)
        };
        let mut queue = BinaryHeap::from([
            with(1, true, true, 1.0, 1),
            with(1, true, false, 9.0, 2),
            with(5, false, true, 5_000.0, 3),
            with(5, false, false, 9_000.0, 4),
            with(1, false, true, 6_000.0, 5),
            with(1, false, false, 6_000.0, 6),
            with(1, false, false, 7_000.0, 7),
        ]);
        let order: Vec<i32> = std::iter::from_fn(|| queue.pop())
            .map(|j| j.key.1.0[0])
            .collect();
        // In the bubble and far too coarse, the ground first; else by distance, ground first in a tie.
        assert_eq!(order, [2, 1, 4, 3, 6, 5, 7]);
    }

    #[test]
    fn a_steady_walk_where_every_drawn_job_is_one_level_too_coarse_keeps_its_order() {
        let with = |distance, x| Job {
            too_coarse: 1,
            near: near(bands(), distance),
            outside: false,
            ..job(distance, x)
        };
        let mut queue = BinaryHeap::from([
            with(900.0, 3),
            with(800.0, 5),
            with(800.0, 2),
            with(1.0, 1),
            with(100.0, 4),
        ]);
        let order: Vec<i32> = std::iter::from_fn(|| queue.pop())
            .map(|j| j.key.1.0[0])
            .collect();
        // All one level too coarse, so bubble or not the order is nearest first, and a smaller key
        // first for a tie, as the old key gave (#430, #459).
        assert_eq!(order, [1, 4, 2, 5, 3]);
    }

    #[test]
    fn the_loader_output_is_the_same_at_1_4_and_all_threads() {
        let all = machine::threads();
        let run = || {
            let source = Arc::new(Counting::default());
            let bands = Bands::standard(1.0);
            let mut loader = Loader::stepped_for(source.clone(), [0.0; 3], bands, 3);
            let mut keys: Vec<Key> = near_the_origin().into_iter().take(60).collect();
            // A level-1 brick at 60 m and coarser bricks, outside the bubble.
            for (level, x) in [(1, 75), (5, 1), (9, 1), (13, 1)] {
                keys.push((level, BrickCoord([x, 0, 0])));
            }
            // 80 m ahead and behind, for the middle step (#587) when the view turns.
            keys.extend([100, -101].map(|x| (1, BrickCoord([x, 0, 0]))));
            loader.request(&BrickStore::new(), keys, [0.0; 3]);
            // A stepped loader takes no notice of `look`, so the view is set as it would set it.
            loader.view = Some(looking(0.0));
            let mut digest = Vec::new();
            let drain = |loader: &mut Loader, digest: &mut Vec<u64>| {
                for arrival in loader.receive(usize::MAX) {
                    match arrival {
                        Arrival::Stale(_) => unreachable!("no Edit was made"),
                        Arrival::Children {
                            key,
                            bricks,
                            water,
                            plants,
                            ..
                        } => {
                            digest.push(0);
                            digest.push(key.0 as u64);
                            digest.extend(key.1.0.into_iter().map(|b| b as u32 as u64));
                            digest.push(bricks.len() as u64);
                            digest.push(water.len() as u64);
                            digest.push(plants.len() as u64);
                        }
                        Arrival::Dropped(key) => {
                            digest.push(1);
                            digest.push(key.0 as u64);
                            digest.extend(key.1.0.into_iter().map(|b| b as u32 as u64));
                        }
                        Arrival::Plant { key, .. } => {
                            digest.push(2);
                            digest.push(key.0 as u64);
                            digest.extend(key.1.0.into_iter().map(|b| b as u32 as u64));
                        }
                        Arrival::Guard { .. } => panic!("no Guard was asked for"),
                    }
                }
            };
            loader.sync([0.0; 3], bands);
            loader.step(20);
            drain(&mut loader, &mut digest);
            // The camera moves, and the queue is put in order again by `reordered` (which works
            // out the near bubble again).
            loader.sync([60.0 * 20.0, 0.0, 0.0], bands);
            loader.step(20);
            drain(&mut loader, &mut digest);
            // And turns round.
            loader.view = Some(looking(180.0));
            loader.sync([60.0 * 20.0, 0.0, 0.0], bands);
            while loader.step(256) > 0 {}
            drain(&mut loader, &mut digest);
            let mut hash = 0xcbf2_9ce4_8422_2325u64;
            for word in digest {
                hash ^= word;
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            (hash, source.made.load(Atomic::Relaxed), loader.generated())
        };
        let first = machine::with_cores(1, run);
        for cores in machine::thread_counts([4, all]) {
            assert_eq!(machine::with_cores(cores, run), first, "{cores} threads");
        }
        assert!(first.1 > 0, "the loader made bricks");
    }

    /// A loader that rests between sorts as one with threads does, and has no threads.
    fn loader_without_its_threads(jobs: usize) -> Loader {
        loader_of_jobs(jobs, false)
    }

    /// [`loader_without_its_threads`] that may ask by region (#768).
    fn loader_of_jobs(jobs: usize, by_region: bool) -> Loader {
        let source = Arc::new(Counting::default());
        let (shared, _, arrivals) = Loader::parts(source, [0.0; 3], bands(), 2, false);
        let mut loader = Loader::with(shared, arrivals, Vec::new(), bands());
        loader.set_region_jobs(by_region);
        loader.request(&BrickStore::new(), keys_of_jobs(jobs, by_region), [0.0; 3]);
        loader.sync([0.0; 3], bands());
        loader
    }

    /// The families in each of [`keys_of_jobs`]' jobs by region.
    const A_REGION: usize = 2;

    /// Keys near the origin that make `jobs` jobs: a key each, or by region [`A_REGION`] of each
    /// of as many regions.
    fn keys_of_jobs(jobs: usize, by_region: bool) -> Vec<Key> {
        if !by_region {
            return near_the_origin().into_iter().take(jobs).collect();
        }
        let mut regions = regions_of(near_the_origin());
        regions.retain(|keys| keys.len() >= A_REGION);
        assert!(regions.len() >= jobs, "{} regions", regions.len());
        regions
            .into_iter()
            .take(jobs)
            .flat_map(|keys| keys.into_iter().take(A_REGION))
            .collect()
    }

    /// `keys` by the region whose job makes each, the regions in the order of their first key and
    /// the keys of one in the order given.
    fn regions_of(keys: Vec<Key>) -> Vec<Vec<Key>> {
        let mut regions: Vec<Vec<Key>> = Vec::new();
        let mut at = HashMap::new();
        for (level, coord) in keys {
            let region = Region::of_family(level, coord, intake::JOB_REGION_SHIFT + 1);
            let i = *at.entry(region).or_insert_with(|| {
                regions.push(Vec::new());
                regions.len() - 1
            });
            regions[i].push((level, coord));
        }
        regions
    }

    #[test]
    fn the_workers_take_other_jobs_while_a_shard_is_out_to_be_put_in_order() {
        let loader = loader_without_its_threads(8);
        let shared = loader.shared.clone();
        // Another worker has the only shard out, the camera has moved again, and a job has come.
        let _out = {
            let mut state = shared.lock();
            start_pass(&mut state, true);
            state.pass.as_mut().expect("just started").out = 1;
            let out = state.queue.take_stale();
            state.queue.extend([Job {
                ticket: 1000,
                ..job(5.0, 1000)
            }]);
            state.stale = true;
            out
        };
        let Next::Job(job, ..) = poll(&shared, shared.lock()) else {
            panic!("the job that came is there to take");
        };
        assert_eq!(job.ticket, 1000);
        // The rest are out: there is nothing to do but wait for them.
        assert!(matches!(poll(&shared, shared.lock()), Next::Idle(_)));
        let state = shared.lock();
        assert!(state.pass.is_some(), "the pass is the other worker's");
        assert_eq!(state.queue.len(), 8);
    }

    /// Jobs of different tickets, keys and distances, in no order.
    fn many_jobs(n: usize) -> Vec<Job> {
        (0..n)
            .map(|i| {
                // 2 654 435 761 is prime, so this visits every distance below n once.
                let distance = (i as u64 * 2_654_435_761 % n as u64) as f64;
                Job {
                    ticket: i as u64,
                    ..job(distance, i as i32)
                }
            })
            .collect()
    }

    #[test]
    fn the_shards_give_the_jobs_in_the_order_one_heap_would() {
        let jobs = many_jobs(3 * SHARD + 100);
        let (first, later) = jobs.split_at(2 * SHARD + 50);
        let mut queue = Queue::default();
        let mut heap = BinaryHeap::new();
        queue.extend(first.iter().cloned());
        heap.extend(first.iter().cloned());
        let tickets = |jobs: &[Option<Job>]| -> Vec<u64> {
            jobs.iter().flatten().map(|j| j.ticket).collect()
        };
        let pop = |queue: &mut Queue, n: usize| -> Vec<Option<Job>> {
            (0..n).map(|_| queue.pop()).collect()
        };
        let from_heap = |heap: &mut BinaryHeap<Job>, n: usize| -> Vec<Option<Job>> {
            (0..n).map(|_| heap.pop()).collect()
        };
        assert_eq!(
            tickets(&pop(&mut queue, 500)),
            tickets(&from_heap(&mut heap, 500))
        );
        // Jobs that come between pops, and then a pass that leaves every shard as it was.
        queue.extend(later.iter().cloned());
        heap.extend(later.iter().cloned());
        queue.mark_stale();
        assert_eq!(
            tickets(&pop(&mut queue, 500)),
            tickets(&from_heap(&mut heap, 500))
        );
        loop {
            let shards = queue.take_stale();
            if shards.is_empty() {
                break;
            }
            let joined: Vec<Job> = shards.into_iter().flat_map(BinaryHeap::into_vec).collect();
            assert!(joined.len() <= SHARD);
            queue.put_back(BinaryHeap::from(joined), 0);
        }
        assert_eq!(queue.len(), heap.len());
        let n = heap.len();
        assert_eq!(
            tickets(&pop(&mut queue, n)),
            tickets(&from_heap(&mut heap, n))
        );
        assert!(queue.is_empty() && queue.pop().is_none());
    }

    /// Workers put a queue of several shards in order again and again, and take jobs given up on
    /// out of it, while they run it: every job that was not given up on is run once.
    #[test]
    fn no_job_is_lost_or_run_twice_while_the_queue_is_put_in_order_and_pruned() {
        for by_region in [false, true] {
            let a_job: i32 = if by_region { 3 } else { 1 };
            let count = a_job * 3 * SHARD as i32;
            let key = |x: i32| {
                let coord = if by_region {
                    // Three in each region, which is four of these bricks a side.
                    [4 * (x / 3 % 256) + x % 3, 0, 4 * (x / 768)]
                } else {
                    [x % 256, 0, x / 256]
                };
                (1, BrickCoord(coord))
            };
            let workers = 4;
            let (shared, sender, arrivals) = Loader::parts(
                Arc::new(Counting::default()),
                [0.0; 3],
                bands(),
                workers,
                false,
            );
            let mut loader = Loader::with(shared.clone(), arrivals, Vec::new(), bands());
            loader.set_region_jobs(by_region);
            loader.request(&BrickStore::new(), (0..count).map(key), [0.0; 3]);
            loader.sync([0.0; 3], bands());
            let asked = shared.lock().queue.len();
            // By region there are three families a job, so that no room for work is a whole number
            // of jobs and some are split.
            assert_eq!(asked, (count / a_job) as usize);
            // Given up on before any worker: enough to have them pruned.
            let given_up: HashSet<Key> = (0..count).step_by(3).map(key).collect();
            loader.cancel(given_up.iter().copied());
            loader.sync([0.0; 3], bands());
            assert!(shared.lock().prune);
            let mut run: HashMap<Key, u32> = HashMap::new();
            /// Stops the workers when the test is over, or has failed: the scope waits for them.
            struct Stop<'a>(&'a Shared);
            impl Drop for Stop<'_> {
                fn drop(&mut self) {
                    self.0.lock().shutdown = true;
                    self.0.wake.notify_all();
                }
            }
            std::thread::scope(|scope| {
                let _stop = Stop(&shared);
                for _ in 0..workers {
                    let (shared, sender) = (shared.clone(), sender.clone());
                    scope.spawn(move || work(&shared, &sender));
                }
                let began = Instant::now();
                let mut frame = 0.0;
                loop {
                    // Further than a sixteenth of d0 each frame, to and fro, so that the queue is
                    // stale all the time and no brick is left behind.
                    frame += 1.0;
                    let camera = [8.0 * f64::from(frame as u32 % 2), 0.0, 0.0];
                    loader.sync(camera, bands());
                    for arrival in loader.receive(usize::MAX) {
                        let key = match arrival {
                            Arrival::Children { key, .. } | Arrival::Dropped(key) => key,
                            _ => panic!("no Plant or Guard was asked for"),
                        };
                        *run.entry(key).or_default() += 1;
                    }
                    let state = shared.lock();
                    if state.queue.is_empty() && state.pass.is_none() && loader.in_flight() == 0 {
                        break;
                    }
                    drop(state);
                    assert!(began.elapsed().as_secs() < 120, "the queue does not empty");
                    std::thread::sleep(Duration::from_millis(1));
                }
                for arrival in loader.receive(usize::MAX) {
                    if let Arrival::Children { key, .. } | Arrival::Dropped(key) = arrival {
                        *run.entry(key).or_default() += 1;
                    }
                }
            });
            for x in 0..count {
                let key = key(x);
                let expected = u32::from(!given_up.contains(&key));
                assert_eq!(run.get(&key).copied().unwrap_or(0), expected, "{key:?}");
            }
        }
    }

    #[test]
    fn a_camera_that_moves_every_frame_still_gets_jobs_run_and_no_sort_after_every_sort() {
        for by_region in [false, true] {
            let loader = loader_of_jobs(32, by_region);
            let shared = loader.shared.clone();
            // Just sorted: however often the camera moves, the workers take jobs and do not sort.
            shared.lock().rest_until = Some(Instant::now() + Duration::from_secs(3600));
            for frame in 1..=8 {
                let camera = [f64::from(frame) * 1000.0, 0.0, 0.0];
                {
                    let mut state = shared.lock();
                    state.camera = camera;
                    state.stale = true;
                }
                assert!(matches!(poll(&shared, shared.lock()), Next::Job(..)));
                assert_eq!(shared.lock().ordered_for, [0.0; 3], "no sort yet");
            }
            // Rested: the next poll sorts for where the camera is now, takes a job, and rests again.
            shared.lock().rest_until = Some(Instant::now());
            let before = shared.lock().queue.len();
            assert!(matches!(poll(&shared, shared.lock()), Next::Job(..)));
            let state = shared.lock();
            assert_eq!(state.ordered_for, [8000.0, 0.0, 0.0]);
            assert!(!state.stale && state.pass.is_none() && state.rest_until.is_some());
            assert_eq!(state.queue.len(), before - 1, "the sort loses no job");
        }
    }

    #[test]
    fn a_margin_or_prefetch_job_never_comes_before_a_drawn_job() {
        let with = |class, too_coarse, distance, x| Job {
            class,
            too_coarse,
            ..job(distance, x)
        };
        let mut queue = BinaryHeap::from([
            with(Class::Prefetch, 13, 1.0, 1),
            with(Class::Margin, 12, 2.0, 2),
            with(Class::Drawn, COARSE_FIRST_OVER + 1, 9_000.0, 3),
            with(Class::Margin, 11, 3.0, 4),
            with(Class::Drawn, 0, 8_000.0, 5),
            with(Class::Prefetch, 10, 4.0, 6),
        ]);
        let order: Vec<i32> = std::iter::from_fn(|| queue.pop())
            .map(|j| j.key.1.0[0])
            .collect();
        assert_eq!(order, [3, 5, 2, 4, 1, 6]);
    }

    #[test]
    fn the_levels_too_coarse_is_a_whole_clamped_level_count_from_the_bands() {
        // d0 = 64 Voxels: level 3 owns [512, 1024), level 5 [2048, 4096), level 0 [0, 128).
        let bands = bands();
        assert_eq!(too_coarse(bands, 3, 600.0), 0);
        assert_eq!(too_coarse(bands, 3, 400.0), 1);
        assert_eq!(too_coarse(bands, 13, 60_000.0), 4);
        // With the real d0 (51.4 m), a Guard-level 13 brick 3 km out is level 5's: 8 too coarse.
        let standard = Bands::standard(1.0);
        assert_eq!(standard.level_at(60_000.0, LEVELS - 1), 5);
        assert_eq!(too_coarse(standard, 13, 60_000.0), 8);
        // Clamped at 0 for a brick finer than its band's level.
        assert_eq!(too_coarse(bands, 1, 400.0), 0);
    }

    #[test]
    fn a_job_is_classed_by_who_wants_it_and_the_queue_follows_the_reach() {
        use render::lod::Margins;
        // d0 of 64: a level 1 brick splits under 128 away.
        let mut loader = new_loader(Arc::new(Counting::default()));
        loader.set_reach(Reach {
            margins: Margins {
                radial: 1.25,
                vertical: 0.0,
            },
            ahead: [None; 2],
            horizon: None,
            under: None,
        });
        loader.sync([0.0; 3], bands());
        // 8 Voxels a brick at level 0; level 1 bricks are 16 across: x = 4 is 64 away, 9 is 144.
        let near = (1, BrickCoord([4, 0, 0]));
        let margin = (1, BrickCoord([9, 0, 0]));
        loader.request(&BrickStore::new(), [margin, near], [0.0; 3]);
        let classes: HashMap<Key, Class> = loader.outbox.iter().map(|j| (j.key, j.class)).collect();
        assert_eq!(classes[&near], Class::Drawn);
        assert_eq!(classes[&margin], Class::Margin);
    }

    #[test]
    fn a_job_that_only_the_lead_wants_is_prefetch_not_drawn() {
        let mut loader = new_loader(Arc::new(Counting::default()));
        // 8 Voxels a brick at level 0; level 1 bricks are 16 across: x = 40 is 640 away, past
        // the bands for the camera at the origin, and 2 away from the lead.
        let far = (1, BrickCoord([40, 0, 0]));
        loader.set_reach(Reach {
            margins: render::lod::Margins::NONE,
            ahead: [Some([650.0, 0.0, 0.0]), None],
            horizon: None,
            under: None,
        });
        loader.request(&BrickStore::new(), [far], [0.0; 3]);
        assert_eq!(loader.outbox[0].class, Class::Prefetch);
    }

    #[test]
    fn a_stepped_loader_makes_the_bricks_of_its_queue_in_the_queue_order_on_the_calling_thread() {
        for by_region in [false, true] {
            let source = Arc::new(Counting::default());
            let mut loader = Loader::stepped(source.clone(), [0.0; 3], bands());
            loader.set_region_jobs(by_region);
            let mut keys = near_the_origin();
            // The order the queue is documented to have: in the near bubble nearest first, outside it
            // coarsest first down to `COARSE_FIRST_OVER` levels and nearest first from there, and the
            // key for a tie.
            keys.sort_by(|a, b| {
                let order = |&(l, c): &Key| {
                    let d = brick_distance([0.0; 3], l, c);
                    let near = near(bands(), d);
                    let over = too_coarse(bands(), l, d).saturating_sub(COARSE_FIRST_OVER);
                    (near, if near { 0 } else { over }, d)
                };
                let (a_order, b_order) = (order(a), order(b));
                b_order
                    .0
                    .cmp(&a_order.0)
                    .then_with(|| b_order.1.cmp(&a_order.1))
                    .then_with(|| a_order.2.total_cmp(&b_order.2))
                    .then_with(|| a.cmp(b))
            });
            loader.request(&BrickStore::new(), keys.iter().copied(), [0.0; 3]);
            // Nothing is made until it is stepped: there are no threads to make it.
            loader.sync([0.0; 3], bands());
            assert_eq!(source.made.load(Atomic::Relaxed), 0);
            // By region, a job makes the whole of the most urgent brick's region, in the same
            // order, and a step ends with a job.
            let mut made = 100;
            if by_region {
                let regions = regions_of(keys);
                made = 0;
                for region in &regions {
                    if made >= 100 {
                        break;
                    }
                    made += region.len();
                }
                keys = regions.concat();
            }
            assert_eq!(loader.step(100), made);
            assert_eq!(source.made.load(Atomic::Relaxed), made * 8);
            let got: Vec<Key> = loader
                .receive(1000)
                .into_iter()
                .map(|arrival| match arrival {
                    Arrival::Children { key, .. } => key,
                    Arrival::Dropped(key) => panic!("{key:?} was dropped"),
                    Arrival::Stale(_) => unreachable!("no Edit was made"),
                    Arrival::Guard { .. } => panic!("no Guard was asked for"),
                    Arrival::Plant { .. } => panic!("no Plant was asked for"),
                })
                .collect();
            assert_eq!(got, keys[..made]);
        }
    }

    fn cell(x: i32) -> BrickCoord {
        BrickCoord([x, 0, 0])
    }

    #[test]
    fn the_cells_of_the_guard_come_in_the_order_asked_once_each_and_before_the_queues_jobs() {
        let source = Arc::new(Counting::default());
        let mut loader = new_loader(source.clone());
        let keys = near_the_origin();
        loader.request(&BrickStore::new(), keys.iter().copied().take(5), [0.0; 3]);
        loader.request_guard(11, 13, [cell(7), cell(3), cell(5)]);
        // A cell asked for again is not made twice.
        loader.request_guard(11, 13, [cell(3), cell(9)]);
        assert_eq!(loader.guard_pending(), 4);
        assert_eq!(loader.pending(), 9, "the cells are pending work too");
        loader.sync([0.0; 3], bands());
        assert_eq!(loader.step(100), 9);
        let got = loader.receive(100);
        let cells: Vec<BrickCoord> = got
            .iter()
            .take(4)
            .map(|arrival| match arrival {
                Arrival::Guard { cell, bricks, .. } => {
                    assert_eq!(bricks.len(), 1, "the source's answer is passed on");
                    *cell
                }
                _ => panic!("a job of the queue came before the Guard"),
            })
            .collect();
        assert_eq!(cells, [cell(7), cell(3), cell(5), cell(9)]);
        assert_eq!(got.len(), 9);
        assert_eq!(source.cells.load(Atomic::Relaxed), 4);
        assert_eq!((loader.guard_pending(), loader.pending()), (0, 0));
    }

    #[test]
    fn the_guard_has_two_workers_while_there_is_other_work_and_never_the_last_one() {
        // (workers, guarding, queue is empty, jobs since a cell) -> may a worker take a cell?
        for (workers, guarding, empty, since, may) in [
            // 6 workers (8 cores): 2 beside the queue, 5 when it is empty.
            (6, 0, false, 0, true),
            (6, 1, false, 0, true),
            (6, 2, false, 0, false),
            (6, 4, true, 0, true),
            (6, 5, true, 0, false),
            // 3 workers: 2 beside the queue, and one free with it empty.
            (3, 1, false, 0, true),
            (3, 2, false, 0, false),
            (3, 2, true, 0, false),
            // 2 workers (4 cores): one beside the queue, which keeps the other, and one with it
            // empty.
            (2, 0, false, 0, true),
            (2, 1, false, 0, false),
            (2, 1, false, 1000, false),
            (2, 0, true, 0, true),
            (2, 1, true, 0, false),
            // A single worker: a cell in GUARD_EVERY jobs beside the queue, all when it is empty.
            (1, 0, false, 0, false),
            (1, 0, false, GUARD_EVERY - 1, false),
            (1, 0, false, GUARD_EVERY, true),
            (1, 0, true, 0, true),
            (1, 1, true, 0, false),
        ] {
            assert_eq!(
                guard_may_start(workers, guarding, empty, since),
                may,
                "{workers} workers, {guarding} on cells, queue empty {empty}, {since} jobs since"
            );
        }
    }

    #[test]
    fn the_guard_gets_its_share_beside_the_queue_and_a_single_worker_a_cell_now_and_then() {
        for by_region in [false, true] {
            let keys = keys_of_jobs(40, by_region);
            let a_job = if by_region { A_REGION } else { 1 };
            let loader_for = |workers: usize| {
                let mut loader =
                    Loader::stepped_for(Arc::new(Counting::default()), [0.0; 3], bands(), workers);
                loader.set_region_jobs(by_region);
                loader.request(&BrickStore::new(), keys.iter().copied(), [0.0; 3]);
                loader.request_guard(11, 13, (0..4).map(cell));
                loader.sync([0.0; 3], bands());
                loader
            };
            // Three workers: the Guard has two. With them on cells, the next takes the queue's nearest.
            let loader = loader_for(3);
            let shared = loader.shared.clone();
            shared.guarding.store(GUARD_WORKERS, Atomic::Relaxed);
            assert!(matches!(poll(&shared, shared.lock()), Next::Job(..)));
            // Under its share, it is the Guard's.
            shared.guarding.store(GUARD_WORKERS - 1, Atomic::Relaxed);
            assert!(
                matches!(poll(&shared, shared.lock()), Next::Guard(job) if job.cell == cell(0))
            );
            // With nothing else queued the Guard has all but one of the workers.
            shared.lock().queue.clear();
            shared.guarding.store(GUARD_WORKERS - 1, Atomic::Relaxed);
            assert!(
                matches!(poll(&shared, shared.lock()), Next::Guard(job) if job.cell == cell(1))
            );
            shared.guarding.store(GUARD_WORKERS, Atomic::Relaxed);
            assert!(matches!(poll(&shared, shared.lock()), Next::Idle(_)));
            // Two workers (four cores): one, whatever is asked, beside the queue.
            let loader = loader_for(2);
            let shared = loader.shared.clone();
            shared.guarding.store(1, Atomic::Relaxed);
            assert!(matches!(poll(&shared, shared.lock()), Next::Job(..)));
            // One worker: the queue's jobs, and a cell after GUARD_EVERY of their families.
            let loader = loader_for(1);
            let shared = loader.shared.clone();
            for _ in 0..GUARD_EVERY.div_ceil(a_job) {
                assert!(matches!(poll(&shared, shared.lock()), Next::Job(..)));
            }
            assert!(
                matches!(poll(&shared, shared.lock()), Next::Guard(job) if job.cell == cell(0))
            );
            assert!(matches!(poll(&shared, shared.lock()), Next::Job(..)));
            // It does the lot of the cells when the queue is empty.
            shared.lock().queue.clear();
            shared.guarding.store(0, Atomic::Relaxed);
            assert!(
                matches!(poll(&shared, shared.lock()), Next::Guard(job) if job.cell == cell(1))
            );
        }
    }

    #[test]
    fn a_guard_that_is_made_costs_the_queue_nothing_whatever_the_workers() {
        // The cells of the Guard are made in the first seconds, and what is streamed after (a
        // flight at 2 m, #220) must go as it did before there was a Guard: every poll is the
        // queue's nearest job of the most urgent class, never a cell and never idle, whatever the
        // workers and the cells' count of `guarding`.
        let keys = near_the_origin();
        for workers in [1, 2, 3, 6] {
            let mut loader =
                Loader::stepped_for(Arc::new(Counting::default()), [0.0; 3], bands(), workers);
            loader.request(&BrickStore::new(), keys.iter().copied().take(200), [0.0; 3]);
            loader.sync([0.0; 3], bands());
            let shared = loader.shared.clone();
            let expected = shared.lock().queue.in_order();
            assert!(!expected.is_empty());
            for (n, job) in expected.iter().enumerate() {
                shared.guarding.store(n % (workers + 1), Atomic::Relaxed);
                match poll(&shared, shared.lock()) {
                    Next::Job(taken, ..) => {
                        assert_eq!(taken.key, job.key, "{workers} workers, the {n}th job");
                    }
                    Next::Guard(_) => panic!("{workers} workers: a cell with no Guard"),
                    _ => panic!(
                        "{workers} workers: idle with {} jobs queued",
                        expected.len() - n
                    ),
                }
            }
        }
    }

    #[test]
    fn a_loader_has_two_fewer_workers_than_cores_and_at_least_one() {
        assert_eq!(workers_for(8), 6);
        assert_eq!(workers_for(3), 1);
        assert_eq!(workers_for(2), 1);
        assert_eq!(workers_for(1), 1);
        assert_eq!(workers_for(32), 30);
    }

    #[test]
    fn the_guard_has_two_workers_up_to_six_and_a_third_of_more() {
        for (workers, share) in [(1, 2), (2, 2), (6, 2), (8, 2), (9, 3), (14, 4), (30, 10)] {
            assert_eq!(guard_share(workers), share, "{workers} workers");
        }
        // Beside the queue on 14 workers, four are on cells and the fifth waits.
        assert!(guard_may_start(14, 3, false, 0));
        assert!(!guard_may_start(14, 4, false, 0));
    }

    impl Queue {
        fn clear(&mut self) {
            *self = Self::default();
        }

        /// The jobs, the next one first.
        fn in_order(&self) -> Vec<Job> {
            let mut jobs: Vec<Job> = self
                .shards
                .iter()
                .chain(&self.stale)
                .flat_map(|shard| shard.iter().cloned())
                .collect();
            jobs.sort_unstable_by(|a, b| b.cmp(a));
            jobs
        }
    }

    /// Solid bricks from any level, counting what it was asked for.
    #[derive(Debug, Default)]
    struct Counting {
        made: AtomicUsize,
        cells: AtomicUsize,
        trims: AtomicUsize,
    }

    impl BrickSource for Counting {
        fn trim_pages(&self) {
            self.trims.fetch_add(1, Atomic::Relaxed);
        }

        fn brick(&self, _: usize, _: BrickCoord) -> Brick {
            self.made.fetch_add(1, Atomic::Relaxed);
            Brick::solid(brick_store::Material(1))
        }

        /// One brick, at the first level, for the cell.
        fn guard_cell(
            &self,
            first: usize,
            _: usize,
            cell: BrickCoord,
        ) -> Vec<(usize, BrickCoord, Brick, bool)> {
            self.cells.fetch_add(1, Atomic::Relaxed);
            vec![(first, cell, Brick::solid(brick_store::Material(1)), true)]
        }

        /// A river entry for a brick at an even x, none for the others (#366).
        fn water(&self, _: usize, coord: BrickCoord, _: &Brick) -> Option<WaterEntry> {
            (coord.0[0] % 2 == 0).then(|| river([coord.0[1] as i8, coord.0[2] as i8]))
        }
    }

    #[test]
    fn the_source_is_asked_to_trim_its_pages_as_jobs_finish_and_not_at_each_of_them() {
        let source = Arc::new(Counting::default());
        let mut loader = new_loader(source.clone());
        loader.request(&BrickStore::new(), [(3, BrickCoord([0, 0, 0]))], [0.0; 3]);
        loader.sync([0.0; 3], bands());
        assert_eq!(source.trims.load(Atomic::Relaxed), 0);
        let began = Instant::now();
        loader.request_guard(11, 13, [cell(2), cell(3)]);
        loader.sync([0.0; 3], bands());
        assert_eq!(loader.step(100), 3);
        let trims = source.trims.load(Atomic::Relaxed);
        // Asked at the first job that finished, and then at most once in each interval since.
        let most = 1 + began.elapsed().as_nanos() / PAGES_TRIMMED_EVERY.as_nanos();
        assert!(trims >= 1 && (trims as u128) <= most, "{trims} of {most}");
    }

    fn river(flow: [i8; 2]) -> WaterEntry {
        WaterEntry::new([0.0, 1.0, 0.0], flow, 3, WaterEntry::RIVER)
    }

    #[test]
    fn the_workers_work_out_the_water_entries_of_what_they_make_and_send_them_with_it() {
        let source = Arc::new(Counting::default());
        let mut loader = new_loader(source);
        loader.request(&BrickStore::new(), [(3, BrickCoord([0, 0, 0]))], [0.0; 3]);
        loader.request_guard(11, 13, [cell(2), cell(3)]);
        loader.sync([0.0; 3], bands());
        loader.step(100);
        let mut children = 0;
        let mut cells = Vec::new();
        for arrival in loader.receive(100) {
            match arrival {
                Arrival::Children { bricks, water, .. } => {
                    // The 8 children of the brick of level 3, at x of 0 and 1: the 4 at x = 0.
                    assert_eq!(bricks.len(), 8);
                    let mut want: Vec<_> = bricks
                        .iter()
                        .filter(|(c, ..)| c.0[0] % 2 == 0)
                        .map(|(c, ..)| (*c, river([c.0[1] as i8, c.0[2] as i8])))
                        .collect();
                    want.sort_by_key(|(c, _)| c.0);
                    let mut got = water;
                    got.sort_by_key(|(c, _)| c.0);
                    assert_eq!((got.len(), got), (4, want));
                    children += 1;
                }
                Arrival::Guard { cell, water, .. } => cells.push((cell, water.len())),
                Arrival::Dropped(key) => panic!("{key:?} was dropped"),
                Arrival::Stale(_) => unreachable!("no Edit was made"),
                Arrival::Plant { .. } => panic!("no Plant was asked for"),
            }
        }
        assert_eq!(children, 1);
        // The cell at x = 2 has its brick's entry, the one at x = 3 has none.
        assert_eq!(cells, [(cell(2), 1), (cell(3), 0)]);
    }

    fn bands() -> Bands {
        Bands::with_d0(64.0)
    }

    /// A way to look, `degrees` off +x towards +z.
    fn looking(degrees: f64) -> [f64; 3] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        [cos, 0.0, sin]
    }

    #[test]
    fn the_view_cone_holds_the_frame_and_the_bricks_about_the_camera() {
        let camera = [4.0; 3];
        // A level 0 brick 10 000 Voxels away, `degrees` off the way the camera looks.
        let at = |degrees: f64| {
            let to = looking(degrees).map(|c| ((c * 10_000.0) / 8.0).floor() as i32);
            out_of_view(Some(looking(0.0)), camera, 0, BrickCoord(to))
        };
        assert!(!at(0.0));
        // The corners of a 16:9 frame, and a turn of less than VIEW_TURN further.
        assert!(!at(55.0));
        assert!(!at(-69.0));
        assert!(at(72.0));
        assert!(at(-90.0));
        assert!(at(180.0));
        // A brick about the camera, and one behind it that is big enough to reach into the cone.
        assert!(!out_of_view(
            Some(looking(0.0)),
            camera,
            5,
            BrickCoord([0; 3])
        ));
        assert!(!out_of_view(
            Some(looking(0.0)),
            camera,
            10,
            BrickCoord([-1, 0, 0])
        ));
        // Nothing is out of a view that nothing has said.
        assert!(!out_of_view(None, camera, 0, BrickCoord([-1000, 0, 0])));
    }

    #[test]
    fn what_is_looked_at_comes_first_but_after_the_near_bubble_and_the_coarse_ground() {
        let bands = Bands::standard(1.0);
        let camera = [4.0; 3];
        // The near bubble ends 26 m out.
        let jobs = [
            // Behind, in the near bubble.
            (1, BrickCoord([-2, 0, 0])),
            // Behind, far too coarse: level 9 is drawn 205 m out, where about level 1 is wanted.
            (9, BrickCoord([-2, 0, 0])),
            // Behind, at about its level, 211 m out (past NEAR_VIEW).
            (4, BrickCoord([-34, 0, 0])),
            // Ahead and farther, at about its level.
            (4, BrickCoord([48, 0, 0])),
        ];
        let order = |view| {
            let jobs = jobs
                .into_iter()
                .enumerate()
                .map(|(ticket, key)| Job {
                    key,
                    ticket: ticket as u64,
                    ..job(0.0, 0)
                })
                .collect();
            let from = Viewpoint {
                camera,
                view,
                bands,
                reach: Reach::NONE,
            };
            let mut queue = reordered(jobs, from);
            std::iter::from_fn(|| queue.pop())
                .map(|job| job.ticket)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(None), [0, 1, 2, 3]);
        // Far too coarse but behind, past 100 m: it waits for the view to 400 m (#562).
        assert_eq!(order(Some(looking(0.0))), [0, 3, 1, 2]);
        assert_eq!(order(Some(looking(180.0))), [0, 1, 2, 3]);
    }

    #[test]
    fn what_is_in_view_within_200_m_comes_after_the_bubble_and_follows_the_view() {
        // #587, #551. Ground and a Plant pass, at rest on the default bands: the bubble ends 26 m out.
        let bands = Bands::standard(1.0);
        let jobs = [
            // 0: behind, at the camera's feet.
            (false, (1, BrickCoord([-13, 0, 0]))),
            // 1: behind, 60 m.
            (false, (1, BrickCoord([-76, 0, 0]))),
            // 2: ahead, 80 m.
            (false, (1, BrickCoord([100, 0, 0]))),
            // 3: ahead, the trees of the ground 50 m out.
            (true, (0, BrickCoord([125, 0, 0]))),
            // 4: ahead, 150 m.
            (false, (1, BrickCoord([190, 0, 0]))),
            // 5: ahead, 3 km and far too coarse.
            (false, (12, BrickCoord([2, 0, 0]))),
            // 6: ahead, 250 m, at about its level.
            (false, (2, BrickCoord([156, 0, 0]))),
        ];
        let order = |view| {
            let jobs = jobs
                .into_iter()
                .enumerate()
                .map(|(ticket, (plant, key))| Job {
                    plant,
                    key,
                    ticket: ticket as u64,
                    ..job(0.0, 0)
                })
                .collect();
            let from = Viewpoint {
                camera: [0.0; 3],
                view: Some(view),
                bands,
                reach: Reach::NONE,
            };
            let mut queue = reordered(jobs, from);
            std::iter::from_fn(|| queue.pop())
                .map(|job| job.ticket)
                .collect::<Vec<_>>()
        };
        // The bubble, though behind; then the ground and trees in view within 200 m, nearest
        // first; then what is far too coarse in view; then the rest of the view, and the ground
        // behind within 100 m.
        assert_eq!(order(looking(0.0)), [0, 3, 2, 4, 5, 6, 1]);
        // Turned round: what is in view now, the trees close behind, the ground behind within
        // 100 m, and then what is farther, the far too coarse first.
        assert_eq!(order(looking(180.0)), [0, 1, 3, 2, 5, 4, 6]);
    }

    #[test]
    fn a_turn_past_the_margin_of_the_cone_puts_the_queue_in_order_again_and_a_small_one_does_not() {
        let mut loader = loader_without_its_threads(8);
        let shared = loader.shared.clone();
        let mut look = |degrees: f64| {
            loader.look(looking(degrees));
            loader.sync([0.0; 3], bands());
            let stale = shared.lock().stale;
            if stale {
                // A worker puts it in order, and rests no longer.
                shared.lock().rest_until = None;
                assert!(matches!(poll(&shared, shared.lock()), Next::Job(..)));
            }
            stale
        };
        assert!(look(0.0), "the first way looked");
        assert!(!look(0.0));
        assert!(!look(10.0));
        assert!(!look(-10.0));
        assert!(look(20.0));
        assert!(!look(10.0));
        assert!(look(180.0));
    }

    #[test]
    fn a_stepped_loader_takes_no_notice_of_the_way_looked() {
        let mut loader = Loader::stepped(Arc::new(Counting::default()), [0.0; 3], bands());
        loader.look(looking(0.0));
        loader.request(&BrickStore::new(), near_the_origin(), [0.0; 3]);
        loader.sync([0.0; 3], bands());
        assert_eq!(loader.view, None);
        assert_ne!(loader.shared.lock().queue.len(), 0);
    }

    /// The bricks of level 3 within the band that splits them (512 Voxels) of the origin: 4096 of
    /// them, a brick being 64 Voxels across at level 3.
    fn near_the_origin() -> Vec<Key> {
        let mut keys = Vec::new();
        for x in -8..8 {
            for y in -8..8 {
                for z in -8..8 {
                    keys.push((3, BrickCoord([x, y, z])));
                }
            }
        }
        keys.sort_by(|a, b| {
            let d = |&(l, c): &Key| brick_distance([0.0; 3], l, c);
            d(a).total_cmp(&d(b))
        });
        // Those whose boxes are inside the band, with room to spare.
        keys.retain(|&(l, c)| bands().split(l, brick_distance([0.0; 3], l, c), Some(true)));
        keys
    }

    /// A loader with no threads, whose jobs the test does with [`Loader::step`].
    fn new_loader(source: Arc<dyn BrickSource>) -> Loader {
        Loader::stepped(source, [0.0; 3], bands())
    }

    /// Hands the workers' jobs over and does them until the loader will take no more: it has taken
    /// `n` jobs (it takes no more than [`MAX_AHEAD`] before something is taken in).
    fn run_ahead(loader: &mut Loader, n: usize) {
        loader.sync([0.0; 3], bands());
        loader.step(usize::MAX);
        assert!(loader.ahead() >= n, "{} of {n} taken", loader.ahead());
    }

    /// The most steps a test takes before it says that something never came.
    const MOST_STEPS: usize = 10_000;

    /// Children generated before an Edit under them are not taken in (#144): they are asked for
    /// again. Those generated after it, though asked for before, are.
    #[test]
    fn children_made_before_an_edit_under_them_are_asked_for_again() {
        let mut loader = new_loader(Arc::new(Counting::default()));
        let store = BrickStore::new();
        let keys = near_the_origin();
        let under = keys[0];
        // A brick of level 0 under it, and a request that is not over that brick.
        let edited = BrickCoord(under.1.0.map(|c| c << under.0));
        let beside = *keys
            .iter()
            .find(|&&(level, coord)| BrickCoord(edited.0.map(|c| c >> level)) != coord)
            .unwrap();
        let ask = |loader: &mut Loader, keys: &[Key]| {
            loader.request(&store, keys.iter().copied(), [0.0; 3]);
            loader.sync([0.0; 3], bands());
        };
        let came = |loader: &mut Loader| -> Vec<(Key, bool)> {
            let arrivals = loader.receive(usize::MAX);
            let mut came: Vec<_> = arrivals
                .into_iter()
                .map(|arrival| match arrival {
                    Arrival::Children { key, .. } => (key, true),
                    Arrival::Stale(key) => (key, false),
                    _ => unreachable!("only children were asked for"),
                })
                .collect();
            came.sort_unstable();
            came
        };

        ask(&mut loader, &[under, beside]);
        loader.step(usize::MAX);
        loader.edited(&[edited], 14);
        let mut want = [(under, false), (beside, true)];
        want.sort_unstable();
        assert_eq!(came(&mut loader), want);
        assert_eq!(loader.pending(), 0);

        ask(&mut loader, &[under]);
        loader.step(usize::MAX);
        assert_eq!(came(&mut loader), [(under, true)]);

        // Queued when the Edit comes, and generated after it: it is not thrown away.
        ask(&mut loader, &[under]);
        loader.edited(&[edited], 14);
        loader.step(usize::MAX);
        assert_eq!(came(&mut loader), [(under, true)]);
    }

    #[test]
    fn the_workers_go_no_further_ahead_than_what_the_frame_thread_has_taken_in() {
        for by_region in [false, true] {
            let source = Arc::new(Counting::default());
            let mut loader = new_loader(source.clone());
            loader.set_region_jobs(by_region);
            let keys = near_the_origin();
            assert!(keys.len() > 3 * MAX_AHEAD, "{}", keys.len());
            loader.request(&BrickStore::new(), keys.iter().copied(), [0.0; 3]);
            run_ahead(&mut loader, MAX_AHEAD);
            assert_eq!(loader.ahead(), MAX_AHEAD);
            assert_eq!(source.made.load(Atomic::Relaxed), MAX_AHEAD * 8);
            // Taking some in lets the workers go on, by as many.
            let taken = loader.receive(100).len();
            assert_eq!(taken, 100);
            run_ahead(&mut loader, MAX_AHEAD);
            assert_eq!(loader.ahead(), MAX_AHEAD);
            assert_eq!(source.made.load(Atomic::Relaxed), (MAX_AHEAD + 100) * 8);
        }
    }

    #[test]
    fn a_stepped_loader_is_never_backed_up_and_a_threaded_one_is_at_its_most_ahead() {
        // Stepped: as far ahead as it may be, and still no workers to wait.
        let source = Arc::new(Counting::default());
        let mut loader = new_loader(source.clone());
        loader.request(
            &BrickStore::new(),
            near_the_origin().iter().copied(),
            [0.0; 3],
        );
        run_ahead(&mut loader, MAX_AHEAD);
        assert_eq!(loader.ahead(), MAX_AHEAD);
        assert!(!loader.backed_up());
        // Threaded: held back once MAX_AHEAD are taken and none received, and let go by receiving.
        let mut loader = Loader::new(source, [0.0; 3], bands(), 2);
        assert!(!loader.backed_up());
        loader.request(
            &BrickStore::new(),
            near_the_origin().iter().copied(),
            [0.0; 3],
        );
        loader.sync([0.0; 3], bands());
        let mut waited = 0;
        while !loader.backed_up() {
            std::thread::sleep(std::time::Duration::from_millis(1));
            waited += 1;
            assert!(waited < 10_000, "never backed up: {}", loader.ahead());
        }
        // The last jobs taken may still be in the making, on a busy machine.
        while loader.in_flight() > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
            waited += 1;
            assert!(waited < 10_000, "a job never finished");
        }
        // The workers waited with jobs queued, and what they waited is counted when they are
        // woken, which taking in does.
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(loader.busy().0 > 0.0, "nothing was generated");
        assert_eq!(loader.busy().1, 0.0, "counted before they were woken");
        assert!(
            !loader.receive(MAX_AHEAD).is_empty(),
            "nothing came to be received"
        );
        let mut waited = 0;
        while loader.busy().1 == 0.0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
            waited += 1;
            assert!(waited < 10_000, "the wait was never counted");
        }
    }

    #[test]
    fn a_brick_wanted_newly_and_near_is_not_queued_behind_the_far_ones_asked_for_before() {
        for by_region in [false, true] {
            let source = Arc::new(Counting::default());
            let mut loader = new_loader(source.clone());
            loader.set_region_jobs(by_region);
            let mut keys = near_the_origin();
            let newly = keys.remove(0);
            loader.request(&BrickStore::new(), keys.iter().copied(), [0.0; 3]);
            run_ahead(&mut loader, MAX_AHEAD);
            // Now the nearest brick of all is wanted. It is behind what the workers took already, and
            // nothing else.
            loader.request(&BrickStore::new(), [newly], [0.0; 3]);
            let mut seen = 0;
            let mut steps = 0;
            let at = 'found: loop {
                loader.sync([0.0; 3], bands());
                loader.step(16);
                for arrival in loader.receive(16) {
                    if matches!(&arrival, Arrival::Children { key, .. } if *key == newly) {
                        break 'found seen;
                    }
                    seen += 1;
                }
                steps += 1;
                assert!(steps < MOST_STEPS, "never came");
            };
            assert!(at < MAX_AHEAD + 32, "it was number {at}");
            // The far ones are still queued: not everything was generated.
            assert!(
                source.made.load(Atomic::Relaxed) < keys.len() * 4,
                "{}",
                source.made.load(Atomic::Relaxed)
            );
        }
    }

    #[test]
    fn a_jobs_time_is_sorted_into_its_parts_and_bins_by_class_and_a_path_is_the_difference() {
        let began = Instant::now();
        let at = |ms: u64| began + Duration::from_millis(ms);
        let stamps = |class| Stamps {
            class,
            asked: at(0),
            synced: at(3),
            started: at(13),
            finished: at(14),
        };
        let mut before = Latency::default();
        before.add(&stamps(Class::Prefetch), at(20));
        let mut latency = before;
        // A drawn job: 3 ms in the outbox, 10 queued, 1 made, 120 in the channel: 134 in all.
        latency.add(&stamps(Class::Drawn), at(134));
        latency.add(&stamps(Class::Drawn), at(15));
        let drawn = 2;
        assert_eq!(latency.jobs(drawn), 2);
        assert_eq!(latency.jobs(0), 1, "the prefetch job is another class");
        // Of the two, outbox 3 ms is in the 5 ms bin both times; queued 10 ms in the 10 ms bin.
        assert_eq!(latency.bins[drawn][0][3], 2);
        assert_eq!(latency.bins[drawn][1][4], 2);
        // The channel: 120 ms is in the bin of 250, and 1 ms in the bin of 1.
        assert_eq!(latency.bins[drawn][3][8], 1);
        assert_eq!(latency.bins[drawn][3][1], 1);
        assert_eq!(latency.over_100_ms(drawn, 3), 1);
        assert_eq!(latency.over_100_ms(drawn, 2), 0);
        assert!((latency.mean_ms(drawn, 4) - 74.5).abs() < 1e-9);
        // The 99th percentile of two is the larger: the upper bound of its bin.
        assert_eq!(latency.p99_ms(drawn, 3), 250.0);
        assert_eq!(latency.p99_ms(drawn, 2), 1.0);
        // A path is what was counted in it.
        let path = latency.since(&before);
        assert_eq!(path.jobs(drawn), 2);
        assert_eq!(path.jobs(0), 0);
        assert_eq!(Latency::default().p99_ms(drawn, 0), 0.0);
    }

    #[test]
    fn the_loader_times_the_jobs_it_takes_in_by_their_class() {
        let source = Arc::new(Counting::default());
        let mut loader = new_loader(source);
        let keys = near_the_origin();
        loader.request(&BrickStore::new(), keys.iter().take(40).copied(), [0.0; 3]);
        loader.sync([0.0; 3], bands());
        loader.step(usize::MAX);
        let mut taken = 0;
        while taken < 40 {
            let arrivals = loader.receive(16);
            assert!(!arrivals.is_empty(), "{taken} of 40");
            taken += arrivals.len();
        }
        let latency = loader.latency();
        // Asked for with the bands splitting them: the class of what is drawn.
        assert_eq!(latency.jobs(2), 40);
        assert_eq!(latency.jobs(1) + latency.jobs(0), 0);
        assert!(latency.mean_ms(2, 4) >= latency.mean_ms(2, 2));
    }

    /// Rock under y = 0 that it proves solid there, counting what it was asked for.
    #[derive(Debug, Default)]
    struct Ground {
        made: AtomicUsize,
    }

    impl BrickSource for Ground {
        fn brick(&self, _: usize, _: BrickCoord) -> Brick {
            self.made.fetch_add(1, Atomic::Relaxed);
            Brick::solid(brick_store::Material(1))
        }
        fn solid_below(&self, _: usize, coord: BrickCoord) -> bool {
            coord.0[1] < 0
        }
    }

    #[test]
    fn a_job_generates_only_the_children_that_can_be_drawn_and_counts_those() {
        let source = Arc::new(Ground::default());
        let mut loader = new_loader(source.clone());
        // Its children are at y = -2 and -1: the four below are buried, the four at -1 have a brick
        // above them that is not known to be solid.
        let key = (3, BrickCoord([0, -1, 0]));
        loader.request(&BrickStore::new(), [key], [0.0; 3]);
        loader.sync([0.0; 3], bands());
        assert_eq!(loader.step(1), 1);
        let Some(Arrival::Children { bricks, .. }) = loader.receive(1).pop() else {
            panic!("its children did not come");
        };
        assert_eq!(bricks.len(), 4);
        assert!(bricks.iter().all(|(c, _, _)| c.0[1] == -1));
        assert_eq!(source.made.load(Atomic::Relaxed), 4);
        assert_eq!(loader.generated(), 4);
    }

    #[test]
    fn a_job_that_was_given_up_on_is_not_generated() {
        let source = Arc::new(Counting::default());
        let mut loader = new_loader(source.clone());
        let keys = near_the_origin();
        loader.request(&BrickStore::new(), keys.iter().copied(), [0.0; 3]);
        run_ahead(&mut loader, MAX_AHEAD);
        // The farthest hundred are given up on: some while they wait for the next sync, some
        // after.
        let gone: Vec<Key> = keys[keys.len() - 100..].to_vec();
        loader.cancel(gone[..50].iter().copied());
        loader.sync([0.0; 3], bands());
        loader.cancel(gone[50..].iter().copied());
        assert_eq!(loader.pending(), keys.len() - 100);
        let mut arrived = HashSet::new();
        let mut steps = 0;
        while loader.pending() > 0 || arrived.len() < keys.len() - 100 {
            loader.sync([0.0; 3], bands());
            loader.step(256);
            for arrival in loader.receive(256) {
                if let Arrival::Children { key, .. } = arrival {
                    arrived.insert(key);
                }
            }
            steps += 1;
            assert!(steps < MOST_STEPS, "{} came", arrived.len());
        }
        assert!(gone.iter().all(|key| !arrived.contains(key)));
        assert_eq!(
            source.made.load(Atomic::Relaxed),
            (keys.len() - 100) * 8,
            "nothing was generated for them"
        );
    }

    #[test]
    fn a_late_drop_does_not_undo_a_brick_that_was_asked_for_again() {
        let source = Arc::new(Counting::default());
        let mut loader = new_loader(source);
        let key = (5, BrickCoord([5000, 0, 0]));
        let far = [1.0e6, 0.0, 0.0];
        // The camera is far from it: the worker drops the job, and the drop waits to be taken.
        loader.request(&BrickStore::new(), [key], far);
        loader.sync(far, bands());
        assert_eq!(loader.step(1), 1);
        assert_eq!(loader.ahead(), 1, "the drop is made, and waits to be taken");
        // The scene gave up on it, wanted it again, and the camera came back.
        loader.cancel([key]);
        let near = [5000.0 * 256.0, 0.0, 0.0];
        loader.request(&BrickStore::new(), [key], near);
        loader.sync(near, bands());
        let mut dropped = 0;
        let mut children = 0;
        let mut steps = 0;
        while children == 0 {
            loader.sync(near, bands());
            loader.step(8);
            for arrival in loader.receive(8) {
                match arrival {
                    Arrival::Dropped(_) => dropped += 1,
                    Arrival::Stale(_) => unreachable!("no Edit was made"),
                    Arrival::Children { .. } => children += 1,
                    Arrival::Guard { .. } => panic!("no Guard was asked for"),
                    Arrival::Plant { .. } => panic!("no Plant was asked for"),
                }
            }
            steps += 1;
            assert!(steps < MOST_STEPS);
        }
        assert_eq!(dropped, 0, "the old request's drop was not reported");
        assert_eq!(loader.pending(), 0);
    }

    /// A source whose level-7 bricks are made in two passes (#431): their ground is air, and one
    /// child of every level-8 brick has Plants.
    #[derive(Debug, Default)]
    struct PlantSource {
        ground: AtomicUsize,
        planted: AtomicUsize,
    }

    impl BrickSource for PlantSource {
        fn brick(&self, _: usize, _: BrickCoord) -> Brick {
            Brick::solid(brick_store::Material(3))
        }
        fn two_pass(&self, level: usize) -> bool {
            level == 7
        }
        fn ground_brick(&self, _: usize, _: BrickCoord) -> Brick {
            self.ground.fetch_add(1, Atomic::Relaxed);
            Brick::AIR
        }
        fn has_plants(&self, level: usize, coord: BrickCoord, _: &Brick) -> bool {
            level == 7 && coord == BrickCoord([0, 0, 0])
        }
        fn plant_brick(&self, _: usize, _: BrickCoord) -> Brick {
            self.planted.fetch_add(1, Atomic::Relaxed);
            Brick::solid(brick_store::Material(3))
        }
    }

    #[test]
    fn a_plant_job_ranks_after_the_ground_jobs_of_its_class_and_levels_too_coarse() {
        let ground = Job {
            too_coarse: COARSE_FIRST_OVER + 2,
            ..job(10_000.0, 0)
        };
        // 250 m against 500 m: both past NEAR_VIEW.
        let plant = Job {
            too_coarse: COARSE_FIRST_OVER + 2,
            plant: true,
            distance: 5_000.0,
            key: (2, BrickCoord([1, 0, 0])),
            ..job(10_000.0, 0)
        };
        assert_eq!(order_key(&ground), (3, BrickCoord([0, 0, 0])));
        assert_eq!(order_key(&plant), (3, BrickCoord([0, 0, 0])));
        assert!(
            ground > plant,
            "a nearer Plant pass still ranks after the ground job of the same class and too_coarse"
        );

        let camera = [0.0; 3];
        let mut loader = Loader::stepped(Arc::new(Counting::default()), camera, bands());
        loader.request(&BrickStore::new(), [(8, BrickCoord([0, 0, 0]))], camera);
        loader.request_plants([(7, BrickCoord([0, 0, 0]))], camera);
        assert_eq!(loader.outbox.len(), 2);
        let (g, p) = (&loader.outbox[0], &loader.outbox[1]);
        assert_eq!(
            (p.class, p.near, p.too_coarse, p.distance),
            (g.class, g.near, g.too_coarse, g.distance),
            "the Plant pass is ordered as its parent's ground job"
        );
        assert!(!g.plant && p.plant);
        assert!(g > p);
    }

    #[test]
    fn a_plant_pass_is_asked_for_after_the_ground_arrives_never_cancelled_and_received_apart() {
        let camera = [0.0; 3];
        let source = Arc::new(PlantSource::default());
        let mut loader = Loader::stepped(source.clone(), camera, bands());
        let parent = (8, BrickCoord([0, 0, 0]));
        let child = (7, BrickCoord([0, 0, 0]));
        loader.request(&BrickStore::new(), [parent], camera);
        loader.sync(camera, bands());
        assert_eq!(loader.pending(), 1);
        assert_eq!(loader.step(1), 1);
        let arrivals = loader.receive(10);
        let Arrival::Children {
            key,
            bricks,
            water,
            plants,
            ..
        } = &arrivals[0]
        else {
            panic!("the ground pass was not a Children arrival");
        };
        assert_eq!(*key, parent);
        assert!(bricks.is_empty() && water.is_empty());
        assert_eq!(plants, &vec![child.1]);
        assert_eq!(source.ground.load(Atomic::Relaxed), 8);

        let mut store = BrickStore::new();
        store.build_lod(8);
        let jobs =
            store.hold_ground_children_with_water(8, parent.1, bricks.clone(), water, plants);
        assert_eq!(jobs, vec![child.1]);
        assert!(store.plant_pending(7, child.1));
        loader.request_plants([child], camera);
        assert_eq!(loader.pending(), 1);
        assert!(loader.is_requested(child));
        // A Plant pass is never given up on: cancel leaves it asked for.
        loader.cancel([child]);
        loader.sync(camera, bands());
        assert_eq!(loader.pending(), 1);
        assert_eq!(loader.step(10), 1);
        let arrivals = loader.receive(10);
        assert_eq!(arrivals.len(), 1);
        let Arrival::Plant { key, brick, solid } = &arrivals[0] else {
            panic!("the Plant pass was not a Plant arrival");
        };
        assert_eq!(*key, child);
        assert_eq!(*brick, Brick::solid(brick_store::Material(3)));
        assert!(store.apply_plant(key.0, key.1, brick.clone(), *solid));
        assert_eq!(store.plant_pending_len(), 0);
        assert_eq!(loader.pending(), 0);
        assert_eq!(source.planted.load(Atomic::Relaxed), 1);
        // The table of the Plant passes is reported and reserved with the loader's own.
        assert!(
            loader
                .table_sizes()
                .iter()
                .any(|s| s.name == "loader plant requested")
        );
        assert!(loader.memory_bytes().plant_requested_bytes >= 1);
    }

    #[derive(Debug)]
    struct Panicking;

    impl BrickSource for Panicking {
        fn brick(&self, _: usize, _: BrickCoord) -> Brick {
            panic!("the generator failed");
        }
    }

    #[test]
    #[should_panic(expected = "ring loader")]
    fn a_worker_that_panics_panics_the_frame_thread_instead_of_loading_stopping_silently() {
        let mut loader = Loader::new(Arc::new(Panicking), [0.0; 3], bands(), 2);
        loader.request(&BrickStore::new(), [(3, BrickCoord([0, 0, 0]))], [0.0; 3]);
        let started = std::time::Instant::now();
        loop {
            loader.sync([0.0; 3], bands());
            loader.receive(8);
            assert!(started.elapsed().as_secs() < 30, "nothing was said");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The length of a walk's queue (#544).
    const LONG_QUEUE: usize = 2_300_000;
    /// The radius of the 100 km Planet, in Voxels.
    const PLANET: f64 = 2_000_000.0;
    /// A walking camera's speed, in Voxels a second (5 m/s).
    const WALK: f64 = 100.0;

    fn on_the_planet(seconds: f64) -> [f64; 3] {
        [WALK * seconds, PLANET + 34.0, 0.0]
    }

    fn walking_reach(camera: [f64; 3]) -> Reach {
        let ahead = |by: f64| Some([camera[0] + WALK * by, camera[1], camera[2]]);
        Reach {
            margins: render::lod::Margins::standard(),
            ahead: [ahead(1.0), ahead(2.0)],
            horizon: Some(render::lod::Horizon::new(PLANET)),
            under: None,
        }
    }

    /// A queue of [`LONG_QUEUE`] jobs: bricks of levels 1 to 12, four layers about the ground, each
    /// level out to where the bands split it, asked for in no order, and then in order for a camera
    /// that stands at the start of the walk.
    fn long_queue(bands: Bands) -> BinaryHeap<Job> {
        let camera = on_the_planet(0.0);
        let mut keys: Vec<(u64, Key)> = Vec::new();
        for level in 1..=12usize {
            let size = (8u64 << level) as f64;
            let radius = (bands.d0() / 8.0) as i32;
            let ground = (PLANET / size).floor() as i32;
            for y in ground - 2..ground + 2 {
                for x in -radius..=radius {
                    for z in -radius..=radius {
                        if x * x + z * z <= radius * radius {
                            // SplitMix64 of the key's place in the list: no order.
                            let mut at = (keys.len() as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
                            at = (at ^ (at >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                            at = (at ^ (at >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                            keys.push((at ^ (at >> 31), (level, BrickCoord([x, y, z]))));
                        }
                    }
                }
            }
        }
        keys.sort_unstable();
        keys.truncate(LONG_QUEUE);
        let jobs = keys
            .into_iter()
            .enumerate()
            .map(|(ticket, (_, key))| Job {
                key,
                ticket: ticket as u64,
                ..job(0.0, 0)
            })
            .collect();
        reordered(
            jobs,
            Viewpoint {
                camera,
                view: None,
                bands,
                reach: walking_reach(camera),
            },
        )
    }

    fn ms(since: Instant) -> f64 {
        since.elapsed().as_secs_f64() * 1e3
    }

    fn load_average() -> String {
        std::fs::read_to_string("/proc/loadavg").unwrap_or_default()
    }

    /// `cargo test --release -p client -- --ignored --nocapture the_cost_of_a_long_queue` (#544).
    #[test]
    #[ignore = "a measurement, not a test"]
    fn the_cost_of_a_long_queue() {
        let bands = Bands::standard(1.0);
        let jobs = long_queue(bands).into_vec();
        println!(
            "{} jobs of {} bytes; load {}",
            jobs.len(),
            std::mem::size_of::<Job>(),
            load_average()
        );
        let source = Arc::new(Counting::default());
        let (shared, _sender, _arrivals) =
            Loader::parts(source, on_the_planet(0.0), bands, 1, false);
        shared.lock().queue.extend(jobs);
        for cores in machine::thread_counts([1, 4, machine::threads()]) {
            for _ in 0..3 {
                {
                    let mut state = shared.lock();
                    state.camera = on_the_planet(1.0);
                    state.reach = walking_reach(on_the_planet(1.0));
                    start_pass(&mut state, true);
                }
                let began = Instant::now();
                let longest: Vec<f64> = std::thread::scope(|scope| {
                    let workers: Vec<_> = (0..workers_for(cores))
                        .map(|_| {
                            scope.spawn(|| {
                                let mut longest = 0.0f64;
                                let mut state = shared.lock();
                                while state.pass.is_some() && !state.queue.stale.is_empty() {
                                    let piece = Instant::now();
                                    state = work_on_queue(&shared, state);
                                    longest = longest.max(ms(piece));
                                }
                                longest
                            })
                        })
                        .collect();
                    workers
                        .into_iter()
                        .map(|w| w.join().expect("a worker"))
                        .collect()
                });
                println!(
                    "{cores} threads: in order in {:.1} ms, longest piece {:.1} ms",
                    ms(began),
                    longest.iter().copied().fold(0.0, f64::max)
                );
                assert!(shared.lock().pass.is_none());
            }
        }
        // What is done with the lock held.
        let mut state = shared.lock();
        println!("{} shards", state.queue.shards.len());
        let began = Instant::now();
        for _ in 0..14 * 1024 {
            std::hint::black_box(state.queue.pop());
        }
        println!("popping 14 336 jobs {:.1} ms", ms(began));
    }

    /// Workers that sleep a millisecond for each job, as long as one takes, and a frame thread
    /// that syncs a walking camera: how many jobs they are given, and how long they wait (#544).
    /// `BHAYANAK_WALK_S` sets the length of the walk.
    #[test]
    #[ignore = "a measurement, not a test"]
    fn the_cost_of_a_long_queue_to_a_minutes_walk() {
        let seconds: f64 = std::env::var("BHAYANAK_WALK_S")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(60.0);
        let bands = Bands::standard(1.0);
        let queue = long_queue(bands);
        for cores in machine::thread_counts([1, 4, machine::threads()]) {
            machine::with_cores(cores, || {
                walk_with_workers(cores, seconds, bands, queue.clone())
            });
        }
    }

    fn walk_with_workers(cores: usize, seconds: f64, bands: Bands, queue: BinaryHeap<Job>) {
        let workers = workers_for(cores);
        let start = on_the_planet(0.0);
        let source = Arc::new(Counting::default());
        let (shared, _sender, arrivals) = Loader::parts(source, start, bands, workers, false);
        let mut loader = Loader::with(shared.clone(), arrivals, Vec::new(), bands);
        loader.set_reach(walking_reach(start));
        {
            let mut state = shared.lock();
            state.queue.extend(queue.into_vec());
            state.reach = walking_reach(start);
        }
        let mut sorts = 0;
        let mut longest_sync = Duration::ZERO;
        let results: Vec<(u64, Duration, Duration)> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..workers)
                .map(|_| scope.spawn(|| sleeping_worker(&shared)))
                .collect();
            let began = Instant::now();
            let mut lead = start;
            let mut ordered_for = start;
            while began.elapsed().as_secs_f64() < seconds {
                std::thread::sleep(Duration::from_millis(16));
                let camera = on_the_planet(began.elapsed().as_secs_f64());
                // The places looked ahead to are renewed every 3.2 m, as the scene thread does.
                if camera[0] - lead[0] >= 64.0 {
                    lead = camera;
                    loader.set_reach(walking_reach(camera));
                }
                let syncing = Instant::now();
                loader.sync(camera, bands);
                longest_sync = longest_sync.max(syncing.elapsed());
                if let Ok(state) = shared.state.try_lock()
                    && state.ordered_for != ordered_for
                {
                    ordered_for = state.ordered_for;
                    sorts += 1;
                }
            }
            shared.lock().shutdown = true;
            shared.wake.notify_all();
            threads
                .into_iter()
                .map(|t| t.join().expect("a worker"))
                .collect()
        });
        let jobs: u64 = results.iter().map(|r| r.0).sum();
        let longest = results.iter().map(|r| r.1).max().unwrap_or_default();
        let waited: f64 = results.iter().map(|r| r.2.as_secs_f64()).sum();
        println!(
            "{cores} threads, {workers} workers, {seconds} s: {jobs} jobs, {sorts} sorts seen, longest wait \
             {:.1} ms, waiting {:.1} % of the workers' time, longest sync {:.1} ms; load {}",
            longest.as_secs_f64() * 1e3,
            100.0 * waited / (seconds * workers as f64),
            longest_sync.as_secs_f64() * 1e3,
            load_average()
        );
    }

    /// The jobs it did, its longest wait for one, and all its waits.
    fn sleeping_worker(shared: &Shared) -> (u64, Duration, Duration) {
        let (mut jobs, mut longest, mut waited) = (0, Duration::ZERO, Duration::ZERO);
        let mut since = Instant::now();
        loop {
            let mut state = shared.lock();
            loop {
                match poll(shared, state) {
                    Next::Job(..) => break,
                    Next::Idle(idle) => {
                        state = shared
                            .wake
                            .wait(idle)
                            .expect("a ring loader thread panicked");
                    }
                    Next::Shutdown => return (jobs, longest, waited),
                    Next::Guard(_) => unreachable!("no Guard was asked for"),
                }
            }
            let wait = since.elapsed();
            longest = longest.max(wait);
            waited += wait;
            std::thread::sleep(Duration::from_millis(1));
            shared.working.fetch_sub(1, Atomic::AcqRel);
            shared.ahead.fetch_sub(1, Atomic::AcqRel);
            jobs += 1;
            since = Instant::now();
        }
    }
}
