//! The loader's side of an outside maker of regions (#768, #562): what it has been asked for and
//! has not answered. The CPU makes whatever such a maker refuses, leaves out or is lost with.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use brick_store::{MakerPoll, RegionAsk, RegionMaker, Withdraw};

use super::made::{Made, most_outside};
use super::{Arrival, Job, Sent, Stamps};
use std::time::Instant;

/// A region that the maker has and has not answered.
pub(super) struct Given {
    /// The job it was in the queue, with the families still wanted.
    pub job: Job,
    /// The Edit epoch it was asked at.
    epoch: u64,
    /// The urgency it was asked with: less is sooner.
    urgency: u64,
    given: Instant,
}

/// The regions the maker has. A worker with nothing to do may take one back (#562), so that no
/// region waits for the maker while a worker is idle; the workers share this with the frame
/// thread. Lock it after the loader's state, never before.
#[derive(Default)]
pub(super) struct Lent {
    /// By the ask's id, so that a maker that is lost gives them back in the same order every time.
    given: BTreeMap<u64, Given>,
    /// Asks a worker took back, which the maker has yet to be told of.
    taken_back: Vec<u64>,
    /// How the maker is asked for one back; `None` if any may be taken.
    withdraw: Option<Withdraw>,
}

impl Lent {
    /// For a worker that has nothing to do: the least urgent region that the maker has not begun,
    /// which is the one it is furthest from, as a job that only the CPU takes. The maker's answer
    /// to it is ignored.
    pub fn take_back(&mut self) -> Option<Job> {
        let mut order: Vec<(u64, u64)> = (self.given.iter())
            .map(|(&id, given)| (given.urgency, id))
            .collect();
        order.sort_unstable_by(|a, b| b.cmp(a));
        let withdraw = self.withdraw.as_ref();
        let id = (order.into_iter().map(|(_, id)| id))
            .find(|&id| withdraw.is_none_or(|withdraw| withdraw(id)))?;
        let given = self.given.remove(&id)?;
        self.taken_back.push(id);
        let mut job = given.job;
        job.only_the_cpu();
        Some(job)
    }
}

pub(super) type Book = Arc<Mutex<Lent>>;

fn lock(book: &Book) -> MutexGuard<'_, Lent> {
    book.lock().expect("a ring loader thread panicked")
}

pub(super) struct Outside {
    pub maker: Box<dyn RegionMaker>,
    book: Book,
    next_id: u64,
    /// The most of its families that wait to be taken in ([`most_outside`]).
    pub most: usize,
}

/// What [`Outside::collect`] found.
#[derive(Default)]
pub(super) struct Collected {
    /// Jobs for the CPU: refused, not answered in full, or had by a maker that is lost.
    pub back: Vec<Job>,
    /// Regions that idle workers took back since the last time.
    pub taken_back: u64,
    pub made: u64,
    pub refused: u64,
    /// The maker is gone and is to be dropped.
    pub lost: bool,
}

impl Outside {
    pub fn new(maker: Box<dyn RegionMaker>, book: Book) -> Self {
        *lock(&book) = Lent {
            withdraw: maker.withdraw(),
            ..Lent::default()
        };
        Self {
            maker,
            book,
            next_id: 0,
            most: most_outside(&machine::profile()),
        }
    }

    /// How many more regions the maker wants now.
    pub fn room(&self) -> usize {
        let given = lock(&self.book).given.len();
        self.maker.wanted_in_flight().saturating_sub(given)
    }

    /// The ask that gives the maker `job`, a job of a region with at least one family.
    pub fn give(&mut self, job: Job, shift: u32, epoch: u64, urgency: u64) -> RegionAsk {
        let id = self.next_id;
        self.next_id += 1;
        let ask = job.ask(id, shift, epoch, urgency);
        let given = Instant::now();
        lock(&self.book).given.insert(
            id,
            Given {
                job,
                epoch,
                urgency,
                given,
            },
        );
        ask
    }

    /// No longer wants the family of `ticket`, if the maker has it: the ask is cancelled when
    /// none of its families is wanted.
    pub fn cancel(&mut self, ticket: u64) -> bool {
        let mut book = lock(&self.book);
        let Some((&id, given)) = book
            .given
            .iter_mut()
            .find(|(_, given)| given.job.has(ticket))
        else {
            return false;
        };
        if !given.job.remove(ticket) {
            book.given.remove(&id);
            drop(book);
            self.maker.cancel(&[id]);
        }
        true
    }

    /// Takes the maker's answers: what it made goes to `ready`, as the arrivals that the CPU's
    /// workers would send. Once [`Outside::most`] wait there, the rest stays with the maker, which
    /// holds its builders back and, having them as given, is asked for no more.
    pub fn collect(&mut self, ready: &mut Made) -> Collected {
        let mut out = Collected::default();
        let taken_back = std::mem::take(&mut lock(&self.book).taken_back);
        if !taken_back.is_empty() {
            out.taken_back = taken_back.len() as u64;
            self.maker.cancel(&taken_back);
        }
        while ready.outside() < self.most {
            match self.maker.poll() {
                MakerPoll::Done(done) => {
                    // Cancelled, taken back or answered twice: not waited for.
                    let given = lock(&self.book).given.remove(&done.id);
                    let Some(Given {
                        mut job,
                        epoch,
                        urgency,
                        given,
                    }) = given
                    else {
                        continue;
                    };
                    let Some(families) = done.families else {
                        out.refused += 1;
                        job.only_the_cpu();
                        out.back.push(job);
                        continue;
                    };
                    out.made += 1;
                    let finished = Instant::now();
                    for family in families {
                        let key = (job.key.0, family.parent);
                        let Some(ticket) = job.take(key) else {
                            continue;
                        };
                        let stamps = Stamps {
                            class: job.class,
                            asked: job.asked,
                            synced: job.synced,
                            started: given,
                            finished,
                        };
                        let arrival = Arrival::of(key, family);
                        ready.push(Sent {
                            ticket,
                            epoch,
                            arrival,
                            stamps: Some(stamps),
                            urgency,
                            ahead: false,
                        });
                    }
                    // What it left out of its answer is the CPU's too.
                    if job.families() > 0 {
                        job.only_the_cpu();
                        out.back.push(job);
                    }
                }
                MakerPoll::NotYet => break,
                MakerPoll::Gone => {
                    out.lost = true;
                    out.back.extend(
                        std::mem::take(&mut lock(&self.book).given)
                            .into_values()
                            .map(|given| given.job),
                    );
                    break;
                }
            }
        }
        out
    }
}
