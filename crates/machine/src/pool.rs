//! The persistent pool that the `par_*` helpers share (#359).
//!
//! The helpers used to open a `std::thread::scope` and spawn `threads - 1` OS threads for every
//! call. On the per-tick paths that was the ground fill starting threads every tick, and a thread
//! start costs more than the small piece of work most ticks hand it. This pool is made once,
//! lazily, on the first call with more than one thread, with [`profile`](crate::profile)'s
//! `threads - 1` workers. Every later call publishes its pieces to those workers; no OS thread is
//! started per call.
//!
//! **The caller helps.** It takes pieces from its own call at its own priority, so a call from
//! inside a pool worker cannot deadlock: even if every other worker is busy in its own piece, the
//! caller makes progress and finishes the pieces itself. A call from a worker is therefore safe
//! too, and nested calls just share the pool.
//!
//! **Workers sit between the frame and the loader.** They lower their own priority when they
//! start: below the frame thread, so a burst of pieces cannot take its core, and above the
//! loader's workers, which stay the lowest priority. The pool does not use
//! [`worker_start`](crate::worker_start) for that (it may name the loader's priority); it runs the
//! optional start once when a worker is made.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

use crate::{profile, worker_start};

/// How many times a waiting caller looks for its finished pieces before it sleeps: about 20 µs.
const SPINS: u32 = 4_000;

/// What a worker does to itself when it starts: below the normal frame thread, above the loader's
/// lowest priority. A thread that cannot be lowered still works, just at the caller's priority.
pub fn lower_worker_priority() {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: `setpriority` takes plain integers; on Linux who = 0 is the calling thread, whose
        // nice value is its own.
        let result = unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
        if result != 0 {
            warn_priority(&std::io::Error::last_os_error().to_string());
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        // SAFETY: the pseudo-handle of the calling thread is always valid.
        let result = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
        if result == 0 {
            warn_priority(&std::io::Error::last_os_error().to_string());
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = warn_priority;
    }
}

fn warn_priority(what: &str) {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        eprintln!("warning: could not lower a machine worker's priority: {what}");
    });
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A call's batch of pieces. The work closure lives on the caller's stack and is erased here; it
/// is valid until the caller has seen every piece done.
struct Job {
    pieces: usize,
    /// Workers that may join this job besides its caller.
    worker_slots: usize,
    /// The next piece number to claim.
    next: AtomicUsize,
    /// Pieces that have finished, however they finished.
    done: AtomicUsize,
    /// Workers currently taking pieces of this job, to honour `worker_slots`.
    active_workers: AtomicUsize,
    /// The first panic of a piece, raised on the caller once every piece is done.
    panicked: Mutex<Option<Box<dyn Any + Send>>>,
    /// Pairs with `finished` for a caller that is waiting for the last piece.
    finish: Mutex<()>,
    finished: Condvar,
    /// The erased work closure, and the monomorphised function that calls it.
    data: *const (),
    run: unsafe fn(*const (), usize),
}

// SAFETY: `data` points to an `F: Sync` that lives until every piece is done; workers only call
// `run` while a piece of the job is still `next < pieces`, and the caller only returns after
// `done == pieces`, when no worker can claim another piece.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

unsafe fn run_erased<F: Fn(usize) + Sync>(data: *const (), piece: usize) {
    // SAFETY: `data` is the `&F` that `run` was called with, alive for the whole call.
    let f = unsafe { &*(data as *const F) };
    f(piece);
}

struct PoolState {
    jobs: Vec<Arc<Job>>,
    /// Workers parked on `wake`, so a call wakes only as many as may join it.
    waiters: usize,
}

struct State {
    state: Mutex<PoolState>,
    wake: Condvar,
}

struct Pool {
    state: Arc<State>,
    workers: usize,
}

static POOL: OnceLock<Pool> = OnceLock::new();

/// The pool, made once from `profile().threads - 1` workers. `start` is run once on each worker
/// when it is made; the first call's explicit start (or the global [`worker_start`]) is used.
fn pool(start: Option<fn()>) -> &'static Pool {
    POOL.get_or_init(|| {
        let wanted = profile().threads.saturating_sub(1);
        let state = Arc::new(State {
            state: Mutex::new(PoolState {
                jobs: Vec::new(),
                waiters: 0,
            }),
            wake: Condvar::new(),
        });
        let start = start.or_else(worker_start);
        let mut workers = 0;
        for n in 0..wanted {
            let state = Arc::clone(&state);
            let spawned = std::thread::Builder::new()
                .name(format!("mach-worker {n}"))
                .spawn(move || worker_loop(&state, start));
            match spawned {
                Ok(_) => workers += 1,
                Err(err) => {
                    eprintln!("warning: could not start a machine worker: {err}");
                    break;
                }
            }
        }
        Pool { state, workers }
    })
}

/// Workers started by the pool so far: for the test that no thread is started per call. Since the
/// pool is made once, this is the pool's size after the first parallel call and never grows.
#[cfg(test)]
pub(crate) fn workers_started() -> usize {
    POOL.get().map_or(0, |pool| pool.workers)
}

fn worker_loop(state: &State, start: Option<fn()>) {
    lower_worker_priority();
    if let Some(start) = start {
        start();
    }
    loop {
        let job = {
            let mut guard = lock(&state.state);
            loop {
                if let Some(job) = find_job(&guard) {
                    break job;
                }
                guard.waiters += 1;
                guard = state.wake.wait(guard).unwrap_or_else(|e| e.into_inner());
                guard.waiters -= 1;
            }
        };
        run_job_until_empty(&job);
        job.active_workers.fetch_sub(1, Ordering::Release);
    }
}

fn find_job(state: &PoolState) -> Option<Arc<Job>> {
    for job in state.jobs.iter().rev() {
        if job.next.load(Ordering::Relaxed) >= job.pieces {
            continue;
        }
        if job.active_workers.load(Ordering::Relaxed) >= job.worker_slots {
            continue;
        }
        let before = job.active_workers.fetch_add(1, Ordering::AcqRel);
        if before < job.worker_slots {
            if job.next.load(Ordering::Relaxed) < job.pieces {
                return Some(Arc::clone(job));
            }
            job.active_workers.fetch_sub(1, Ordering::Release);
        } else {
            job.active_workers.fetch_sub(1, Ordering::Release);
        }
    }
    None
}

fn run_job_until_empty(job: &Job) {
    loop {
        let piece = job.next.fetch_add(1, Ordering::Relaxed);
        if piece >= job.pieces {
            return;
        }
        run_piece(job, piece);
    }
}

fn run_piece(job: &Job, piece: usize) {
    let ran = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller's work closure is alive until every piece is done.
        unsafe { (job.run)(job.data, piece) };
    }));
    if let Err(payload) = ran {
        let mut slot = lock(&job.panicked);
        if slot.is_none() {
            *slot = Some(payload);
        }
    }
    let done = job.done.fetch_add(1, Ordering::AcqRel) + 1;
    if done == job.pieces {
        let _finish = lock(&job.finish);
        job.finished.notify_all();
    }
}

fn wait_done(job: &Job) {
    let mut spins = 0u32;
    while job.done.load(Ordering::Acquire) < job.pieces {
        if spins < SPINS {
            std::hint::spin_loop();
            spins += 1;
        } else {
            let mut guard = lock(&job.finish);
            if job.done.load(Ordering::Acquire) >= job.pieces {
                return;
            }
            guard = job.finished.wait(guard).unwrap_or_else(|e| e.into_inner());
            drop(guard);
            spins = 0;
        }
    }
}

/// Runs `work` for each piece in `0..pieces` on the pool and the caller, in piece order iff the
/// caller cares: `work` is handed the piece number and each number is handed out once. `threads`
/// is clamped to `pieces` and includes the caller; up to `threads - 1` pool workers join. The
/// caller takes pieces itself, so nested calls from a worker cannot deadlock. A panic in a piece
/// is raised here once every piece is done.
pub(crate) fn run<F>(pieces: usize, threads: usize, start: Option<fn()>, work: F)
where
    F: Fn(usize) + Sync,
{
    if pieces == 0 {
        return;
    }
    let threads = threads.clamp(1, pieces);
    if threads == 1 {
        for piece in 0..pieces {
            work(piece);
        }
        return;
    }
    let pool = pool(start);
    if pool.workers == 0 {
        for piece in 0..pieces {
            work(piece);
        }
        return;
    }
    let data = (&work as *const F).cast::<()>();
    let job = Arc::new(Job {
        pieces,
        worker_slots: threads - 1,
        next: AtomicUsize::new(0),
        done: AtomicUsize::new(0),
        active_workers: AtomicUsize::new(0),
        panicked: Mutex::new(None),
        finish: Mutex::new(()),
        finished: Condvar::new(),
        data,
        run: run_erased::<F>,
    });
    {
        let mut state = lock(&pool.state.state);
        state.jobs.push(Arc::clone(&job));
        let wake = (threads - 1).min(state.waiters);
        for _ in 0..wake {
            pool.state.wake.notify_one();
        }
    }
    run_job_until_empty(&job);
    wait_done(&job);
    {
        let mut state = lock(&pool.state.state);
        if let Some(at) = state.jobs.iter().position(|j| Arc::ptr_eq(j, &job)) {
            state.jobs.remove(at);
        }
    }
    if let Some(payload) = lock(&job.panicked).take() {
        resume_unwind(payload);
    }
}
