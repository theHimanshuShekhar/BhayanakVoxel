//! The feet of a store's falls, kept between changes of its fall bricks (#370). Clustering them is
//! a few milliseconds' work at a great fall, so a frame does not wait for it: it reads the last
//! list made while a thread of the store's own makes the next. That thread keeps a set of the fall
//! bricks of its own, and a frame sends it only what changed: copying the whole set of a great
//! fall's bricks is itself more than a frame should spend.

use std::collections::BTreeSet;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::coord::BrickCoord;
use crate::water::{FallFoot, fall_clusters};

#[derive(Debug, Default)]
pub(crate) struct Feet(Mutex<Held>);

#[derive(Debug, Default)]
struct Held {
    /// The last list made.
    feet: Vec<FallFoot>,
    /// The fall bricks changed since `feet` was made or asked for.
    stale: bool,
    /// The thread has a list to make that has not come back.
    asked: bool,
    /// Started by the first frame that asks for a list.
    worker: Option<Worker>,
}

/// A brick, and whether it is now a fall brick.
type Change = (BrickCoord, bool);

#[derive(Debug)]
struct Worker {
    ask: Sender<Vec<Change>>,
    made: Receiver<Vec<FallFoot>>,
    /// What the thread has not been sent yet.
    changes: Vec<Change>,
}

impl Worker {
    /// A thread whose set is to be `falls`: the one time the whole set is copied.
    fn start(falls: &BTreeSet<BrickCoord>) -> Self {
        let (ask, asks) = channel::<Vec<Change>>();
        let (make, made) = channel();
        std::thread::Builder::new()
            .name("fall-feet".to_owned())
            .spawn(move || {
                let mut set = BTreeSet::new();
                // Ends when the store drops its end.
                for changes in asks {
                    for (coord, fall) in changes {
                        if fall {
                            set.insert(coord);
                        } else {
                            set.remove(&coord);
                        }
                    }
                    if make.send(fall_clusters(set.iter().copied())).is_err() {
                        break;
                    }
                }
            })
            .expect("a thread for the falls' feet");
        let changes = falls.iter().map(|&coord| (coord, true)).collect();
        Self { ask, made, changes }
    }
}

/// A clone's store has its own list to make, and no thread yet.
impl Clone for Feet {
    fn clone(&self) -> Self {
        Self(Mutex::new(Held {
            stale: true,
            ..Held::default()
        }))
    }
}

impl Feet {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The brick at `coord` became a fall brick (`fall`) or stopped being one.
    pub(crate) fn changed(&mut self, coord: BrickCoord, fall: bool) {
        let held = self.0.get_mut().unwrap_or_else(PoisonError::into_inner);
        held.stale = true;
        if let Some(worker) = &mut held.worker {
            worker.changes.push((coord, fall));
        }
    }

    /// Reads the feet of `falls` as they are now, made on this thread if they have changed.
    pub(crate) fn now<R>(
        &self,
        falls: &BTreeSet<BrickCoord>,
        read: impl FnOnce(&[FallFoot]) -> R,
    ) -> R {
        let mut held = self.held();
        if held.stale || held.asked {
            // Drops the thread, so that an older list still on its way is not taken.
            *held = Held {
                feet: fall_clusters(falls.iter().copied()),
                ..Held::default()
            };
        }
        read(&held.feet)
    }

    /// Reads the last list made and never waits: if `falls` changed, the thread is asked for the
    /// next list, which a later call reads.
    pub(crate) fn latest<R>(
        &self,
        falls: &BTreeSet<BrickCoord>,
        read: impl FnOnce(&[FallFoot]) -> R,
    ) -> R {
        let mut held = self.held();
        if held.asked {
            match held.worker.as_ref().map(|w| w.made.try_recv()) {
                Some(Ok(feet)) => {
                    held.feet = feet;
                    held.asked = false;
                }
                Some(Err(TryRecvError::Empty)) => {}
                Some(Err(TryRecvError::Disconnected)) | None => {
                    held.worker = None;
                    held.asked = false;
                    held.stale = true;
                }
            }
        }
        if held.stale && !held.asked {
            let worker = held.worker.get_or_insert_with(|| Worker::start(falls));
            let changes = std::mem::take(&mut worker.changes);
            if worker.ask.send(changes).is_ok() {
                held.asked = true;
                held.stale = false;
            } else {
                held.worker = None;
            }
        }
        read(&held.feet)
    }
}
