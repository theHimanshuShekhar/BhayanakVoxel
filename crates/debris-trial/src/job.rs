//! Felling as a job spread over ticks (#695): find the tree's Voxels, take them out of the ground
//! and build the body's own bricks, while the tree still stands. In the last tick the ground loses
//! the tree and the body appears, in one step.
//!
//! The rule for an Edit while the job runs:
//! - an Edit to a Voxel of the tree waits, and goes to the body when it starts to fall;
//! - any other Edit happens at once, and the swap rebuilds its brick from the ground as it is then.
//!
//! The job never starts again, so it always ends.

use crate::fast::{self, BRICKS, Near};
use crate::graph::Graph;
use crate::grid::*;
use crate::scene::{CUT_AT, CUT_THICK, M, voxel};
use crate::search::Rules;
use crate::shapes::{self, Field, Part, Sums};
use brick_store::{Brick, BrickCoord, BrickStore, Material, VoxelCoord, VoxelMask};
use planet_gen::planet::{Planet, ProtoTree};
use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The main thread's time for copying bricks, in one tick.
const COPY: Duration = Duration::from_millis(3);
/// The main thread's time for moving the new bricks into the store, in one tick.
const FOLD: Duration = Duration::from_millis(1);

/// The ground, and over it the bricks of a felling that just ended, until they are moved in.
pub struct Ground {
    pub store: BrickStore,
    staged: FastMap<[i32; 3], Brick>,
    order: Vec<[i32; 3]>,
}

impl Ground {
    pub fn new(store: BrickStore) -> Ground {
        Ground {
            store,
            staged: FastMap::default(),
            order: Vec::new(),
        }
    }

    pub fn brick(&self, c: [i32; 3]) -> Option<&Brick> {
        self.staged
            .get(&c)
            .or_else(|| self.store.brick(BrickCoord(c)))
    }

    pub fn material(&self, v: [i32; 3]) -> Option<Material> {
        self.brick(v.map(|c| c.div_euclid(8)))
            .and_then(|b| b.get(v.map(|c| c.rem_euclid(8) as u8)))
    }

    pub fn set(&mut self, v: [i32; 3], material: Option<Material>) {
        let c = v.map(|c| c.div_euclid(8));
        if let Some(b) = self.staged.get_mut(&c) {
            b.set(v.map(|c| c.rem_euclid(8) as u8), material);
            return;
        }
        if material.is_some() && self.store.brick(BrickCoord(c)).is_none() {
            self.store.insert(BrickCoord(c), Brick::AIR);
        }
        self.store.set(VoxelCoord(v), material);
    }

    /// Moves staged bricks into the store for up to `budget`. True when none is left.
    pub fn fold(&mut self, budget: Duration) -> bool {
        let start = Instant::now();
        while let Some(c) = self.order.pop() {
            if let Some(b) = self.staged.remove(&c) {
                self.store.insert(BrickCoord(c), b);
            }
            if self.order.len() % 32 == 0 && start.elapsed() >= budget {
                break;
            }
        }
        self.order.is_empty()
    }
}

/// The felled tree.
pub struct Body {
    pub bricks: FastMap<[i32; 3], Brick>,
    pub sums: Sums,
    pub parts: Vec<Part>,
}

#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub giant: bool,
    pub anchor: [f64; 3],
    /// The radius round the trunk's axis that the cut goes through, in Voxels.
    pub radius: f64,
    /// Threads beside the main thread.
    pub workers: usize,
}

struct Claimed {
    coord: [i32; 3],
    brick: Brick,
    own: VoxelMask,
    /// Where the flood may go: the tree's places that hold something solid, its own or not.
    path: VoxelMask,
}

struct Item {
    coord: [i32; 3],
    brick: Brick,
    /// Goes to the body.
    loose: VoxelMask,
    /// Leaves the ground: the loose Voxels, and bits of the tree that nothing would hold.
    gone: VoxelMask,
}

struct Built {
    coord: [i32; 3],
    body: Option<Brick>,
    ground: Brick,
    gone: VoxelMask,
    sums: Sums,
}

struct Linked {
    held: bool,
    pieces: Vec<Vec<Item>>,
    loose: u64,
    leftover: u64,
}

struct Staged {
    ground: FastMap<[i32; 3], Brick>,
    gone: FastMap<[i32; 3], VoxelMask>,
    order: Vec<[i32; 3]>,
    body: FastMap<[i32; 3], Brick>,
    sums: Sums,
    butt: Vec<Part>,
}

enum Task {
    Grow,
    Claim(Arc<ProtoTree>, Arc<Near>, usize, Vec<([i32; 3], Brick)>),
    Link(Vec<Vec<Claimed>>),
    Shapes(Arc<ProtoTree>),
    Build(usize, Vec<Item>),
    Assemble(Vec<Vec<Built>>),
}

enum Reply {
    Grown(Arc<ProtoTree>, Arc<Near>),
    Claimed(usize, Vec<Claimed>),
    Linked(Linked),
    Shapes(Vec<Part>),
    Built(usize, Vec<Built>),
    Assembled(Box<Staged>),
}

fn work(planet: &Planet, spec: Spec, task: Task) -> Reply {
    let frame = Frame::new(spec.anchor);
    match task {
        Task::Grow => {
            let tree = planet
                .proto_tree(spec.giant, spec.anchor)
                .expect("the tree");
            let near = fast::near(&tree, spec.workers);
            Reply::Grown(Arc::new(tree), Arc::new(near))
        }
        Task::Claim(tree, near, piece, bricks) => {
            let out = bricks
                .into_iter()
                .enumerate()
                .map(|(k, (coord, brick))| {
                    let solid = structural(&brick);
                    let skip: VoxelMask = std::array::from_fn(|z| !solid[z]);
                    let i = piece * BRICKS + k;
                    let mut own = EMPTY;
                    let mut path = EMPTY;
                    if any(&solid) {
                        for (material, mask) in
                            tree.claim_near(BrickCoord(coord), near.of(i), &skip)
                        {
                            if solid_material(material) {
                                for z in 0..8 {
                                    path[z] |= mask[z] & solid[z];
                                }
                            }
                            for b in bits(&mask) {
                                let local = [b as u8 & 7, (b >> 3) as u8 & 7, (b >> 6) as u8];
                                if brick.get(local) == Some(material) {
                                    set(&mut own, b);
                                }
                            }
                        }
                    }
                    Claimed {
                        coord,
                        brick,
                        own,
                        path,
                    }
                })
                .collect();
            Reply::Claimed(piece, out)
        }
        Task::Link(claimed) => Reply::Linked(link(spec, claimed)),
        Task::Shapes(tree) => Reply::Shapes(shapes::limbs(&tree, &frame, 0.0, false)),
        Task::Build(piece, items) => {
            let origin = shapes::origin(&frame);
            let out = items
                .into_iter()
                .map(|item| {
                    let mut by: Vec<(Material, VoxelMask)> = Vec::new();
                    let mut sums = Sums::default();
                    for b in bits(&item.loose) {
                        let local = [b as u8 & 7, (b >> 3) as u8 & 7, (b >> 6) as u8];
                        let material = item.brick.get(local).expect("a claimed Voxel");
                        match by.iter_mut().find(|(m, _)| *m == material) {
                            Some((_, mask)) => set(mask, b),
                            None => {
                                let mut mask = EMPTY;
                                set(&mut mask, b);
                                by.push((material, mask));
                            }
                        }
                        sums.add(voxel(item.coord, b), origin, is_leaf(material), 1);
                    }
                    let mut ground = item.brick;
                    ground.clear(&item.gone);
                    Built {
                        coord: item.coord,
                        body: (!by.is_empty()).then(|| Brick::from_masks(&by)),
                        ground,
                        gone: item.gone,
                        sums,
                    }
                })
                .collect();
            Reply::Built(piece, out)
        }
        Task::Assemble(built) => {
            let mut s = Staged {
                ground: FastMap::default(),
                gone: FastMap::default(),
                order: Vec::new(),
                body: FastMap::default(),
                sums: Sums::default(),
                butt: Vec::new(),
            };
            for b in built.into_iter().flatten() {
                s.sums.join(&b.sums);
                if let Some(body) = b.body {
                    s.body.insert(b.coord, body);
                }
                s.order.push(b.coord);
                s.ground.insert(b.coord, b.ground);
                s.gone.insert(b.coord, b.gone);
            }
            s.butt = butt(planet, &frame, spec, &s);
            Reply::Assembled(Box::new(s))
        }
    }
}

/// The convex pieces round the butt, from the body's own wood there. The bricks are read in
/// piece order, so the pieces are the same at any number of workers.
fn butt(planet: &Planet, frame: &Frame, spec: Spec, s: &Staged) -> Vec<Part> {
    let wide = ((spec.radius - 3.0) / M).max(0.1) as f32;
    let low = ((CUT_AT + CUT_THICK) / M) as f32;
    // Further than a brick's middle is from any of its Voxels.
    let reach = (7.0 / M) as f32;
    let mut wood = Vec::new();
    for c in &s.order {
        let Some(brick) = s.body.get(c) else { continue };
        let middle = shapes::to_local(frame, c.map(|v| f64::from(v) * 8.0 + 4.0));
        if middle.y > low + wide.max(0.5) + reach || middle.x.hypot(middle.z) > wide + 0.1 + reach {
            continue;
        }
        for i in 0..512 {
            let local = [i as u8 & 7, (i >> 3) as u8 & 7, (i >> 6) as u8];
            if brick.get(local).is_some_and(|m| !is_leaf(m)) {
                wood.push(voxel(*c, i));
            }
        }
    }
    let field = Field::new(planet, frame, wide + 1.0, 0.25, 1);
    shapes::butt(&wood, frame, wide, Some(&field))
}

/// Which of the tree's Voxels hang together with the cut. The flood also goes through places of
/// the tree that a neighbour or the ground took, so that it does not cut a limb in two; only the
/// tree's own Voxels go to the body. Below the cut it goes through own Voxels only, so that it
/// cannot get round the cut through something else.
fn link(spec: Spec, claimed: Vec<Vec<Claimed>>) -> Linked {
    let frame = Frame::new(spec.anchor);
    let mut masks = Masks::default();
    let mut seeds = Vec::new();
    for c in claimed.iter().flatten() {
        if !any(&c.path) {
            continue;
        }
        let mut path = c.path;
        let others: VoxelMask = std::array::from_fn(|z| c.path[z] & !c.own[z]);
        for b in bits(&others) {
            if frame.local(voxel(c.coord, b))[2] < CUT_AT + CUT_THICK {
                path[b >> 6] &= !(1 << (b & 63));
            }
        }
        masks.0.insert(c.coord, path);
        let mut seed = EMPTY;
        for b in bits(&c.own) {
            let l = frame.local(voxel(c.coord, b));
            if l[2] >= CUT_AT + CUT_THICK
                && l[2] < CUT_AT + CUT_THICK + 2.0
                && l[0].hypot(l[1]) <= spec.radius
            {
                set(&mut seed, b);
            }
        }
        if any(&seed) {
            seeds.push((c.coord, seed));
        }
    }
    let rules = Rules {
        conn: 26,
        floor: None,
        scale: 1,
        budget: u64::MAX >> 1,
    };
    let graph = Graph::build(&masks, rules, spec.workers);
    let found = graph.search(&graph.pieces_at(&seeds));
    let mut loose: FastMap<[i32; 3], VoxelMask> = FastMap::default();
    for c in &found.components {
        for (coord, m) in &c.bricks {
            let e = loose.entry(*coord).or_insert(EMPTY);
            for z in 0..8 {
                e[z] |= m[z];
            }
        }
    }
    // The stump: the trunk under the cut. A flood that gets there found a cut not all through.
    let stump = loose.iter().any(|(&c, m)| {
        bits(m).any(|b| {
            let l = frame.local(voxel(c, b));
            l[2] < CUT_AT && l[0].hypot(l[1]) <= spec.radius
        })
    });
    let mut out = Linked {
        held: stump || seeds.is_empty(),
        pieces: Vec::new(),
        loose: 0,
        leftover: 0,
    };
    if out.held {
        return out;
    }
    let mut piece = Vec::new();
    for c in claimed.into_iter().flatten() {
        let mut mine = loose.get(&c.coord).copied().unwrap_or(EMPTY);
        for z in 0..8 {
            mine[z] &= c.own[z];
        }
        let mut gone = mine;
        for b in bits(&c.own) {
            if !get(&mine, b) && frame.local(voxel(c.coord, b))[2] >= CUT_AT + CUT_THICK {
                set(&mut gone, b);
                out.leftover += 1;
            }
        }
        if !any(&gone) {
            continue;
        }
        out.loose += count(&mine);
        piece.push(Item {
            coord: c.coord,
            brick: c.brick,
            loose: mine,
            gone,
        });
        if piece.len() == BRICKS {
            out.pieces.push(std::mem::take(&mut piece));
        }
    }
    if !piece.is_empty() {
        out.pieces.push(piece);
    }
    out
}

enum Stage {
    Growing,
    Claiming {
        next: usize,
        got: usize,
        done: Vec<Vec<Claimed>>,
    },
    Linking,
    Building {
        got: usize,
        done: Vec<Vec<Built>>,
    },
    Assembling,
    Done,
}

impl Stage {
    fn name(&self) -> &'static str {
        match self {
            Stage::Growing => "grow",
            Stage::Claiming { .. } => "claim",
            Stage::Linking => "link",
            Stage::Building { .. } => "build",
            Stage::Assembling => "assemble",
            Stage::Done => "done",
        }
    }
}

pub enum Outcome {
    /// The tree falls.
    Falls(Body),
    /// Something of the tree still holds it: nothing changed.
    Held,
}

#[derive(Default)]
pub struct Counts {
    pub loose: u64,
    pub leftover: u64,
    /// Edits that waited for the fall.
    pub waited: usize,
    /// Bricks rebuilt at the swap because an Edit changed them during the job.
    pub rebuilt: usize,
}

type Edit = ([i32; 3], Option<Material>);

pub struct Job {
    spec: Spec,
    tasks: Option<Sender<Task>>,
    replies: Receiver<Reply>,
    threads: Vec<std::thread::JoinHandle<()>>,
    tree: Option<(Arc<ProtoTree>, Arc<Near>)>,
    stage: Stage,
    parts: Option<Vec<Part>>,
    staged: Option<Box<Staged>>,
    early: Vec<Edit>,
    waiting: Vec<Edit>,
    dirty: HashSet<[i32; 3]>,
    pub counts: Counts,
}

impl Job {
    /// The cut is already made in the ground.
    pub fn new(planet: Arc<Planet>, spec: Spec) -> Job {
        let (tasks, from) = channel::<Task>();
        let (to, replies) = channel::<Reply>();
        let from = Arc::new(Mutex::new(from));
        let threads = (0..spec.workers.max(1))
            .map(|_| {
                let (from, to, planet) = (from.clone(), to.clone(), planet.clone());
                std::thread::spawn(move || {
                    machine::lower_worker_priority();
                    loop {
                        let task = from.lock().expect("the queue").recv();
                        let Ok(task) = task else { break };
                        if to.send(work(&planet, spec, task)).is_err() {
                            break;
                        }
                    }
                })
            })
            .collect();
        tasks.send(Task::Grow).expect("a worker");
        Job {
            spec,
            tasks: Some(tasks),
            replies,
            threads,
            tree: None,
            stage: Stage::Growing,
            parts: None,
            staged: None,
            early: Vec::new(),
            waiting: Vec::new(),
            dirty: HashSet::new(),
            counts: Counts::default(),
        }
    }

    pub fn stage(&self) -> &'static str {
        self.stage.name()
    }

    fn send(&self, task: Task) {
        self.tasks
            .as_ref()
            .expect("running")
            .send(task)
            .expect("a worker");
    }

    /// Whether the Voxel is the tree's own: the generator is asked about this one Voxel.
    fn is_tree(&self, ground: &Ground, v: [i32; 3]) -> bool {
        let (tree, near) = self.tree.as_ref().expect("grown");
        let c = v.map(|c| c.div_euclid(8));
        let Some(material) = ground.material(v).filter(|&m| solid_material(m)) else {
            return false;
        };
        let Some(i) = near.find(c) else {
            return false;
        };
        let l = v.map(|c| c.rem_euclid(8) as usize);
        let bit = l[0] + 8 * l[1] + 64 * l[2];
        let mut skip = [u64::MAX; 8];
        skip[bit / 64] &= !(1 << (bit % 64));
        tree.claim_near(BrickCoord(c), near.of(i), &skip)
            .iter()
            .any(|(m, mask)| *m == material && get(mask, bit))
    }

    /// An Edit made while the job runs. Says whether it waits for the fall.
    pub fn edit(&mut self, ground: &mut Ground, v: [i32; 3], material: Option<Material>) -> bool {
        if matches!(self.stage, Stage::Done) {
            ground.set(v, material);
            return false;
        }
        if self.tree.is_none() {
            // Nothing is known of the tree for the first tick or two: every Edit waits that long.
            self.early.push((v, material));
            return true;
        }
        if self.is_tree(ground, v) {
            self.waiting.push((v, material));
            self.counts.waited += 1;
            true
        } else {
            ground.set(v, material);
            self.dirty.insert(v.map(|c| c.div_euclid(8)));
            false
        }
    }

    /// One tick's work of the main thread. Some when the job ends.
    pub fn tick(&mut self, ground: &mut Ground) -> Option<Outcome> {
        let start = Instant::now();
        let mut replies = Vec::new();
        while let Ok(r) = self.replies.try_recv() {
            replies.push(r);
        }
        let mut linked = None;
        for reply in replies {
            match reply {
                Reply::Grown(tree, near) => {
                    let pieces = near.coords.len().div_ceil(BRICKS);
                    self.tree = Some((tree.clone(), near));
                    for (v, m) in std::mem::take(&mut self.early) {
                        self.edit(ground, v, m);
                    }
                    self.stage = Stage::Claiming {
                        next: 0,
                        got: 0,
                        done: (0..pieces).map(|_| Vec::new()).collect(),
                    };
                    self.send(Task::Shapes(tree));
                }
                Reply::Claimed(i, claimed) => {
                    if let Stage::Claiming { got, done, .. } = &mut self.stage {
                        done[i] = claimed;
                        *got += 1;
                    }
                }
                Reply::Linked(l) => linked = Some(l),
                Reply::Shapes(parts) => self.parts = Some(parts),
                Reply::Built(i, built) => {
                    if let Stage::Building { got, done } = &mut self.stage {
                        done[i] = built;
                        *got += 1;
                    }
                }
                Reply::Assembled(s) => self.staged = Some(s),
            }
        }
        if let Some(l) = linked {
            self.counts.loose = l.loose;
            self.counts.leftover = l.leftover;
            if l.held {
                self.stage = Stage::Done;
                for (v, m) in std::mem::take(&mut self.waiting) {
                    ground.set(v, m);
                }
                return Some(Outcome::Held);
            }
            let done = (0..l.pieces.len()).map(|_| Vec::new()).collect();
            for (i, piece) in l.pieces.into_iter().enumerate() {
                self.send(Task::Build(i, piece));
            }
            self.stage = Stage::Building { got: 0, done };
        }
        match &mut self.stage {
            Stage::Claiming { next, got, done } => {
                let (tree, near) = self.tree.as_ref().expect("grown");
                let tasks = self.tasks.as_ref().expect("running");
                // Enough in the queue that no worker waits for a tick to end.
                let most = 16 * self.spec.workers.max(1);
                while *next < done.len() && *next - *got < most && start.elapsed() < COPY {
                    let from = *next * BRICKS;
                    let bricks = near.coords[from..(from + BRICKS).min(near.coords.len())]
                        .iter()
                        .map(|&c| (c, ground.brick(c).cloned().unwrap_or(Brick::AIR)))
                        .collect();
                    tasks
                        .send(Task::Claim(tree.clone(), near.clone(), *next, bricks))
                        .expect("a worker");
                    *next += 1;
                }
                if *got == done.len() {
                    let done = std::mem::take(done);
                    self.stage = Stage::Linking;
                    self.send(Task::Link(done));
                }
            }
            Stage::Building { got, done } if *got == done.len() => {
                let done = std::mem::take(done);
                self.stage = Stage::Assembling;
                self.send(Task::Assemble(done));
            }
            _ => {}
        }
        if self.staged.is_some() && self.parts.is_some() {
            return Some(Outcome::Falls(self.swap(ground)));
        }
        None
    }

    /// The one tick in which the tree leaves the ground.
    fn swap(&mut self, ground: &mut Ground) -> Body {
        let mut s = self.staged.take().expect("assembled");
        for c in &self.dirty {
            let Some(gone) = s.gone.get(c) else { continue };
            let mut brick = ground.brick(*c).cloned().unwrap_or(Brick::AIR);
            brick.clear(gone);
            s.ground.insert(*c, brick);
            self.counts.rebuilt += 1;
        }
        // A felling that just ended may still have bricks to move in.
        ground.fold(Duration::MAX);
        ground.staged = std::mem::take(&mut s.ground);
        ground.order = std::mem::take(&mut s.order);
        let mut body = Body {
            bricks: std::mem::take(&mut s.body),
            sums: s.sums,
            parts: self.parts.take().expect("shapes"),
        };
        body.parts.append(&mut s.butt);
        let origin = shapes::origin(&Frame::new(self.spec.anchor));
        for (v, material) in std::mem::take(&mut self.waiting) {
            let c = v.map(|c| c.div_euclid(8));
            let local = v.map(|c| c.rem_euclid(8) as u8);
            match body.bricks.get_mut(&c) {
                Some(b) if b.get(local).is_some() => {
                    let old = b.get(local).expect("there");
                    body.sums.add(v, origin, is_leaf(old), -1);
                    if let Some(new) = material {
                        body.sums.add(v, origin, is_leaf(new), 1);
                    }
                    b.set(local, material);
                }
                // A bit of the tree that did not go with the body.
                _ => ground.set(v, material),
            }
        }
        self.stage = Stage::Done;
        body
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.tasks = None;
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

pub struct Report {
    pub outcome: Outcome,
    /// Ticks from the cut to the fall, the last one counted.
    pub ticks: usize,
    pub seconds: f64,
    /// The main thread's time in each tick, in milliseconds, with the stage at its start.
    pub main: Vec<(f64, &'static str)>,
    /// The main thread's time in each tick after the fall, moving bricks into the store.
    pub fold: Vec<f64>,
    pub counts: Counts,
}

impl Report {
    pub fn worst(&self) -> (f64, &'static str) {
        self.main
            .iter()
            .copied()
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .expect("a tick")
    }
}

/// Runs a job to its end on a tick clock of 60 a second, as the game's loop would.
pub fn run(planet: Arc<Planet>, ground: &mut Ground, spec: Spec, tick: Duration) -> Report {
    let begin = Instant::now();
    let mut job = Job::new(planet, spec);
    let mut main = Vec::new();
    loop {
        let start = Instant::now();
        let stage = job.stage();
        let outcome = job.tick(ground);
        main.push((start.elapsed().as_secs_f64() * 1e3, stage));
        if let Some(outcome) = outcome {
            let seconds = begin.elapsed().as_secs_f64();
            let mut fold = Vec::new();
            loop {
                let t = Instant::now();
                let done = ground.fold(FOLD);
                fold.push(t.elapsed().as_secs_f64() * 1e3);
                if done {
                    break;
                }
            }
            return Report {
                outcome,
                ticks: main.len(),
                seconds,
                main,
                fold,
                counts: std::mem::take(&mut job.counts),
            };
        }
        if let Some(left) = tick.checked_sub(start.elapsed()) {
            std::thread::sleep(left);
        }
    }
}
