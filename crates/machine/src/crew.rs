//! A crew of threads that stays for a whole job, for work that comes in thousands of small rounds.
//!
//! [`par_pieces`](super::par_pieces) opens a `std::thread::scope` and spawns its threads for each
//! call, which is right for a pass over the whole map and wrong for the rounds of a river system's
//! levels (#291): a round is a few thousand texels and there are a thousand of them in a step, and
//! spawning and joining eight threads for each costs more than the round. A [`Crew`] spawns its
//! threads once, in [`with_crew`], and each [`Crew::run`] hands them the pieces of one round: the
//! threads (and the caller, who is one of them) take the next piece as they finish one, as in
//! [`par_pieces`](super::par_pieces), and `run` returns when every piece is done. A thread that has
//! no round spins for a moment, so that the next one that follows at once finds it awake, and then
//! sleeps, so a crew that waits for the caller costs no CPU.
//!
//! **Deterministic if the work is.** Which thread runs which piece is not fixed; a round must give
//! the same result whatever it is, as `par_pieces`' callers must (the pieces write disjoint slots,
//! or add integers, or keep what they make by the piece's number).

use std::any::Any;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};

/// How many times a waiting thread looks for a new round before it sleeps: about 20 µs.
const SPINS: u32 = 4_000;

/// The state a round is published in.
struct Round<J> {
    /// The number of the round: 1 for the first. A thread knows a round is new by it.
    number: u32,
    job: Option<J>,
    pieces: usize,
    /// The crew is done: its threads leave.
    over: bool,
}

struct Shared<J> {
    round: Mutex<Round<J>>,
    wake: Condvar,
    /// `round.number`, to look at without a lock while spinning.
    announced: AtomicU32,
    /// The number of the round in the high half, and in the low half the next piece to take.
    ticket: AtomicU64,
    /// Pieces of the round that are done.
    done: AtomicUsize,
    /// What a piece that panicked panicked with.
    panicked: Mutex<Option<Box<dyn Any + Send>>>,
}

/// The crew, as the caller drives it: see [`with_crew`].
pub struct Crew<'a, J> {
    shared: &'a Shared<J>,
    work: &'a (dyn Fn(J, usize) + Sync),
    threads: usize,
    number: AtomicU32,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl<J: Copy + Send> Shared<J> {
    /// Takes pieces of round `number` until there are none: `work(job, piece)` of each.
    fn take(&self, number: u32, job: J, pieces: usize, work: &(dyn Fn(J, usize) + Sync)) {
        loop {
            let ticket = self.ticket.load(Ordering::Acquire);
            let piece = (ticket & u64::from(u32::MAX)) as usize;
            // A ticket of another round is a round that began while this thread was slow to
            // wake: its pieces are not this job's.
            if (ticket >> 32) as u32 != number || piece >= pieces {
                return;
            }
            if self
                .ticket
                .compare_exchange(ticket, ticket + 1, Ordering::AcqRel, Ordering::Relaxed)
                .is_err()
            {
                continue;
            }
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(job, piece)));
            if let Err(payload) = ran {
                lock(&self.panicked).get_or_insert(payload);
            }
            self.done.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn worker(&self, work: &(dyn Fn(J, usize) + Sync)) {
        let mut seen = 0u32;
        loop {
            let mut spins = 0;
            while self.announced.load(Ordering::Acquire) == seen && spins < SPINS {
                std::hint::spin_loop();
                spins += 1;
            }
            let (number, job, pieces) = {
                let mut round = lock(&self.round);
                while round.number == seen && !round.over {
                    round = self.wake.wait(round).unwrap_or_else(|e| e.into_inner());
                }
                if round.over {
                    return;
                }
                (round.number, round.job, round.pieces)
            };
            seen = number;
            if let Some(job) = job {
                self.take(number, job, pieces, work);
            }
        }
    }
}

impl<J: Copy + Send> Crew<'_, J> {
    /// The threads of the crew, the caller's included.
    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Runs `work(job, piece)` for each piece in `0..pieces` on the crew and returns when all are
    /// done. A panic in a piece is raised here, once the round is over.
    pub fn run(&self, job: J, pieces: usize) {
        if pieces == 0 {
            return;
        }
        if self.threads == 1 {
            (0..pieces).for_each(|piece| (self.work)(job, piece));
            return;
        }
        assert!(pieces < u32::MAX as usize, "a round of too many pieces");
        let shared = self.shared;
        let number = self.number.load(Ordering::Relaxed).wrapping_add(1).max(1);
        self.number.store(number, Ordering::Relaxed);
        {
            let mut round = lock(&shared.round);
            shared.done.store(0, Ordering::Release);
            shared
                .ticket
                .store(u64::from(number) << 32, Ordering::Release);
            *round = Round {
                number,
                job: Some(job),
                pieces,
                over: false,
            };
            shared.announced.store(number, Ordering::Release);
        }
        shared.wake.notify_all();
        shared.take(number, job, pieces, self.work);
        let mut spins = 0u32;
        while shared.done.load(Ordering::Acquire) < pieces {
            spins += 1;
            if spins < SPINS {
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
        }
        if let Some(payload) = lock(&shared.panicked).take() {
            std::panic::resume_unwind(payload);
        }
    }
}

/// Runs `drive` with a crew of `threads` threads (the calling thread is one of them, so
/// `threads - 1` are spawned, once) that does `work(job, piece)` for the rounds that `drive` runs
/// with [`Crew::run`]. `work` is fixed for the crew; what changes from round to round is the
/// `job`, a small value that says which round it is (the range of a list that the round is, say).
/// The crew leaves when `drive` returns, or panics.
pub fn with_crew<J: Copy + Send, R>(
    threads: usize,
    work: impl Fn(J, usize) + Sync,
    drive: impl FnOnce(&Crew<'_, J>) -> R,
) -> R {
    let threads = threads.max(1);
    let shared = Shared {
        round: Mutex::new(Round {
            number: 0,
            job: None,
            pieces: 0,
            over: false,
        }),
        wake: Condvar::new(),
        announced: AtomicU32::new(0),
        ticket: AtomicU64::new(0),
        done: AtomicUsize::new(0),
        panicked: Mutex::new(None),
    };
    // The crew leaves when `drive` is done, however it is done.
    struct Leave<'a, J>(&'a Shared<J>);
    impl<J> Drop for Leave<'_, J> {
        fn drop(&mut self) {
            lock(&self.0.round).over = true;
            self.0.wake.notify_all();
        }
    }
    std::thread::scope(|scope| {
        let work: &(dyn Fn(J, usize) + Sync) = &work;
        let _leave = Leave(&shared);
        for _ in 1..threads {
            scope.spawn(|| shared.worker(work));
        }
        let crew = Crew {
            shared: &shared,
            work,
            threads,
            number: AtomicU32::new(0),
        };
        drive(&crew)
    })
}
