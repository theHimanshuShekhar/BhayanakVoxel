//! The CPU's threads that make tiles: those the GPU cannot make or would not reach soon, and
//! the spot checks of those it made. Each makes one tile at a time, below the frame's priority.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{Builder, Scope};

use planet_gen::heights::{HeightMaker, TileHeights, TileKey};

pub(super) enum Job {
    Make(TileKey),
    /// Makes again a tile of the GPU's batch `batch`, which it made as `got`.
    Check {
        batch: u64,
        key: TileKey,
        got: TileHeights,
    },
    #[cfg(test)]
    Poisoned,
}

pub(super) enum Did {
    Made(TileKey, TileHeights),
    Checked {
        batch: u64,
        agreed: Result<(), String>,
    },
    Panicked(String),
}

/// The threads. They end once this is dropped and each has made the tile it is at.
pub(super) struct Cpu {
    jobs: Sender<Job>,
    threads: usize,
    /// Jobs sent and not yet answered.
    busy: usize,
}

impl Cpu {
    /// Starts `threads` in `scope`, which hand what they did to `done`.
    pub fn start<'scope>(
        scope: &'scope Scope<'scope, '_>,
        maker: &'scope HeightMaker<'scope>,
        threads: usize,
        done: impl Fn(Did) + Clone + Send + 'scope,
    ) -> Cpu {
        let (jobs, inbox) = mpsc::channel::<Job>();
        let inbox = Arc::new(Mutex::new(inbox));
        for _ in 0..threads {
            let (inbox, done) = (inbox.clone(), done.clone());
            Builder::new()
                .name("tile heights cpu".to_string())
                .spawn_scoped(scope, move || {
                    machine::lower_worker_priority();
                    loop {
                        // Nothing runs with the lock held that could leave it broken.
                        let job = inbox.lock().unwrap_or_else(PoisonError::into_inner).recv();
                        let Ok(job) = job else {
                            return;
                        };
                        let did = catch_unwind(AssertUnwindSafe(|| work(maker, job)));
                        done(did.unwrap_or_else(|panic| Did::Panicked(super::panic_text(&*panic))));
                    }
                })
                .expect("a thread for tile heights");
        }
        Cpu {
            jobs,
            threads,
            busy: 0,
        }
    }

    /// Whether a thread has nothing to do.
    pub fn idle(&self) -> bool {
        self.busy < self.threads
    }

    pub fn send(&mut self, job: Job) {
        self.busy += 1;
        // The threads live as long as this does.
        let _ = self.jobs.send(job);
    }

    /// One job has been answered.
    pub fn answered(&mut self) {
        self.busy -= 1;
    }
}

fn work(maker: &HeightMaker<'_>, job: Job) -> Did {
    let one = |key| maker.tiles(&[key], 1).pop().expect("one tile");
    match job {
        Job::Make(key) => Did::Made(key, one(key)),
        Job::Check { batch, key, got } => {
            let agreed = if one(key) == got {
                Ok(())
            } else {
                Err(format!("the GPU made other bytes at {key:?}"))
            };
            Did::Checked { batch, agreed }
        }
        #[cfg(test)]
        Job::Poisoned => panic!("a poisoned tile"),
    }
}
