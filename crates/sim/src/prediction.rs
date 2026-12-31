//! A client's copy of the Planet, which shows its own Edits at once and then agrees with the
//! server's.
//!
//! An Edit is applied locally when the player asks for it, and kept as *pending* with what it
//! overwrote. The server's reply settles it: an ack means the prediction was right and it stops
//! being pending; a reject takes it back. Pending Edits are a stack, so taking one back means
//! reverting the newer ones first and applying them again afterwards. An Edit by another
//! client arrives ahead of the pending ones in the server's order, so it is applied under them
//! in the same way.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, Instant};

use brick_store::{Brick, BrickCoord, BrickSource, BrickStore};
use net::{BodyState, ClientMessage, EditOp, Leash, MoveInput, RejectReason, ServerMessage};

use crate::{
    BrickCache, Character, EditBudget, Footing, Ground, Movement, Plan, Reads, Undo,
    apply_plan_from, plan_bricks, plan_bricks_from, validate, work, write_plan_from,
};

/// Writes `plan` to `store`: level 0 and the coarse levels, or level 0 only if `deferred` (see
/// [`Predictor::defer_lod`]).
fn write_edit(
    deferred: bool,
    store: &mut BrickStore,
    plan: &Plan,
    ground: Option<&Ground>,
    cache: Option<&mut BrickCache>,
) -> Undo {
    if deferred {
        write_plan_from(store, plan, ground, cache)
    } else {
        apply_plan_from(store, plan, ground, cache)
    }
}

/// What an Edit that is not yet answered took from the allowance, which it is to be given back if
/// the server turns it down for a reason that did not take it there (see
/// [`Predictor::receive`]).
#[derive(Clone, Copy)]
struct Spent {
    work: u64,
    volume: u64,
}

struct Pending {
    client_seq: u64,
    op: EditOp,
    undo: Undo,
}

/// An input that the server has not said it applied, with where it predicted the character to be
/// after it.
struct PendingInput {
    seq: u64,
    input: MoveInput,
    after: BodyState,
}

/// The most inputs that a client has sent and the server has not yet dealt with, ten seconds of
/// them. At the bound the character waits, as it does for the server's leash, rather than run on
/// with no word from the server.
pub const MAX_PENDING_INPUTS: usize = 600;

/// The leash that holds for input `seq`: the latest that the server said holds from then or
/// before.
fn leash_at(leashes: &VecDeque<(u64, Leash)>, seq: u64) -> Option<Leash> {
    leashes
        .iter()
        .rev()
        .find(|&&(from, _)| from <= seq)
        .map(|&(_, leash)| leash)
}

/// The client's Planet, which a thread besides the frame's may read and hold more bricks in (see
/// [`Predictor::shared_store`]).
pub type SharedStore = Arc<RwLock<BrickStore>>;

fn read(store: &SharedStore) -> RwLockReadGuard<'_, BrickStore> {
    store.read().expect("the store's lock is not poisoned")
}

/// Fewest bricks that [`Predictor::warm_for`] makes on other threads: fewer are made by the plan
/// itself, which is a millisecond or two.
#[cfg(not(test))]
const WARM_FROM: usize = 64;
#[cfg(test)]
const WARM_FROM: usize = 4;

/// Bricks in a piece of the bricks that [`Predictor::warm_for`] makes: a fixed number, whatever
/// the number of threads.
const WARM_PIECE: usize = 8;

/// A job for [`Warmer`]: the bricks to make with the source, which is a handle that needs no lock
/// on the store.
struct WarmJob {
    id: u64,
    source: Arc<dyn BrickSource>,
    coords: Vec<BrickCoord>,
}

/// What a [`WarmJob`] made: the bricks it got to, which are all of them unless it was stopped.
struct WarmDone {
    id: u64,
    bricks: Vec<(BrickCoord, Brick)>,
}

/// One thread, kept for the life of the [`Predictor`], that makes the bricks of an Edit's ghost
/// (see [`Predictor::warm_for`]): it takes one job at a time, the newest if several are waiting,
/// and makes it on the machine's threads but one, below the frame thread and above the loader's.
struct Warmer {
    jobs: Sender<WarmJob>,
    done: Receiver<WarmDone>,
    /// The id of the newest job: a job that is not the newest makes no more bricks.
    newest: Arc<AtomicU64>,
    next_id: u64,
    /// The job being made, and the Edit it is for.
    inflight: Option<(u64, EditOp)>,
}

impl Warmer {
    fn spawn() -> Option<Self> {
        let (jobs, job_rx) = std::sync::mpsc::channel::<WarmJob>();
        let (done_tx, done) = std::sync::mpsc::channel();
        let newest = Arc::new(AtomicU64::new(0));
        let seen = Arc::clone(&newest);
        std::thread::Builder::new()
            .name("ghost bricks".into())
            .spawn(move || {
                machine::lower_worker_priority();
                while let Ok(mut job) = job_rx.recv() {
                    while let Ok(newer) = job_rx.try_recv() {
                        job = newer;
                    }
                    if seen.load(Ordering::Acquire) != job.id {
                        // Stopped before it began: it still says so, with no bricks, so that
                        // the Predictor does not wait for it for ever.
                        if done_tx
                            .send(WarmDone {
                                id: job.id,
                                bricks: Vec::new(),
                            })
                            .is_err()
                        {
                            return;
                        }
                        continue;
                    }
                    // No lock on the store is held here: a thread that the loader's workers
                    // outrank, preempted while it held one, would keep the scene thread's writer
                    // waiting, and the frame thread's read behind that writer (#309).
                    let made = machine::par_map(
                        &job.coords,
                        WARM_PIECE,
                        machine::bulk_threads(),
                        |&coord| {
                            (seen.load(Ordering::Relaxed) == job.id)
                                .then(|| job.source.brick(0, coord))
                        },
                    );
                    let bricks = job
                        .coords
                        .iter()
                        .copied()
                        .zip(made)
                        .filter_map(|(coord, brick)| Some((coord, brick?)))
                        .collect();
                    if done_tx.send(WarmDone { id: job.id, bricks }).is_err() {
                        return;
                    }
                }
            })
            .ok()?;
        Some(Self {
            jobs,
            done,
            newest,
            next_id: 0,
            inflight: None,
        })
    }

    fn submit(
        &mut self,
        op: EditOp,
        source: Arc<dyn BrickSource>,
        coords: Vec<BrickCoord>,
    ) -> bool {
        self.next_id += 1;
        let id = self.next_id;
        self.newest.store(id, Ordering::Release);
        if self.jobs.send(WarmJob { id, source, coords }).is_err() {
            return false;
        }
        self.inflight = Some((id, op));
        true
    }
}

impl Drop for Warmer {
    fn drop(&mut self) {
        // What is being made stops at its next piece, and the thread ends when its jobs do.
        self.newest.store(u64::MAX, Ordering::Release);
    }
}

/// Runs a tick of `character` on `store` and `ground`, making in `ground` whatever it asks for that
/// neither holds, and running it again from where it began until it asks for nothing missing: so it
/// ends as it would on a ground that held everything. Returns the time spent making bricks.
///
/// It ends: every run that misses adds a brick, and a tick reaches a few metres, far inside the
/// ground's window.
fn tick_making(
    store: &BrickStore,
    ground: &mut Ground,
    character: &mut Character,
    input: &MoveInput,
) -> Duration {
    let mut spent = Duration::ZERO;
    let began = character.clone();
    loop {
        let missed = RefCell::new(Vec::new());
        character.tick(&Footing::recording(store, ground, &missed), input);
        let missed = missed.into_inner();
        if missed.is_empty() {
            return spent;
        }
        let making = Instant::now();
        ground.make(store, missed);
        spent += making.elapsed();
        *character = began.clone();
    }
}

pub struct Predictor {
    store: SharedStore,
    next_client_seq: u64,
    pending: VecDeque<Pending>,
    /// What each pending Edit spent of the allowance, by its number.
    spent: BTreeMap<u64, Spent>,
    desyncs: u64,
    character: Option<Character>,
    next_input_seq: u64,
    pending_inputs: VecDeque<PendingInput>,
    body_desyncs: u64,
    /// Time spent making ground since [`Predictor::take_fill_time`]. Only written to, for the
    /// client's frame breakdown: nothing here reads it.
    fill_time: Duration,
    /// The bricks that the character's ticks have asked for and the store did not hold, made here
    /// from the store's source.
    ground: Ground,
    /// The server's leashes that still matter, each with the input it first holds for.
    leashes: VecDeque<(u64, Leash)>,
    /// How many times the character has been spawned: the number of the current spawn, which the
    /// server's words about the character carry.
    spawns: u64,
    /// What the server will let this client's Edits cost: its own count of the server's, ticked as
    /// the character is, so that an Edit that will be turned down is known beforehand.
    budget: EditBudget,
    /// The bricks that Edits read where the store holds none (and the ground does not), made once.
    cache: BrickCache,
    /// Whether Edits leave the store's coarse levels to the caller: see [`Predictor::defer_lod`].
    lod_deferred: bool,
    /// The thread that makes the bricks that the ghost's Edit reads: see [`Predictor::warm_for`].
    warmer: Option<Warmer>,
    /// The Edit whose bricks the last job made, until [`Predictor::take_warmed`] takes it.
    warmed: Option<EditOp>,
}

/// Whether `a` and `b` are Edits of the same tool: the same mode, Brush, Material and alignment,
/// wherever they are. A ghost may trail the aim with an Edit of the same tool a little way off,
/// never with one of another (#309).
pub fn same_tool(a: &EditOp, b: &EditOp) -> bool {
    a.mode == b.mode && a.brush == b.brush && a.material == b.material && a.alignment == b.alignment
}

impl Predictor {
    /// `store` is the client's Planet, generated from the same seed as the server's.
    pub fn new(store: BrickStore) -> Self {
        let ground = Ground::new(store.source());
        Self {
            store: Arc::new(RwLock::new(store)),
            next_client_seq: 0,
            pending: VecDeque::new(),
            spent: BTreeMap::new(),
            desyncs: 0,
            character: None,
            next_input_seq: 0,
            pending_inputs: VecDeque::new(),
            body_desyncs: 0,
            fill_time: Duration::ZERO,
            ground,
            leashes: VecDeque::new(),
            spawns: 0,
            budget: EditBudget::full(),
            cache: BrickCache::new(),
            lod_deferred: false,
            warmer: None,
            warmed: None,
        }
    }

    /// From now on an Edit, or taking one back, changes level 0 of the store and no more: the
    /// coarse levels of its pyramid stay as they were over the bricks that the calls return (the
    /// bricks changed), until the caller remakes them with [`BrickStore::refresh_lod`] over those
    /// bricks, and before anything reads them. Remaking them is most of the time of a large Edit,
    /// and the client leaves it to the scene thread, which reads them.
    pub fn defer_lod(&mut self) {
        self.lod_deferred = true;
    }

    /// Makes the ground on `threads` threads instead of the machine's: it is the same at any
    /// number.
    pub fn with_ground_threads(mut self, threads: usize) -> Self {
        self.ground = self.ground.with_threads(threads);
        self
    }

    /// The ground around the character.
    pub fn ground(&self) -> &Ground {
        &self.ground
    }

    /// The character this client predicts, once it has spawned.
    pub fn character(&self) -> Option<&Character> {
        self.character.as_ref()
    }

    /// Times the server's word on the character differed from the prediction.
    pub fn body_desyncs(&self) -> u64 {
        self.body_desyncs
    }

    /// The time that has been spent making ground since the last call. It is wall-clock time,
    /// for reporting only, and no result of the simulation depends on it.
    pub fn take_fill_time(&mut self) -> Duration {
        std::mem::take(&mut self.fill_time)
    }

    /// Puts the character on the Planet at `position`, standing there. Returns the request to
    /// send to the server. Spawning again replaces the character. It does not move until the
    /// server has said how far it may go.
    pub fn spawn(&mut self, position: [f64; 3]) -> ClientMessage {
        self.character = Some(Character::spawn(Movement::default(), position, None));
        self.next_input_seq = 0;
        self.pending_inputs.clear();
        self.leashes.clear();
        self.spawns += 1;
        ClientMessage::Spawn {
            spawn: self.spawns,
            position,
        }
    }

    /// Runs one tick of the character on the local Planet, which shows it at once. Returns the
    /// request to send to the server, or `None` if the character has not spawned, or waits for the
    /// server's word on how far it may go. A tick that waits is not an input, and the server does
    /// not hear of it. The bricks that the tick asks for and the store does not hold are made
    /// first: the character never waits for ground here.
    pub fn walk(&mut self, input: MoveInput) -> Option<ClientMessage> {
        // Every call is a tick, which gives the Edit allowance its credit, as the server's does.
        self.budget.refill();
        let character = self.character.as_mut()?;
        let seq = self.next_input_seq;
        let leash = leash_at(&self.leashes, seq)
            .filter(|_| self.pending_inputs.len() < MAX_PENDING_INPUTS)?;
        character.set_leash(Some(leash));
        self.fill_time += tick_making(&read(&self.store), &mut self.ground, character, &input);
        self.next_input_seq += 1;
        self.pending_inputs.push_back(PendingInput {
            seq,
            input,
            after: *character.state(),
        });
        Some(ClientMessage::Input { seq, input })
    }

    /// Takes in where the server has the character after `applied` inputs. If that is not where
    /// this client had it, takes the server's and runs the inputs the server has not seen again
    /// from there.
    fn receive_body(&mut self, applied: u64, state: BodyState) {
        let Some(character) = self.character.as_mut() else {
            return;
        };
        let mut predicted = None;
        while self.pending_inputs.front().is_some_and(|p| p.seq < applied) {
            predicted = self.pending_inputs.pop_front().map(|p| p.after);
        }
        // The leashes from before `applied` are of no use to inputs that are run again.
        while self
            .leashes
            .get(1)
            .is_some_and(|&(from, _)| from <= applied)
        {
            self.leashes.pop_front();
        }
        // With no input applied yet (just after a spawn) the prediction is the spawn, unless the
        // server put the character somewhere else than it asked: then the character is where the
        // server says, and the ground is made there.
        if applied == 0 && predicted.is_none() {
            if self.pending_inputs.is_empty() && !character.state().identical(&state) {
                character.set_state(state);
            }
            return;
        }
        if predicted.is_some_and(|p| p.identical(&state)) {
            return;
        }
        self.body_desyncs += 1;
        character.set_state(state);
        let store = read(&self.store);
        for pending in &mut self.pending_inputs {
            character.set_leash(leash_at(&self.leashes, pending.seq));
            self.fill_time += tick_making(&store, &mut self.ground, character, &pending.input);
            pending.after = *character.state();
        }
    }

    /// Reads the Planet's bricks. Do not call this while holding another guard of the same store
    /// on this thread: a thread that waits to write would stop the second read, and so this one.
    pub fn store(&self) -> RwLockReadGuard<'_, BrickStore> {
        read(&self.store)
    }

    fn store_mut(&mut self) -> RwLockWriteGuard<'_, BrickStore> {
        self.store
            .write()
            .expect("the store's lock is not poisoned")
    }

    /// The Planet's bricks, for a thread that selects what is drawn from them, and holds more of
    /// them as a loader generates them: bricks the generator makes, never an Edit (those come
    /// through [`Predictor::edit`] and the server's word, which keep the history to take them
    /// back). It must not replace a brick that is held. Edits write to the store through this
    /// predictor, which waits for the readers it finds.
    pub fn shared_store(&self) -> SharedStore {
        Arc::clone(&self.store)
    }

    /// Edits that the server has not answered yet.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Times the server's word did not fit what this client had asked for.
    pub fn desyncs(&self) -> u64 {
        self.desyncs
    }

    /// Whether the server will not turn `op` down for something that is known here from the op
    /// alone: a Brush that is not allowed (a Smooth or Flatten over 1 m among them), or more
    /// Edits or work than the allowance that this client counts as the server's. The Voxels that
    /// the Edit changes are not known without working it out: see [`Predictor::can_change`]. The
    /// reach is not counted: it depends on where the server has the character, which is a little
    /// behind. An Edit that is not made is not counted either.
    pub fn foresee(&self, op: &EditOp) -> Result<(), RejectReason> {
        validate(op)?;
        if !self.budget.has_op() || !self.budget.has_work(work(op)) {
            return Err(RejectReason::RateLimited);
        }
        Ok(())
    }

    /// The Voxels that `op` changes here, brick by brick (see [`crate::plan_bricks_from`]):
    /// reading the Planet from the store, then the ground around the character, then a cache of
    /// what the store does not hold, so that the bricks are not made again for each Edit or each
    /// look of the ghost. The Edit is applied from this, and the ghost is made from it.
    pub fn plan_bricks(&mut self, op: &EditOp) -> Plan {
        let store = read(&self.store);
        plan_bricks_from(
            &mut Reads::new(&store)
                .with_ground(&self.ground)
                .with_cache(&mut self.cache),
            op,
        )
    }

    /// Whether the bricks that `op` reads where the store holds none are made, for a caller that
    /// does not wait for them (the ghost, which is made again for each new aim, on the frame
    /// thread). If there are few to generate it says yes, and the plan makes them. If there are
    /// many (the largest Brush at the Spawn reads some 700 bricks of ground the generator makes at
    /// 40 microseconds a brick, 13 to 18 ms on the dev box, which a frame cannot spare, #309) it
    /// has them made on the machine's threads but one, below the frame thread and above the
    /// loader's, and says no until a call after they are done, which puts them in the cache that
    /// [`Predictor::plan_bricks`] reads.
    ///
    /// One thread, kept, makes them, one job at a time, and holds no lock on the store (it makes
    /// them with the store's source, after one short look at which bricks the store would
    /// generate). A call for another `op` while a job is being made waits for it, and then makes
    /// the bricks of that `op` that the cache lacks: the bricks of every job are kept, whichever
    /// `op` it was for, so that an aim that moves a little is near what was made for the last. A
    /// brick is what the store reads whichever thread makes it, so the plan is the same.
    ///
    /// An aim that moves on faster than a job is made would never be the one a job finished for:
    /// [`Predictor::take_warmed`] says which `op` a job finished for in this call, whose plan is
    /// cheap now. It is only for the call that follows this one, and only if this one said no.
    pub fn warm_for(&mut self, op: &EditOp) -> bool {
        // What an earlier call found is not for this one, and a yes makes the plan for `op`
        // itself, which is better than any Edit that trails it.
        self.warmed = None;
        let ready = self.warm_step(op);
        if ready {
            self.warmed = None;
        }
        ready
    }

    fn warm_step(&mut self, op: &EditOp) -> bool {
        if let Some(warmer) = &mut self.warmer {
            loop {
                match warmer.done.try_recv() {
                    Ok(done) => {
                        let made = !done.bricks.is_empty();
                        for (coord, brick) in done.bricks {
                            self.cache.keep(coord, brick);
                        }
                        if warmer
                            .inflight
                            .as_ref()
                            .is_some_and(|(id, _)| *id == done.id)
                        {
                            let for_op = warmer.inflight.take().map(|(_, op)| op);
                            // A job that was stopped made nothing: no plan is cheap for it.
                            self.warmed = for_op.filter(|_| made);
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    // The thread is gone without saying: the plan makes them.
                    Err(TryRecvError::Disconnected) => {
                        self.warmer = None;
                        return true;
                    }
                }
            }
            if warmer.inflight.is_some() {
                return false;
            }
        }
        let coords = crate::brush::bricks_read(op);
        let (missing, source) = {
            let store = read(&self.store);
            let missing = Reads::new(&store)
                .with_ground(&self.ground)
                .with_cache(&mut self.cache)
                .missing(&coords);
            (missing, store.source())
        };
        let Some(source) = source else {
            return true;
        };
        if missing.len() < WARM_FROM {
            return true;
        }
        if self.warmer.is_none() {
            self.warmer = Warmer::spawn();
        }
        let sent = self
            .warmer
            .as_mut()
            .is_some_and(|warmer| warmer.submit(*op, source, missing));
        if !sent {
            self.warmer = None;
        }
        !sent
    }

    /// The Edit that a job made the bricks of in the last [`Predictor::warm_for`] call, if that
    /// call said no and a job finished in it: its plan reads only what is in the cache. It is
    /// only an Edit of the same tool as `op` (the same mode, Brush, material and alignment), so
    /// that what trails `op` is never a different kind of Edit; anything else is `None`.
    pub fn take_warmed(&mut self, op: &EditOp) -> Option<EditOp> {
        self.warmed.take().filter(|warmed| same_tool(warmed, op))
    }

    /// Whether an Edit that changes `voxels` Voxels is within what this client counts that the
    /// server will let it change.
    pub fn can_change(&self, voxels: usize) -> bool {
        self.budget.has_volume(voxels as u64)
    }

    /// Applies `op` to the local Planet right away, and counts it against the allowance. Returns
    /// the request to send to the server and the bricks that changed, in ascending order. An op
    /// that [`Predictor::foresee`] says is turned down is applied all the same, and taken back
    /// when the server says so: it is for the caller to not make one (see
    /// [`Predictor::edit_checked`]).
    pub fn edit(&mut self, op: EditOp) -> (ClientMessage, Vec<BrickCoord>) {
        let plan = self.plan_bricks(&op);
        let spent = self.spend(&op, plan.len());
        self.edit_planned(op, plan, spent)
    }

    /// [`Predictor::edit`], but not made if the server is known to turn it down for what
    /// [`Predictor::foresee`] and [`Predictor::can_change`] say: that is the reason, and nothing is
    /// applied or counted. The Edit is worked out once.
    pub fn edit_checked(
        &mut self,
        op: EditOp,
    ) -> Result<(ClientMessage, Vec<BrickCoord>), RejectReason> {
        self.foresee(&op)?;
        let plan = self.plan_bricks(&op);
        if !self.can_change(plan.len()) {
            return Err(RejectReason::VolumeLimited);
        }
        let spent = self.spend(&op, plan.len());
        Ok(self.edit_planned(op, plan, spent))
    }

    /// Counts an Edit that changes `changed` Voxels against the allowance, as the server does: an
    /// Edit and its work, then the Voxels if there are as many left.
    /// Returns what was taken besides the Edit.
    fn spend(&mut self, op: &EditOp, changed: usize) -> Spent {
        let mut spent = Spent { work: 0, volume: 0 };
        if validate(op).is_ok() {
            self.budget.take_op();
            let asked = work(op);
            if self.budget.take_work(asked) {
                spent.work = asked;
            }
            if self.budget.take_volume(changed as u64) {
                spent.volume = changed as u64;
            }
        }
        spent
    }

    fn edit_planned(
        &mut self,
        op: EditOp,
        plan: Plan,
        spent: Spent,
    ) -> (ClientMessage, Vec<BrickCoord>) {
        let client_seq = self.next_client_seq;
        self.next_client_seq += 1;
        self.spent.insert(client_seq, spent);
        let changed = self.predict_plan(client_seq, op, &plan);
        (ClientMessage::Edit { client_seq, op }, changed)
    }

    /// Takes in the server's word. Returns the bricks that changed, in ascending order.
    pub fn receive(&mut self, message: ServerMessage) -> Vec<BrickCoord> {
        match message {
            ServerMessage::Applied {
                op,
                ack: Some(client_seq),
                ..
            } => {
                // The server answers in the order it was asked, so this is the oldest, and it
                // is the Edit that was predicted.
                let expected = self
                    .pending
                    .front()
                    .is_some_and(|p| p.client_seq == client_seq && p.op == op);
                if expected {
                    self.pending.pop_front();
                    self.spent.remove(&client_seq);
                    return Vec::new();
                }
                self.spent.remove(&client_seq);
                // The server and this client disagree about what has been asked for. Trust the
                // server, and say so rather than drift unnoticed.
                debug_assert!(
                    false,
                    "ack {client_seq} does not match the oldest pending Edit"
                );
                self.desyncs += 1;
                eprintln!("desync: ack {client_seq} ({op:?}) is not the oldest pending Edit");
                self.apply_authoritative(op, Some(client_seq))
            }
            ServerMessage::Applied { op, ack: None, .. } => self.apply_authoritative(op, None),
            // What the server said about a character this client has since replaced is not about
            // this one.
            ServerMessage::Body { spawn, .. } | ServerMessage::Leash { spawn, .. }
                if spawn != self.spawns =>
            {
                Vec::new()
            }
            ServerMessage::Body { applied, state, .. } => {
                self.receive_body(applied, state);
                Vec::new()
            }
            ServerMessage::Leash { from, leash, .. } => {
                self.leashes.push_back((from, leash));
                Vec::new()
            }
            ServerMessage::Rejected { client_seq, reason } => {
                // The server takes an Edit's credit, and its work if the Edit is within what it
                // asks of the server, and the Voxels only for an Edit that it makes. What it did
                // not take of what the client counted, the client gives back, so that it does not
                // go short of what the server says it has.
                if let Some(spent) = self.spent.remove(&client_seq) {
                    self.budget.refund_volume(spent.volume);
                    if reason != RejectReason::VolumeLimited {
                        self.budget.refund_work(spent.work);
                    }
                }
                let Some(index) = self.pending.iter().position(|p| p.client_seq == client_seq)
                else {
                    return Vec::new();
                };
                let mut touched = BTreeSet::new();
                let mut again = self.revert_from(index, &mut touched).into_iter();
                again.next();
                for (client_seq, op) in again {
                    touched.extend(self.predict(client_seq, op));
                }
                touched.into_iter().collect()
            }
        }
    }

    /// Applies an Edit that the server made, under the pending ones. `settles` is the pending
    /// Edit it answers, if any, which is not applied again.
    fn apply_authoritative(&mut self, op: EditOp, settles: Option<u64>) -> Vec<BrickCoord> {
        let mut touched = BTreeSet::new();
        let deferred = self.lod_deferred;
        let again = self.revert_from(0, &mut touched);
        let mut store = self.store_mut();
        let plan = plan_bricks(&store, &op);
        touched.extend(write_edit(deferred, &mut store, &plan, None, None).bricks());
        drop(store);
        for (client_seq, op) in again {
            if Some(client_seq) != settles {
                touched.extend(self.predict(client_seq, op));
            }
        }
        touched.into_iter().collect()
    }

    /// Applies `op` as a new pending Edit and returns the bricks it changed.
    fn predict(&mut self, client_seq: u64, op: EditOp) -> Vec<BrickCoord> {
        let plan = self.plan_bricks(&op);
        self.predict_plan(client_seq, op, &plan)
    }

    /// [`Predictor::predict`] for an Edit that is already worked out.
    fn predict_plan(&mut self, client_seq: u64, op: EditOp, plan: &Plan) -> Vec<BrickCoord> {
        let mut store = self
            .store
            .write()
            .expect("the store's lock is not poisoned");
        let undo = write_edit(
            self.lod_deferred,
            &mut store,
            plan,
            Some(&self.ground),
            Some(&mut self.cache),
        );
        let changed = undo.bricks().collect();
        self.pending.push_back(Pending {
            client_seq,
            op,
            undo,
        });
        changed
    }

    /// Reverts the pending Edits from `index` on, newest first, and returns them, oldest first,
    /// so that they can be applied again. Adds the bricks reverted to `touched`.
    fn revert_from(
        &mut self,
        index: usize,
        touched: &mut BTreeSet<BrickCoord>,
    ) -> Vec<(u64, EditOp)> {
        let mut reverted = Vec::new();
        while self.pending.len() > index {
            let pending = self.pending.pop_back().expect("longer than index");
            touched.extend(pending.undo.bricks());
            if self.lod_deferred {
                pending.undo.revert_bricks(&mut self.store_mut());
            } else {
                pending.undo.revert(&mut self.store_mut());
            }
            reverted.push((pending.client_seq, pending.op));
        }
        reverted.reverse();
        reverted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apply;
    use brick_store::{Material, VoxelCoord};
    use net::{BodyId, RejectReason};

    const STONE: Material = Material(7);

    fn stone_store() -> BrickStore {
        let mut store = BrickStore::new();
        for x in -2..2 {
            store.insert(BrickCoord([x, 0, 0]), Brick::solid(STONE));
        }
        store
    }

    fn op(centre: [i32; 3]) -> EditOp {
        EditOp::dig_sphere(VoxelCoord(centre), 2)
    }

    fn applied(op: EditOp, global_seq: u64, ack: Option<u64>) -> ServerMessage {
        ServerMessage::Applied {
            global_seq,
            op,
            ack,
        }
    }

    fn rejected(client_seq: u64) -> ServerMessage {
        ServerMessage::Rejected {
            client_seq,
            reason: RejectReason::BrushTooLarge,
        }
    }

    fn hash_after(ops: &[EditOp]) -> u64 {
        let mut store = stone_store();
        for op in ops {
            apply(&mut store, op);
        }
        store.content_hash()
    }

    #[test]
    fn an_edit_shows_at_once_and_is_numbered_from_zero() {
        let mut client = Predictor::new(stone_store());
        let (first, changed) = client.edit(op([3, 3, 3]));
        assert_eq!(
            first,
            ClientMessage::Edit {
                client_seq: 0,
                op: op([3, 3, 3])
            }
        );
        assert_eq!(changed, [BrickCoord([0, 0, 0])]);
        assert_eq!(client.store().get(VoxelCoord([3, 3, 3])), None);
        let (second, _) = client.edit(op([-5, 3, 3]));
        assert!(matches!(second, ClientMessage::Edit { client_seq: 1, .. }));
        assert_eq!(client.pending(), 2);
    }

    #[test]
    fn the_client_foresees_the_rate_and_volume_limits_as_the_server_counts_them() {
        let mut client = Predictor::new(stone_store());
        let small = EditOp::dig_sphere(VoxelCoord([3, 3, 3]), 1);
        assert_eq!(client.foresee(&small), Ok(()));
        // Not allowed at all.
        let too_big = EditOp::dig_sphere(VoxelCoord([3, 3, 3]), crate::MAX_BRUSH_RADIUS + 1);
        assert_eq!(client.foresee(&too_big), Err(RejectReason::BrushTooLarge));
        // Twenty Edits in a second, and then no more until the ticks bring credit.
        for _ in 0..20 {
            assert_eq!(client.foresee(&small), Ok(()));
            client.edit(small);
        }
        assert_eq!(client.foresee(&small), Err(RejectReason::RateLimited));
        for _ in 0..3 {
            client.walk(MoveInput::default());
        }
        assert_eq!(client.foresee(&small), Ok(()));
        client.edit(small);
        assert_eq!(client.foresee(&small), Err(RejectReason::RateLimited));
    }

    /// Solid stone 96 Voxels across, round the origin: room for the biggest cube.
    fn mass() -> BrickStore {
        let mut store = BrickStore::new();
        for x in -6..6 {
            for y in -6..6 {
                for z in -6..6 {
                    store.insert(BrickCoord([x, y, z]), Brick::solid(STONE));
                }
            }
        }
        store
    }

    fn cube(mode: net::EditMode, radius: u16) -> EditOp {
        EditOp {
            body: BodyId::HOME,
            mode,
            brush: net::Brush {
                shape: net::Shape::Cube,
                radius,
            },
            centre: VoxelCoord([0, 0, 0]),
            material: STONE,
            alignment: net::Alignment::World,
            rotation: 0,
        }
    }

    #[test]
    fn the_client_foresees_that_a_second_big_edit_changes_more_voxels_than_it_may() {
        let mut client = Predictor::new(mass());
        // The biggest cube, 81 Voxels a side, dug out of the stone: 531 441 Voxels changed, of 576 000.
        let big = cube(net::EditMode::Dig, crate::MAX_BRUSH_RADIUS);
        assert_eq!(client.foresee(&big), Ok(()));
        let (_, changed) = client.edit_checked(big).unwrap();
        assert!(!changed.is_empty());
        // Another is not made: it is not worked out against the Planet, which stays as it is.
        let hash = client.store().content_hash();
        assert_eq!(
            client.edit_checked(cube(net::EditMode::Place, crate::MAX_BRUSH_RADIUS)),
            Err(RejectReason::VolumeLimited)
        );
        assert_eq!(client.store().content_hash(), hash);
        assert_eq!(client.pending(), 1, "and it is not asked of the server");
        // A small one fits what is left (44 559 Voxels): a cube of 9 changes 729.
        assert!(client.edit_checked(cube(net::EditMode::Place, 4)).is_ok());
        // The ticks bring it back, 64 000 Voxels a second.
        for _ in 0..60 {
            client.walk(MoveInput::default());
        }
        assert!(client.can_change(100_000) && !client.can_change(110_000));
    }

    /// What the allowance is after making `op` and being told `reason`, worked out as the server
    /// does: it took the Edit's credit; the work, if the Edit was within what it asks of the
    /// server; and the Voxels, only if it made the Edit.
    fn server_took(op: &EditOp, reason: Option<RejectReason>, changed: u64) -> EditBudget {
        let mut budget = EditBudget::full();
        budget.take_op();
        let asked_work = !matches!(
            reason,
            Some(
                RejectReason::RateLimited
                    | RejectReason::OutOfReach
                    | RejectReason::BrushTooLarge
                    | RejectReason::OutOfRange
                    | RejectReason::BadRotation
                    | RejectReason::UnknownMaterial
                    | RejectReason::TooSoon
            )
        );
        if asked_work {
            budget.take_work(work(op));
        }
        if reason.is_none() {
            budget.take_volume(changed);
        }
        budget
    }

    #[test]
    fn a_reject_gives_the_client_back_what_the_server_did_not_take() {
        let big = cube(net::EditMode::Dig, crate::MAX_BRUSH_RADIUS);
        for reason in [
            RejectReason::RateLimited,
            RejectReason::OutOfReach,
            RejectReason::TooSoon,
            RejectReason::VolumeLimited,
        ] {
            let mut client = Predictor::new(mass());
            let (_, changed) = client.edit_checked(big).unwrap();
            assert!(!changed.is_empty());
            // The Edit is out of the allowance: the Voxels, the work and the credit.
            assert!(!client.can_change(50_000));
            client.receive(rejected_with(0, reason));
            assert_eq!(
                client.budget,
                server_took(&big, Some(reason), 0),
                "{reason:?}"
            );
            assert_eq!(client.pending(), 0);
        }
        // For a rate or a reach that is the credit and nothing else, so the client does not hold
        // back a big Brush for seconds while the server has all of its allowance.
        let mut client = Predictor::new(mass());
        client.edit_checked(big).unwrap();
        client.receive(rejected_with(0, RejectReason::RateLimited));
        assert!(client.foresee(&big).is_ok() && client.can_change(531_441));
    }

    #[test]
    fn what_the_server_made_is_not_given_back_and_a_reject_is_given_back_once() {
        let big = cube(net::EditMode::Dig, crate::MAX_BRUSH_RADIUS);
        let mut client = Predictor::new(mass());
        let (_, changed) = client.edit_checked(big).unwrap();
        let after = client.budget;
        assert!(!changed.is_empty());
        // Acked: it was made, and the allowance stays as spent.
        client.receive(applied(big, 1, Some(0)));
        assert_eq!(client.budget, after);
        assert_eq!(client.budget, server_took(&big, None, 531_441));
        // A reject for an Edit that is no longer pending (or told twice) gives back nothing more.
        client.receive(rejected_with(0, RejectReason::RateLimited));
        assert_eq!(client.budget, after);
        let mut other = Predictor::new(mass());
        other.edit_checked(big).unwrap();
        other.receive(rejected_with(0, RejectReason::RateLimited));
        let once = other.budget;
        other.receive(rejected_with(0, RejectReason::RateLimited));
        assert_eq!(other.budget, once);
        // A rest is more than a full allowance: nothing is given back past it.
        other.edit_checked(big).unwrap();
        for _ in 0..600 {
            other.walk(MoveInput::default());
        }
        assert_eq!(other.budget, EditBudget::full());
        other.receive(rejected_with(1, RejectReason::VolumeLimited));
        assert_eq!(other.budget, EditBudget::full());
    }

    /// A reject of Edit number `client_seq`, for `reason`.
    fn rejected_with(client_seq: u64, reason: RejectReason) -> ServerMessage {
        ServerMessage::Rejected { client_seq, reason }
    }

    #[test]
    fn the_client_foresees_the_work_that_a_smooth_asks_and_that_one_over_1_m_is_too_big() {
        let mut client = Predictor::new(mass());
        let smooth = cube(net::EditMode::Smooth, crate::MAX_SMOOTH_RADIUS);
        // 6 times 68 921: six of them are 2.48 million of the 2.88 million, and they change nothing.
        for _ in 0..6 {
            assert_eq!(client.foresee(&smooth), Ok(()));
            client.edit(smooth);
        }
        assert_eq!(client.foresee(&smooth), Err(RejectReason::RateLimited));
        // Not Voxels changed: a Dig of a small cube is not afforded for lack of work either, but
        // that left is 400 000 units.
        assert_eq!(client.foresee(&cube(net::EditMode::Dig, 8)), Ok(()));
        assert_eq!(
            client.foresee(&cube(net::EditMode::Dig, crate::MAX_BRUSH_RADIUS)),
            Err(RejectReason::RateLimited)
        );
        assert!(client.can_change(crate::VOXEL_BURST as usize - 1));
        assert_eq!(
            client.foresee(&cube(net::EditMode::Smooth, crate::MAX_SMOOTH_RADIUS + 1)),
            Err(RejectReason::BrushTooLarge)
        );
        assert_eq!(
            client.foresee(&cube(net::EditMode::Flatten, crate::MAX_SMOOTH_RADIUS + 1)),
            Err(RejectReason::BrushTooLarge)
        );
    }

    /// The stone store with a pyramid of two coarse levels.
    fn stone_pyramid() -> BrickStore {
        let mut store = stone_store();
        store.build_lod(2);
        store
    }

    #[test]
    fn leaving_the_coarse_levels_to_the_caller_makes_the_levels_that_making_them_at_once_does() {
        let (mut now, mut later) = (
            Predictor::new(stone_pyramid()),
            Predictor::new(stone_pyramid()),
        );
        later.defer_lod();
        // What the caller does with the bricks that a call says changed, here as the scene thread
        // does: remake the levels over them. Until then they are stale.
        let remake = |later: &Predictor, touched: &[BrickCoord]| {
            let shared = later.shared_store();
            let mut store = shared.write().unwrap();
            store.refresh_lod(touched.iter().copied());
        };
        let same = |now: &Predictor, later: &Predictor, what: &str| {
            let (a, b) = (now.store(), later.store());
            assert_eq!(a.content_hash(), b.content_hash(), "{what}");
            assert_eq!(a.lod_hash(), b.lod_hash(), "{what}");
        };
        // Two overlapping Edits, one of them unrefreshed when the next is made.
        let (first, second) = (op([3, 3, 3]), op([5, 4, 3]));
        let (_, touched) = now.edit(first);
        let (_, deferred) = later.edit(first);
        assert_eq!(touched, deferred);
        assert_ne!(
            now.store().lod_hash(),
            later.store().lod_hash(),
            "not made yet"
        );
        now.edit(second);
        let (_, deferred_too) = later.edit(second);
        remake(&later, &[deferred, deferred_too].concat());
        same(&now, &later, "two Edits");
        // The first is turned down: the second stays on top of nothing, as the prediction says.
        let (touched, deferred) = (now.receive(rejected(0)), later.receive(rejected(0)));
        assert_eq!(touched, deferred);
        remake(&later, &deferred);
        same(&now, &later, "after a reject");
        // The server's own Edit goes under the pending one.
        let other = op([-6, 2, 2]);
        let (touched, deferred) = (
            now.receive(applied(other, 1, None)),
            later.receive(applied(other, 1, None)),
        );
        assert_eq!(touched, deferred);
        remake(&later, &deferred);
        same(&now, &later, "after another's Edit");
        // And the last, taken back.
        let (touched, deferred) = (now.receive(rejected(1)), later.receive(rejected(1)));
        assert_eq!(touched, deferred);
        remake(&later, &deferred);
        same(&now, &later, "after the last reject");
        assert_eq!(later.store().content_hash(), hash_after(&[other]));
    }

    #[test]
    fn an_ack_keeps_the_change_and_settles_it() {
        let mut client = Predictor::new(stone_store());
        client.edit(op([3, 3, 3]));
        let after = client.store().content_hash();
        assert!(
            client
                .receive(applied(op([3, 3, 3]), 1, Some(0)))
                .is_empty()
        );
        assert_eq!(client.pending(), 0);
        assert_eq!(client.store().content_hash(), after);
        assert_eq!(after, hash_after(&[op([3, 3, 3])]));
    }

    #[test]
    fn a_dig_that_is_too_soon_rolls_the_change_back_like_any_reject() {
        let mut client = Predictor::new(stone_store());
        let before = client.store().content_hash();
        client.edit(op([3, 3, 3]));
        client.edit(op([-3, 3, 3]));
        let reject = rejected_with(0, RejectReason::TooSoon);
        assert!(!client.receive(reject).is_empty());
        assert_eq!(client.pending(), 1, "the later Dig stays");
        assert_eq!(client.store().content_hash(), hash_after(&[op([-3, 3, 3])]));
        client.receive(rejected_with(1, RejectReason::TooSoon));
        assert_eq!(client.pending(), 0);
        assert_eq!(client.store().content_hash(), before);
    }

    #[test]
    fn a_reject_rolls_the_change_back() {
        let mut client = Predictor::new(stone_store());
        let before = client.store().content_hash();
        client.edit(op([3, 3, 3]));
        assert_eq!(client.receive(rejected(0)), [BrickCoord([0, 0, 0])]);
        assert_eq!(client.pending(), 0);
        assert_eq!(client.store().content_hash(), before);
    }

    #[test]
    fn rejecting_an_older_edit_keeps_the_newer_ones_applied_on_top() {
        let mut client = Predictor::new(stone_store());
        // Overlapping Edits in one brick, so that their order matters to the bricks' history.
        client.edit(op([3, 3, 3]));
        client.edit(op([5, 3, 3]));
        client.edit(op([-3, 3, 3]));
        client.receive(rejected(0));
        assert_eq!(client.pending(), 2);
        assert_eq!(
            client.store().content_hash(),
            hash_after(&[op([5, 3, 3]), op([-3, 3, 3])])
        );
        client.receive(applied(op([5, 3, 3]), 1, Some(1)));
        client.receive(applied(op([-3, 3, 3]), 2, Some(2)));
        assert_eq!(client.pending(), 0);
    }

    #[test]
    fn another_clients_edit_goes_under_the_pending_ones() {
        let mut client = Predictor::new(stone_store());
        client.edit(op([3, 3, 3]));
        // The server ordered the other client's Edit first.
        let changed = client.receive(applied(op([5, 3, 3]), 1, None));
        assert_eq!(changed, [BrickCoord([0, 0, 0])]);
        assert_eq!(client.pending(), 1);
        client.receive(applied(op([3, 3, 3]), 2, Some(0)));
        assert_eq!(
            client.store().content_hash(),
            hash_after(&[op([5, 3, 3]), op([3, 3, 3])])
        );
    }

    #[test]
    fn another_clients_edit_with_nothing_pending_changes_just_what_it_dug() {
        let mut client = Predictor::new(stone_store());
        assert_eq!(
            client.receive(applied(op([-9, 3, 3]), 1, None)),
            [BrickCoord([-2, 0, 0]), BrickCoord([-1, 0, 0])]
        );
    }

    /// In a debug build an unexpected ack is a bug and stops the run; in a release build it is
    /// applied as the server's Edit and counted.
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "does not match the oldest pending Edit")]
    fn an_ack_that_is_not_the_oldest_pending_edit_is_a_bug_in_debug_builds() {
        let mut client = Predictor::new(stone_store());
        client.edit(op([3, 3, 3]));
        client.edit(op([5, 3, 3]));
        client.receive(applied(op([5, 3, 3]), 1, Some(1)));
    }

    #[test]
    #[cfg(not(debug_assertions))]
    fn an_ack_that_is_not_the_oldest_pending_edit_is_applied_as_the_servers_and_counted() {
        let mut client = Predictor::new(stone_store());
        client.edit(op([3, 3, 3]));
        client.edit(op([5, 3, 3]));
        // The server skipped our first Edit: it made the second, and we still predict the first.
        client.receive(applied(op([5, 3, 3]), 1, Some(1)));
        assert_eq!(client.desyncs(), 1);
        assert_eq!(client.pending(), 1);
        assert_eq!(
            client.store().content_hash(),
            hash_after(&[op([5, 3, 3]), op([3, 3, 3])])
        );
        // An ack with nothing pending is the same: the server made that Edit.
        let mut client = Predictor::new(stone_store());
        client.receive(applied(op([5, 3, 3]), 1, Some(0)));
        assert_eq!(client.desyncs(), 1);
        assert_eq!(client.store().content_hash(), hash_after(&[op([5, 3, 3])]));
    }

    #[test]
    fn matching_acks_are_not_desyncs() {
        let mut client = Predictor::new(stone_store());
        client.edit(op([3, 3, 3]));
        client.receive(applied(op([3, 3, 3]), 1, Some(0)));
        assert_eq!(client.desyncs(), 0);
    }

    #[test]
    fn a_reject_for_an_edit_not_pending_is_ignored() {
        let mut client = Predictor::new(stone_store());
        let before = client.store().content_hash();
        assert!(client.receive(rejected(7)).is_empty());
        assert_eq!(client.store().content_hash(), before);
    }

    /// Stone below y = 0: a flat Planet, as a source.
    #[derive(Debug)]
    struct Flat;

    impl brick_store::BrickSource for Flat {
        fn brick(&self, _level: usize, coord: BrickCoord) -> Brick {
            if coord.0[1] < 0 {
                Brick::solid(STONE)
            } else {
                Brick::AIR
            }
        }
    }

    fn flat_store() -> BrickStore {
        let mut store = BrickStore::new();
        store.set_source(Flat);
        store
    }

    fn forward() -> MoveInput {
        MoveInput {
            forward: 1,
            heading: [1.0, 0.0, 0.0],
            ..MoveInput::default()
        }
    }

    const START: [f64; 3] = [0.0, 3.0, 0.0];

    fn ball(radius: f64) -> Leash {
        Leash {
            centre: [4.0, 4.0, 4.0],
            radius,
        }
    }

    /// A ground that holds the whole ball around `position`, made before anything asks of it:
    /// what the server's is, and what the client's must end as.
    fn whole_ground(store: &BrickStore, position: [f64; 3]) -> Ground {
        let mut ground = Ground::new(store.source());
        ground.follow(position);
        while !ground.is_complete() {
            ground.fill();
        }
        ground
    }

    #[test]
    fn the_character_waits_for_the_servers_leash_and_never_for_its_ground() {
        let mut client = Predictor::new(flat_store());
        assert!(client.walk(forward()).is_none(), "not spawned");
        client.spawn(START);
        assert!(client.walk(forward()).is_none(), "no leash yet");
        assert_eq!(client.ground().generated(), 0, "made ground while waiting");
        client.receive(ServerMessage::Leash {
            spawn: 1,
            from: 0,
            leash: ball(f64::from(crate::ground::REACH)),
        });
        // The first tick goes, making what it touches and no more.
        assert!(matches!(
            client.walk(forward()),
            Some(ClientMessage::Input { seq: 0, .. })
        ));
        let made = client.ground().generated();
        assert!((1..200).contains(&made), "made {made} bricks");
        let mut reference = Character::spawn(
            Movement::default(),
            START,
            Some(ball(f64::from(crate::ground::REACH))),
        );
        let store = client.store();
        let ground = whole_ground(&store, START);
        reference.tick(&Footing::new(&store, &ground), &forward());
        assert!(
            client
                .character()
                .unwrap()
                .state()
                .identical(reference.state())
        );
    }

    /// The client has run ahead of a leash that the server then says holds from input 20: when
    /// the server corrects it, the inputs run again are held by it from that one, and not before
    /// or after.
    #[test]
    fn a_leash_holds_from_the_input_the_server_said_when_inputs_are_run_again() {
        // What the client should end at, if the inputs from `applied` on are held to `late` from
        // input `from`.
        let rerun = |client: &Predictor, inputs: &[MoveInput], from: usize| {
            let applied = 10;
            let mut character = Character::spawn(Movement::default(), START, Some(ball(80.0)));
            let store = client.store();
            let ground = whole_ground(&store, START);
            let footing = Footing::new(&store, &ground);
            for input in &inputs[..applied] {
                character.tick(&footing, input);
            }
            let mut told = *character.state();
            told.position[0] += 1.0;
            character.set_state(told);
            for (seq, input) in inputs.iter().enumerate().skip(applied) {
                character.set_leash(Some(ball(if seq < from { 80.0 } else { 14.0 })));
                character.tick(&footing, input);
            }
            (told, *character.state())
        };

        let mut client = Predictor::new(flat_store());
        client.spawn(START);
        client.receive(ServerMessage::Leash {
            spawn: 1,
            from: 0,
            leash: ball(f64::from(crate::ground::REACH)),
        });
        let mut inputs = Vec::new();
        while inputs.len() < 60 {
            if client.walk(forward()).is_some() {
                inputs.push(forward());
            }
        }
        let (told, want) = rerun(&client, &inputs, 20);
        // The same, if the leash held a tick sooner or later, would end up elsewhere.
        assert!(!rerun(&client, &inputs, 19).1.identical(&want));
        assert!(!rerun(&client, &inputs, 21).1.identical(&want));

        client.receive(ServerMessage::Leash {
            spawn: 1,
            from: 20,
            leash: ball(14.0),
        });
        client.receive(ServerMessage::Body {
            spawn: 1,
            applied: 10,
            state: told,
        });
        assert_eq!(client.body_desyncs(), 1);
        let now = client.character().unwrap().state();
        assert!(now.identical(&want), "{now:?}\n{want:?}");
    }

    #[test]
    fn the_character_goes_where_the_server_put_it_when_that_is_not_where_it_asked() {
        let mut client = Predictor::new(flat_store());
        client.spawn(START);
        let mut put = *client.character().unwrap().state();
        put.position = [10.0, 3.0, 0.0];
        client.receive(ServerMessage::Body {
            spawn: 1,
            applied: 0,
            state: put,
        });
        assert!(client.character().unwrap().state().identical(&put));
        // Not a desync, which is a prediction that was wrong.
        assert_eq!(client.body_desyncs(), 0);
        // The ground is made at the place, and the walk goes on from it.
        client.receive(ServerMessage::Leash {
            spawn: 1,
            from: 0,
            leash: Leash {
                centre: [10.0, 3.0, 0.0],
                radius: 80.0,
            },
        });
        assert!(client.walk(forward()).is_some());
        let under = VoxelCoord([10, -1, 0]).brick();
        assert!(client.ground().get(under).is_some());
    }

    #[test]
    fn inputs_the_server_has_not_dealt_with_are_bounded_and_the_character_waits_at_the_bound() {
        let mut client = Predictor::new(flat_store());
        client.spawn(START);
        client.receive(ServerMessage::Leash {
            spawn: 1,
            from: 0,
            leash: ball(f64::from(crate::ground::REACH)),
        });
        // The server says nothing more: the client sends no more than the bound.
        let sent = (0..MAX_PENDING_INPUTS * 3)
            .filter(|_| client.walk(forward()).is_some())
            .count();
        assert_eq!(sent, MAX_PENDING_INPUTS);
        // Its word frees room, and the numbering goes on without a gap.
        let mut told = *client.character().unwrap().state();
        told.position[0] += 1.0;
        client.receive(ServerMessage::Body {
            spawn: 1,
            applied: 100,
            state: told,
        });
        let next = (0..10).find_map(|_| client.walk(forward()));
        assert!(matches!(
            next,
            Some(ClientMessage::Input { seq, .. }) if seq == MAX_PENDING_INPUTS as u64
        ));
    }

    #[test]
    fn what_the_server_said_about_an_earlier_spawn_is_ignored() {
        let mut client = Predictor::new(flat_store());
        client.spawn(START);
        client.spawn(START);
        // In flight for the first spawn when the second was made.
        client.receive(ServerMessage::Leash {
            spawn: 1,
            from: 0,
            leash: ball(f64::from(crate::ground::REACH)),
        });
        let mut elsewhere = *client.character().unwrap().state();
        elsewhere.position[0] += 9.0;
        client.receive(ServerMessage::Body {
            spawn: 1,
            applied: 0,
            state: elsewhere,
        });
        assert_eq!(client.body_desyncs(), 0);
        for _ in 0..200 {
            assert!(client.walk(forward()).is_none(), "no leash for this spawn");
        }
        client.receive(ServerMessage::Leash {
            spawn: 2,
            from: 0,
            leash: ball(f64::from(crate::ground::REACH)),
        });
        assert!((0..200).any(|_| client.walk(forward()).is_some()));
    }

    #[test]
    fn inputs_run_again_where_the_ground_is_not_held_make_only_what_they_touch_first() {
        let mut client = Predictor::new(flat_store());
        client.spawn(START);
        client.receive(ServerMessage::Leash {
            spawn: 1,
            from: 0,
            leash: ball(24.0),
        });
        for _ in 0..6 {
            assert!(client.walk(forward()).is_some());
        }
        client.take_fill_time();
        let made = client.ground().generated();
        // The server turned out to have moved the character and its leash a long way, from the
        // third input.
        let far = Leash {
            centre: [200.0, 4.0, 4.0],
            radius: 40.0,
        };
        client.receive(ServerMessage::Leash {
            spawn: 1,
            from: 2,
            leash: far,
        });
        let mut elsewhere = *client.character().unwrap().state();
        elsewhere.position = [200.0, 3.0, 0.0];
        client.receive(ServerMessage::Body {
            spawn: 1,
            applied: 2,
            state: elsewhere,
        });
        assert_eq!(client.body_desyncs(), 1);
        let made = client.ground().generated() - made;
        assert!((1..200).contains(&made), "made {made} bricks");
        // The ground made was timed; taking the time empties it.
        assert!(client.take_fill_time() > Duration::ZERO);
        assert_eq!(client.take_fill_time(), Duration::ZERO);
        let mut reference = Character::spawn(Movement::default(), START, Some(far));
        reference.set_state(elsewhere);
        let store = client.store();
        let ground = whole_ground(&store, elsewhere.position);
        for _ in 2..6 {
            reference.tick(&Footing::new(&store, &ground), &forward());
        }
        assert!(
            client
                .character()
                .unwrap()
                .state()
                .identical(reference.state())
        );
    }

    /// Stone below y = 0 and a rough top at y = 0: a brick that the source makes, as the store
    /// reads one that it does not hold.
    #[derive(Debug)]
    struct Hills;

    impl brick_store::BrickSource for Hills {
        fn brick(&self, _level: usize, coord: BrickCoord) -> Brick {
            match coord.0[1] {
                ..0 => Brick::solid(STONE),
                0 => {
                    let mut brick = Brick::AIR;
                    for x in 0..8u8 {
                        for z in 0..8u8 {
                            let height =
                                1 + (i32::from(x) + i32::from(z) + coord.0[0]).rem_euclid(5);
                            for y in 0..height as u8 {
                                brick.set([x, y, z], Some(STONE));
                            }
                        }
                    }
                    brick
                }
                _ => Brick::AIR,
            }
        }
    }

    fn hills_predictor() -> Predictor {
        let mut store = BrickStore::new();
        store.set_source(Hills);
        Predictor::new(store)
    }

    #[test]
    fn the_bricks_an_edit_reads_are_made_on_other_threads_and_the_plan_is_what_it_is_without() {
        let big = EditOp::dig_sphere(VoxelCoord([20, 3, 20]), 40);
        let mut warmed = hills_predictor();
        // Many bricks are missing: the first call starts them and says no, and a call says yes
        // once they are in the cache.
        assert!(
            !warmed.warm_for(&big),
            "the bricks are made, not waited for"
        );
        let began = Instant::now();
        while !warmed.warm_for(&big) {
            assert!(
                began.elapsed() < Duration::from_secs(30),
                "the bricks are made"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        // They are in the cache now, so that nothing is missing, and the plan is what it is
        // where nothing was made ahead.
        assert!(warmed.warm_for(&big));
        let mut plain = hills_predictor();
        assert_eq!(warmed.plan_bricks(&big), plain.plan_bricks(&big));
        // An Edit that reads few bricks is made by its plan, at once.
        let small = EditOp::dig_sphere(VoxelCoord([4, 4, 4]), 1);
        assert!(hills_predictor().warm_for(&small));
    }

    /// Ground under y = 0 and nothing over it, with a Plant pass that fills the upper half of
    /// every brick of level 0 with soil (#431). It counts the bricks of level 0 that the thread
    /// `caller` makes.
    #[derive(Clone, Debug)]
    struct Waiting {
        caller: std::thread::ThreadId,
        made_here: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl brick_store::BrickSource for Waiting {
        fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
            if level == 0 && std::thread::current().id() == self.caller {
                self.made_here.fetch_add(1, Ordering::Relaxed);
            }
            let mut brick = self.ground_brick(level, coord);
            if level == 0 {
                let mut upper = [0u64; 8];
                upper[4..].iter_mut().for_each(|word| *word = u64::MAX);
                brick.fill(&upper, planet_gen::SOIL);
            }
            brick
        }
        fn two_pass(&self, level: usize) -> bool {
            level == 0
        }
        fn ground_brick(&self, _level: usize, coord: BrickCoord) -> Brick {
            if coord.0[1] < 0 {
                Brick::solid(planet_gen::ROCK)
            } else {
                Brick::AIR
            }
        }
        fn plant_brick(&self, level: usize, coord: BrickCoord) -> Brick {
            self.brick(level, coord)
        }
        fn has_plants(&self, level: usize, _coord: BrickCoord, _ground: &Brick) -> bool {
            level == 0
        }
    }

    /// The level-1 bricks over every brick that the Edits of the test below read.
    fn waiting_parents() -> impl Iterator<Item = BrickCoord> {
        (-4..=4)
            .flat_map(|x| (-4..=4).flat_map(move |y| (-4..=4).map(move |z| BrickCoord([x, y, z]))))
    }

    fn waiting_store(source: &Waiting) -> BrickStore {
        let mut store = BrickStore::new();
        store.set_source(source.clone());
        store.build_lod(1);
        store.stream_from(1);
        store
    }

    /// Holds the ground pass of every brick under [`waiting_parents`]: they then wait for their
    /// Plants.
    fn hold_ground_pass(store: &mut BrickStore) {
        let source = store.source().expect("it has a source");
        for parent in waiting_parents() {
            let (ground, plants, _) =
                brick_store::children_generated_plants(&*source, 1, parent, |_| false);
            store.hold_ground_children_with_water(1, parent, ground, &[], &plants);
        }
    }

    /// Bricks that wait for their Plants are made for the ghost on other threads, as any that
    /// the store does not hold, and are not made again for the plan or under the write lock
    /// (#144, #309).
    #[test]
    fn bricks_that_wait_for_their_plants_are_made_off_the_calling_thread() {
        let op = EditOp::dig_sphere(VoxelCoord([20, 3, 20]), 40);
        let source = Waiting {
            caller: std::thread::current().id(),
            made_here: Arc::default(),
        };
        let made_here = || source.made_here.swap(0, Ordering::Relaxed);
        let coords = crate::brush::bricks_read(&op);
        // What the server does, which has no passes: every brick is held whole.
        let mut whole = BrickStore::new();
        whole.set_source(source.clone());
        for &coord in &coords {
            whole.insert(coord, brick_store::BrickSource::brick(&source, 0, coord));
        }
        apply(&mut whole, &op);

        // What comes between the plan and the write: nothing, the Plant passes, or the ground
        // passes of a store that had none when the plan was made.
        for between in ["nothing", "the Plant passes", "the ground passes"] {
            let ground_first = between != "the ground passes";
            let mut store = waiting_store(&source);
            if ground_first {
                hold_ground_pass(&mut store);
                assert!(coords.iter().all(|&c| store.plant_pending(0, c)));
                assert!(coords.iter().any(|&c| store.brick(c).is_some()));
                assert!(coords.iter().any(|&c| store.brick(c).is_none()));
            }
            let mut predictor = Predictor::new(store);
            predictor.defer_lod();
            assert!(!predictor.warm_for(&op), "the bricks are made elsewhere");
            let began = Instant::now();
            while !predictor.warm_for(&op) {
                assert!(began.elapsed() < Duration::from_secs(30), "they are made");
                std::thread::sleep(Duration::from_millis(1));
            }
            made_here();
            let plan = predictor.plan_bricks(&op);
            assert_eq!(made_here(), 0, "{between}: the plan");
            match between {
                "the Plant passes" => {
                    let mut store = predictor.store.write().unwrap();
                    for &coord in &coords {
                        let brick = brick_store::BrickSource::brick(&source, 0, coord);
                        assert!(store.apply_plant(0, coord, brick, false));
                    }
                }
                "the ground passes" => hold_ground_pass(&mut predictor.store.write().unwrap()),
                _ => {}
            }
            made_here();
            let changed = predictor.predict_plan(0, op, &plan);
            assert_eq!(made_here(), 0, "{between}: the write");
            assert!(!changed.is_empty());
            let store = predictor.store.read().unwrap();
            for &coord in &changed {
                assert!(!store.plant_pending(0, coord));
                assert_eq!(
                    *store.brick_at(0, coord),
                    *whole.brick_at(0, coord),
                    "{between}: {coord:?} keeps its plants"
                );
            }
        }
    }

    /// Calls `warm_for` until it says yes.
    fn warmed_up(predictor: &mut Predictor, op: &EditOp) {
        let began = Instant::now();
        while !predictor.warm_for(op) {
            assert!(
                began.elapsed() < Duration::from_secs(30),
                "the bricks are made"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn what_was_made_for_one_aim_is_kept_for_the_next_and_only_one_job_runs_at_a_time() {
        let a = EditOp::dig_sphere(VoxelCoord([20, 3, 20]), 40);
        let b = EditOp::dig_sphere(VoxelCoord([60, 3, 20]), 40);
        let mut predictor = hills_predictor();
        assert!(!predictor.warm_for(&a));
        // Another aim while the first is made: it waits, and starts no second job.
        assert!(!predictor.warm_for(&b));
        assert_eq!(
            predictor.warmer.as_ref().map(|w| w.next_id),
            Some(1),
            "one job at a time"
        );
        // While `b` is asked for, the job that finishes is the one for `a`: that is the Edit
        // whose plan is cheap, for an aim that has moved on.
        let began = Instant::now();
        let mut finished = None;
        while !predictor.warm_for(&b) {
            assert!(
                began.elapsed() < Duration::from_secs(30),
                "the bricks are made"
            );
            finished = finished.or(predictor.take_warmed(&b));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(finished.is_none_or(|op| op == a));
        // The bricks of the job for `a` are in the cache, though `b` was asked for since, and the
        // job for `b` made what was left.
        let kept = predictor.cache.len();
        assert!(kept > 0);
        let coords = crate::brush::bricks_read(&a);
        let store = read(&predictor.store);
        let lacks = Reads::new(&store)
            .with_cache(&mut predictor.cache)
            .missing(&coords);
        drop(store);
        assert!(
            lacks.len() < coords.len(),
            "{} of {}",
            lacks.len(),
            coords.len()
        );
        warmed_up(&mut predictor, &a);
        assert!(predictor.cache.len() >= kept);
        // The plan for either is what it is where nothing was made ahead.
        for op in [&a, &b] {
            assert_eq!(predictor.plan_bricks(op), hills_predictor().plan_bricks(op));
        }
    }

    #[test]
    fn what_a_job_finished_for_is_not_offered_to_a_later_aim_that_needs_a_job() {
        let a = EditOp::dig_sphere(VoxelCoord([20, 3, 20]), 40);
        let far = EditOp::dig_sphere(VoxelCoord([200, 3, 200]), 40);
        let mut p = hills_predictor();
        warmed_up(&mut p, &a);
        // The job for `a` finished in a call that said yes: it is not for any later aim.
        assert!(!p.warm_for(&far));
        assert_eq!(p.take_warmed(&far), None);
    }

    #[test]
    fn a_trailing_edit_is_of_the_tool_of_the_aim_it_trails() {
        let a = EditOp::dig_sphere(VoxelCoord([20, 3, 20]), 40);
        let mut place = EditOp::dig_sphere(VoxelCoord([200, 3, 200]), 40);
        place.mode = net::EditMode::Place;
        let same_tool = EditOp::dig_sphere(VoxelCoord([200, 3, 200]), 40);
        let mut p = hills_predictor();
        // The job for `a` finishes while another aim is asked for, which needs a job of its own.
        assert!(!p.warm_for(&a));
        let began = Instant::now();
        let mut got = None;
        while got.is_none() {
            assert!(began.elapsed() < Duration::from_secs(30));
            assert!(!p.warm_for(&place) || p.warmer.is_none());
            got = p.warmed;
            if got.is_none() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        // A Dig does not trail a Place, and the same tool does trail.
        assert_eq!(p.take_warmed(&place), None);
        p.warmed = Some(a);
        assert_eq!(p.take_warmed(&same_tool), Some(a));
    }

    #[test]
    fn a_job_that_was_stopped_before_it_began_is_still_answered() {
        let warmer = Warmer::spawn().unwrap();
        let store = hills_predictor().store;
        let source = read(&store).source().unwrap();
        // A newer job is the one to make, so this one is skipped: the thread says so, or an
        // `inflight` that waits for it would never clear.
        warmer.newest.store(7, Ordering::Release);
        warmer
            .jobs
            .send(WarmJob {
                id: 1,
                source,
                coords: vec![BrickCoord([0, 0, 0])],
            })
            .unwrap();
        let done = warmer
            .done
            .recv_timeout(Duration::from_secs(30))
            .expect("the thread answers");
        assert_eq!((done.id, done.bricks.len()), (1, 0));
    }

    #[test]
    fn a_job_makes_no_bricks_for_a_predictor_that_is_gone() {
        let a = EditOp::dig_sphere(VoxelCoord([20, 3, 20]), 40);
        let mut predictor = hills_predictor();
        assert!(!predictor.warm_for(&a));
        let newest = Arc::clone(&predictor.warmer.as_ref().unwrap().newest);
        drop(predictor);
        assert_eq!(newest.load(Ordering::Acquire), u64::MAX);
    }
}
