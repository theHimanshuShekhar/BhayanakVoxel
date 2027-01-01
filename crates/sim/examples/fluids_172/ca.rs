//! Throwaway cellular automaton for water and sand (#172). Not production code.
//!
//! A *cell* is `n`³ Voxels (`n` = 1, 2 or 4) and a *sim brick* is 8³ cells. Water is a volume in
//! units of a thousandth of a 5 cm Voxel, so conservation is exact integer arithmetic. Sand is one
//! bit a cell. "Level" is measured along the true up of the site, not the grid's axes: a move from
//! `a` to `b` is made only if it lowers the potential energy, so it always ends.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Units of water in one 5 cm Voxel.
pub const FULL: u32 = 1000;
/// Sim bricks a parallel piece takes (fixed size, never one piece a thread).
const PIECE: usize = 8;
const NONE: u32 = u32::MAX;

/// What the world holds before the water moves, asked per sim brick.
pub struct CellInit {
    /// Open 5 cm Voxels of the cell, bit `i` = the `i`th Voxel in height order.
    pub open: u64,
    /// Water units in the cell.
    pub water: u32,
    pub sand: bool,
    /// The Voxels the store holds as water or loose sand, and whether any is sand.
    pub wet: u64,
    pub loose: bool,
}

#[derive(Clone, Copy)]
pub struct Cfg {
    /// Voxels along a cell's edge.
    pub n: i32,
    pub up: [f64; 3],
    /// Water flows to all 26 neighbours, not the 6 faces and the "down" one.
    pub all26: bool,
    /// Cells a move may jump through empty space.
    pub reach: i32,
    /// Queue moves between bricks and apply them serially; else 8 colour rounds, in place.
    pub merge: bool,
    pub threads: usize,
}

#[derive(Clone, Copy)]
struct Dir {
    o: [i32; 3],
    /// Height gained per step, in thousandths of a cell.
    dh: i32,
}

struct Dirs {
    down: Vec<Dir>,
    side: Vec<Dir>,
    sand: Vec<Dir>,
}

impl Dirs {
    fn new(up: [f64; 3], all26: bool) -> Dirs {
        let mut all = Vec::new();
        for z in -1..=1 {
            for y in -1..=1 {
                for x in -1..=1 {
                    if (x, y, z) == (0, 0, 0) {
                        continue;
                    }
                    let o = [x, y, z];
                    let d: f64 = (0..3).map(|a| f64::from(o[a]) * up[a]).sum();
                    let len = f64::from(x * x + y * y + z * z).sqrt();
                    all.push((
                        d / len,
                        Dir {
                            o,
                            dh: (d * 1000.0).round() as i32,
                        },
                    ));
                }
            }
        }
        all.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.o.cmp(&b.1.o)));
        let primary = all[0].1;
        let face = |d: &Dir| d.o.iter().filter(|&&c| c != 0).count() == 1;
        let mut down = vec![primary];
        let mut side = Vec::new();
        for &(_, d) in &all[1..] {
            if !(all26 || face(&d)) {
                continue;
            }
            if d.dh <= -300 {
                down.push(d)
            } else if d.dh < 998 {
                side.push(d)
            }
        }
        let mut sand = vec![primary];
        sand.extend(all[1..].iter().filter(|(s, _)| *s <= -0.5).map(|(_, d)| *d));
        Dirs { down, side, sand }
    }
}

fn words() -> [AtomicU64; 8] {
    std::array::from_fn(|_| AtomicU64::new(0))
}

fn bit(w: &[AtomicU64; 8], i: usize) -> bool {
    w[i >> 6].load(Relaxed) >> (i & 63) & 1 != 0
}

fn set_bit(w: &[AtomicU64; 8], i: usize) {
    w[i >> 6].fetch_or(1 << (i & 63), Relaxed);
}

fn clear_bit(w: &[AtomicU64; 8], i: usize) {
    w[i >> 6].fetch_and(!(1 << (i & 63)), Relaxed);
}

fn any(w: &[AtomicU64; 8]) -> bool {
    w.iter().any(|x| x.load(Relaxed) != 0)
}

pub struct Br {
    pub coord: [i32; 3],
    pub fill: Box<[AtomicU16; 512]>,
    pub cap: Box<[u16; 512]>,
    pub sand: [AtomicU64; 8],
    changed: [AtomicU64; 8],
    awake: [AtomicU64; 8],
    movable: [AtomicU64; 8],
    dirty: AtomicBool,
    nb: [u32; 27],
    /// Merge mode: the fill and sand as the step began.
    prev: Box<[AtomicU16; 512]>,
    prev_sand: [AtomicU64; 8],
    in_step: AtomicBool,
    /// Open Voxels per cell in height order, and what has been written back as water or sand.
    pub open: Box<[u64; 512]>,
    pub shown: Box<[u64; 512]>,
    /// Cells whose written Voxels are sand.
    pub shown_sand: [u64; 8],
    /// Cells changed since the last write-back.
    pub unwritten: [u64; 8],
}

impl Br {
    pub fn water(&self, i: usize) -> u32 {
        u32::from(self.fill[i].load(Relaxed))
    }
    pub fn is_sand(&self, i: usize) -> bool {
        bit(&self.sand, i)
    }
}

/// A move between bricks that waits for the serial merge.
struct Deferred {
    from: u32,
    to: u32,
    a: u16,
    b: u16,
    /// Water units, or 0 for a grain of sand.
    amount: u32,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct StepStats {
    /// Awake cells that held water or sand as the step began.
    pub active: u64,
    pub active_bricks: u64,
    pub changed: u64,
    pub total: Duration,
    /// The parts of `total` that one thread does.
    pub serial: Duration,
    /// Of `serial`: the merge of moves between bricks.
    pub merge: Duration,
    pub deferred: u64,
}

pub struct Grid {
    rank: Box<[u16; 512]>,
    pub cfg: Cfg,
    dirs: Dirs,
    pub bricks: Vec<Br>,
    pub map: HashMap<[i32; 3], u32>,
    /// Brick indices in coordinate order.
    sorted: Vec<u32>,
    active: Vec<u32>,
    /// Cell indices of a brick, lowest first.
    order: Box<[u16; 512]>,
    step: u32,
}

impl Grid {
    pub fn new(cfg: Cfg) -> Grid {
        assert!((1..=4).contains(&cfg.reach));
        let h = |i: u16| {
            let c = cell_of(usize::from(i));
            (0..3).map(|a| f64::from(c[a]) * cfg.up[a]).sum::<f64>()
        };
        let mut order: Box<[u16; 512]> = Box::new(std::array::from_fn(|i| i as u16));
        order.sort_by(|&a, &b| h(a).total_cmp(&h(b)).then(a.cmp(&b)));
        let mut rank: Box<[u16; 512]> = Box::new([0; 512]);
        for (at, &cell) in order.iter().enumerate() {
            rank[usize::from(cell)] = at as u16;
        }
        Grid {
            rank,
            cfg,
            dirs: Dirs::new(cfg.up, cfg.all26),
            bricks: Vec::new(),
            map: HashMap::new(),
            sorted: Vec::new(),
            active: Vec::new(),
            order,
            step: 0,
        }
    }

    /// The Voxel capacity of a full cell.
    pub fn full_cap(&self) -> u32 {
        (self.cfg.n * self.cfg.n * self.cfg.n) as u32 * FULL
    }

    /// Adds sim bricks (ignored where one is held) and links neighbours. Call [`Grid::wake_all`]
    /// or wake through a change to start them.
    pub fn insert(&mut self, new: Vec<([i32; 3], Vec<CellInit>)>) {
        for (coord, cells) in new {
            if self.map.contains_key(&coord) {
                continue;
            }
            let id = self.bricks.len() as u32;
            let mut b = Br {
                coord,
                fill: Box::new(std::array::from_fn(|_| AtomicU16::new(0))),
                cap: Box::new([0; 512]),
                sand: words(),
                changed: words(),
                awake: words(),
                movable: words(),
                dirty: AtomicBool::new(false),
                nb: [NONE; 27],
                prev: Box::new(std::array::from_fn(|_| AtomicU16::new(0))),
                prev_sand: words(),
                in_step: AtomicBool::new(false),
                open: Box::new([0; 512]),
                shown: Box::new([0; 512]),
                shown_sand: [0; 8],
                unwritten: [0; 8],
            };
            let full = self.full_cap();
            let half = full / FULL / 2;
            for (i, c) in cells.iter().enumerate() {
                b.open[i] = c.open;
                b.shown[i] = c.wet;
                if c.loose {
                    b.shown_sand[i / 64] |= 1 << (i % 64);
                }
                let open = c.open.count_ones();
                // A cell is passable if at least half of its Voxels are open.
                b.cap[i] = if open > half || (open == half && half > 0) {
                    (open * FULL) as u16
                } else {
                    0
                };
                if b.cap[i] == 0 {
                    continue;
                }
                if c.sand {
                    set_bit(&b.sand, i);
                } else {
                    let w = c.water.min(u32::from(b.cap[i]));
                    b.fill[i].store(w as u16, Relaxed);
                }
            }
            for z in -1..=1 {
                for y in -1..=1 {
                    for x in -1..=1 {
                        let at = [coord[0] + x, coord[1] + y, coord[2] + z];
                        let slot = slot(x, y, z);
                        if let Some(&other) = self.map.get(&at) {
                            b.nb[slot] = other;
                            self.bricks[other as usize].nb[26 - slot] = id;
                        }
                    }
                }
            }
            b.nb[13] = id;
            self.map.insert(coord, id);
            let at = self
                .sorted
                .partition_point(|&o| self.bricks[o as usize].coord < coord);
            self.sorted.insert(at, id);
            self.bricks.push(b);
        }
    }

    /// Wakes every cell that holds water or sand.
    pub fn wake_all(&mut self) {
        self.active.clear();
        for &id in &self.sorted {
            let b = &self.bricks[id as usize];
            for i in 0..512 {
                if b.water(i) > 0 || b.is_sand(i) {
                    set_bit(&b.awake, i);
                }
            }
            if any(&b.awake) {
                self.active.push(id);
            }
        }
    }

    /// Wakes many cells (brick, cell) and their neighbours, changed from outside a step.
    pub fn touch(&mut self, cells: &[(u32, usize)]) {
        if cells.is_empty() {
            return;
        }
        for &(id, i) in cells {
            let c = cell_of(i);
            for z in -1..=1 {
                for y in -1..=1 {
                    for x in -1..=1 {
                        if let Some((b, j)) = self.resolve(id, [c[0] + x, c[1] + y, c[2] + z]) {
                            set_bit(&self.bricks[b as usize].awake, j);
                        }
                    }
                }
            }
        }
        self.active = self
            .sorted
            .iter()
            .copied()
            .filter(|&id| any(&self.bricks[id as usize].awake))
            .collect();
    }

    pub fn is_asleep(&self) -> bool {
        self.active.is_empty()
    }

    /// Sim bricks next to water or sand that changed in the last step and are not held.
    pub fn missing_neighbours(&self) -> Vec<[i32; 3]> {
        let mut out = Vec::new();
        for &id in &self.active {
            let b = &self.bricks[id as usize];
            for z in -1..=1 {
                for y in -1..=1 {
                    for x in -1..=1 {
                        if b.nb[slot(x, y, z)] == NONE {
                            out.push([b.coord[0] + x, b.coord[1] + y, b.coord[2] + z]);
                        }
                    }
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    pub fn step(&mut self) -> StepStats {
        let started = Instant::now();
        let mut st = StepStats::default();
        let threads = self.cfg.threads;
        let merge = self.cfg.merge;
        self.step += 1;

        let active = std::mem::take(&mut self.active);
        st.active_bricks = active.len() as u64;
        let bricks = &self.bricks;
        st.active = machine::par_pieces(active.len().div_ceil(PIECE), threads, |p| {
            let mut n = 0u64;
            for &id in &active[p * PIECE..((p + 1) * PIECE).min(active.len())] {
                let b = &bricks[id as usize];
                for w in 0..8 {
                    let mut awake = b.awake[w].load(Relaxed);
                    let mut movable = 0;
                    while awake != 0 {
                        let k = awake.trailing_zeros() as usize;
                        awake &= awake - 1;
                        let i = w * 64 + k;
                        if b.water(i) > 0 || b.is_sand(i) {
                            movable |= 1 << k;
                        }
                    }
                    b.movable[w].store(movable, Relaxed);
                    b.awake[w].store(0, Relaxed);
                    n += u64::from(movable.count_ones());
                }
                if merge {
                    for i in 0..512 {
                        b.prev[i].store(b.fill[i].load(Relaxed), Relaxed);
                    }
                    for w in 0..8 {
                        b.prev_sand[w].store(b.sand[w].load(Relaxed), Relaxed);
                    }
                    b.in_step.store(true, Relaxed);
                }
            }
            n
        })
        .into_iter()
        .sum();

        let t = Instant::now();
        let colours: Vec<Vec<u32>> = if merge {
            Vec::new()
        } else {
            let mut c = vec![Vec::new(); 8];
            for &id in &active {
                let k = bricks[id as usize].coord;
                c[((k[0] & 1) | (k[1] & 1) << 1 | (k[2] & 1) << 2) as usize].push(id);
            }
            c
        };
        st.serial += t.elapsed();

        if merge {
            let out = machine::par_pieces(active.len().div_ceil(PIECE), threads, |p| {
                let mut out = Vec::new();
                for &id in &active[p * PIECE..((p + 1) * PIECE).min(active.len())] {
                    self.process::<true>(id, &mut out);
                }
                out
            });
            let t = Instant::now();
            for d in out.iter().flatten() {
                st.deferred += 1;
                self.apply(d);
            }
            for &id in &active {
                self.bricks[id as usize].in_step.store(false, Relaxed);
            }
            st.merge = t.elapsed();
            st.serial += st.merge;
        } else {
            for list in &colours {
                machine::par_pieces(list.len().div_ceil(PIECE), threads, |p| {
                    let mut none = Vec::new();
                    for &id in &list[p * PIECE..((p + 1) * PIECE).min(list.len())] {
                        self.process::<false>(id, &mut none);
                    }
                });
            }
        }

        // Which bricks may wake: those next to a change.
        let t = Instant::now();
        let mut near = vec![false; self.bricks.len()];
        for b in &self.bricks {
            if b.dirty.load(Relaxed) {
                for &o in &b.nb {
                    if o != NONE {
                        near[o as usize] = true;
                    }
                }
            }
        }
        let wake: Vec<u32> = self
            .sorted
            .iter()
            .copied()
            .filter(|&i| near[i as usize])
            .collect();
        st.serial += t.elapsed();

        let bricks = &self.bricks;
        machine::par_pieces(wake.len().div_ceil(PIECE), threads, |p| {
            for &id in &wake[p * PIECE..((p + 1) * PIECE).min(wake.len())] {
                dilate(bricks, id);
            }
        });

        let t = Instant::now();
        self.active = wake
            .iter()
            .copied()
            .filter(|&id| any(&self.bricks[id as usize].awake))
            .collect();
        for &id in &wake {
            let b = &mut self.bricks[id as usize];
            for w in 0..8 {
                let c = b.changed[w].load(Relaxed);
                b.unwritten[w] |= c;
                st.changed += u64::from(c.count_ones());
                b.changed[w].store(0, Relaxed);
            }
            b.dirty.store(false, Relaxed);
        }
        st.serial += t.elapsed();
        st.total = started.elapsed();
        st
    }

    fn mark(&self, id: u32, i: usize) {
        let b = &self.bricks[id as usize];
        set_bit(&b.changed, i);
        if !b.dirty.load(Relaxed) {
            b.dirty.store(true, Relaxed);
        }
    }

    fn apply(&self, d: &Deferred) {
        let (from, to) = (&self.bricks[d.from as usize], &self.bricks[d.to as usize]);
        let (a, b) = (usize::from(d.a), usize::from(d.b));
        if d.amount == 0 {
            if from.is_sand(a) && !to.is_sand(b) && to.water(b) <= u32::from(from.cap[a]) {
                let w = to.water(b) as u16;
                to.fill[b].store(0, Relaxed);
                from.fill[a].store(w, Relaxed);
                clear_bit(&from.sand, a);
                set_bit(&to.sand, b);
            } else {
                // Lost the race: stay awake and try again.
                self.mark(d.from, a);
                return;
            }
        } else {
            let room = if to.is_sand(b) {
                0
            } else {
                u32::from(to.cap[b]) - to.water(b)
            };
            let t = d.amount.min(from.water(a)).min(room);
            if t == 0 {
                self.mark(d.from, a);
                return;
            }
            from.fill[a].fetch_sub(t as u16, Relaxed);
            to.fill[b].fetch_add(t as u16, Relaxed);
        }
        self.mark(d.from, a);
        self.mark(d.to, b);
    }

    /// The cell at `c`, brick-local and up to 4 cells outside the brick.
    #[inline]
    fn resolve(&self, id: u32, c: [i32; 3]) -> Option<(u32, usize)> {
        let s = slot(c[0] >> 3, c[1] >> 3, c[2] >> 3);
        let other = if s == 13 {
            id
        } else {
            self.bricks[id as usize].nb[s]
        };
        (other != NONE).then(|| (other, index([c[0] & 7, c[1] & 7, c[2] & 7])))
    }

    /// Water and sand of a cell as this brick may read them.
    #[inline]
    fn read<const MERGE: bool>(&self, own: u32, id: u32, i: usize) -> (u32, bool) {
        let b = &self.bricks[id as usize];
        if MERGE && id != own && b.in_step.load(Relaxed) {
            (u32::from(b.prev[i].load(Relaxed)), bit(&b.prev_sand, i))
        } else {
            (b.water(i), b.is_sand(i))
        }
    }

    /// A diagonal move needs one of the face cells beside it to be open.
    fn squeezes(&self, id: u32, c: [i32; 3], o: [i32; 3]) -> bool {
        let mut faces = 0;
        for a in 0..3 {
            if o[a] != 0 {
                faces += 1;
            }
        }
        if faces < 2 {
            return false;
        }
        for a in 0..3 {
            if o[a] != 0 {
                let mut f = c;
                f[a] += o[a];
                if let Some((b, i)) = self.resolve(id, f)
                    && self.bricks[b as usize].cap[i] > 0
                {
                    return false;
                }
            }
        }
        true
    }

    /// The cell a move in direction `d` goes to: the next one, or, with a reach above 1, the
    /// farthest of the empty cells that way.
    fn target<const MERGE: bool>(
        &self,
        id: u32,
        c: [i32; 3],
        o: [i32; 3],
    ) -> Option<(u32, usize, i32)> {
        let mut found = None;
        for j in 1..=self.cfg.reach {
            let at = [c[0] + o[0] * j, c[1] + o[1] * j, c[2] + o[2] * j];
            let Some((b, i)) = self.resolve(id, at) else {
                break;
            };
            if self.bricks[b as usize].cap[i] == 0 {
                break;
            }
            let (w, sand) = self.read::<MERGE>(id, b, i);
            if sand {
                break;
            }
            if j == 1 {
                found = Some((b, i, 1));
            }
            if w > 0 {
                break;
            }
            found = Some((b, i, j));
        }
        found
    }

    fn process<const MERGE: bool>(&self, id: u32, out: &mut Vec<Deferred>) {
        let b = &self.bricks[id as usize];
        if !any(&b.movable) {
            return;
        }
        // The movable cells, lowest first. A brick with few of them sorts them; a fuller one
        // walks the whole order.
        let mut todo = [0u16; 512];
        let mut len = 0;
        let count: u32 = b.movable.iter().map(|w| w.load(Relaxed).count_ones()).sum();
        if count < 96 {
            for (w, word) in b.movable.iter().enumerate() {
                let mut bits = word.load(Relaxed);
                while bits != 0 {
                    todo[len] = (w * 64) as u16 + bits.trailing_zeros() as u16;
                    bits &= bits - 1;
                    len += 1;
                }
            }
            todo[..len].sort_unstable_by_key(|&k| self.rank[usize::from(k)]);
        } else {
            for &k in &self.order {
                if bit(&b.movable, usize::from(k)) {
                    todo[len] = k;
                    len += 1;
                }
            }
        }
        // Merge mode: water already promised to cells of other bricks, by where they are
        // round this brick. The source keeps it until the merge, so a refused move loses
        // nothing.
        let mut used: Vec<u16> = Vec::new();
        let incoming = &mut [0u32; 16 * 16 * 16];
        for &k in &todo[..len] {
            let a = usize::from(k);
            let c = cell_of(a);
            let turn = hash(b.coord, k, self.step);
            if b.is_sand(a) {
                self.move_sand::<MERGE>(id, a, c, turn, out);
                continue;
            }
            let cap_a = u32::from(b.cap[a]);
            let mut have = b.water(a);
            if have == 0 || cap_a == 0 {
                continue;
            }
            let level = |w: u32, cap: u32| (u64::from(w) * 1000 / u64::from(cap)) as i64;
            let least = (cap_a / 500).max(1);
            let film = cap_a / 10;
            // Moves `t` units to (other, j): in place, or queued.
            macro_rules! send {
                ($other:expr, $j:expr, $t:expr, $at:expr) => {{
                    let (other, j, t, at): (u32, usize, u32, usize) = ($other, $j, $t, $at);
                    if MERGE && other != id {
                        if incoming[at] == 0 {
                            used.push(at as u16);
                        }
                        incoming[at] += t;
                        out.push(Deferred {
                            from: id,
                            to: other,
                            a: k,
                            b: j as u16,
                            amount: t,
                        });
                    } else {
                        b.fill[a].fetch_sub(t as u16, Relaxed);
                        self.bricks[other as usize].fill[j].fetch_add(t as u16, Relaxed);
                        self.mark(id, a);
                        self.mark(other, j);
                    }
                    have -= t;
                }};
            }
            // What a target holds and has room for.
            let seen = |other: u32, j: usize, at: usize, incoming: &[u32]| {
                let (w, _) = self.read::<MERGE>(id, other, j);
                let extra: u32 = if MERGE && other != id {
                    incoming[at]
                } else {
                    0
                };
                let cap = u32::from(self.bricks[other as usize].cap[j]);
                let w = (w + extra).min(cap);
                (w, cap)
            };
            for d in &self.dirs.down {
                if have == 0 {
                    break;
                }
                let Some((other, j, far)) = self.target::<MERGE>(id, c, d.o) else {
                    continue;
                };
                let at = near_at(c, d.o, far);
                let (w, cap) = seen(other, j, at, incoming);
                let diff = level(have, cap_a) - level(w, cap) - i64::from(d.dh * far);
                if diff <= 0 || w >= cap || self.squeezes(id, c, d.o) {
                    continue;
                }
                let even = u64::from(cap_a) * u64::from(cap) / u64::from(cap_a + cap);
                let t = ((diff as u64 * even / 1000) as u32).min(have).min(cap - w);
                if t == 0 || (t < least && t < have) {
                    continue;
                }
                send!(other, j, t, at);
            }
            if have == 0 {
                continue;
            }
            let mut near = [(0u32, 0usize, 0i32, 0usize); 26];
            let mut count = 0;
            let sides = &self.dirs.side;
            for s in 0..sides.len() {
                let d = sides[(s + turn) % sides.len()];
                let Some((other, j, far)) = self.target::<MERGE>(id, c, d.o) else {
                    continue;
                };
                let at = near_at(c, d.o, far);
                let (w, cap) = seen(other, j, at, incoming);
                let dh = d.dh * far;
                if w >= cap || level(have, cap_a) - level(w, cap) - i64::from(dh) < 2 {
                    continue;
                }
                // A thin film does not creep over dry ground (surface tension).
                if (w == 0 && have < film) || self.squeezes(id, c, d.o) {
                    continue;
                }
                near[count] = (other, j, dh, at);
                count += 1;
            }
            for &(other, j, dh, at) in &near[..count] {
                let (w, cap) = seen(other, j, at, incoming);
                let diff = level(have, cap_a) - level(w, cap) - i64::from(dh);
                if diff <= 0 || w >= cap || have == 0 {
                    continue;
                }
                let even = u64::from(cap_a.min(cap));
                let mut t = (diff as u64 * even / (1000 * (count as u64 + 1))) as u32;
                // Integer shares of a small difference round to nothing: move the least.
                if t < least && diff as u64 * even / 2000 >= u64::from(least) {
                    t = least;
                }
                let t = t.min(have).min(cap - w);
                if t < least {
                    continue;
                }
                send!(other, j, t, at);
            }
        }
        for at in used {
            incoming[usize::from(at)] = 0;
        }
    }

    fn move_sand<const MERGE: bool>(
        &self,
        id: u32,
        a: usize,
        c: [i32; 3],
        turn: usize,
        out: &mut Vec<Deferred>,
    ) {
        let b = &self.bricks[id as usize];
        let n = self.dirs.sand.len();
        for s in 0..n {
            // The nearest to straight down first; then the slopes, from a turning start.
            let d = if s == 0 {
                self.dirs.sand[0]
            } else {
                self.dirs.sand[1 + (turn + s) % (n - 1)]
            };
            let Some((other, j, _)) = self.target::<MERGE>(id, c, d.o) else {
                continue;
            };
            let to = &self.bricks[other as usize];
            let (w, sand) = self.read::<MERGE>(id, other, j);
            if to.cap[j] == 0 || sand || w > u32::from(b.cap[a]) || self.squeezes(id, c, d.o) {
                continue;
            }
            if MERGE && other != id {
                out.push(Deferred {
                    from: id,
                    to: other,
                    a: a as u16,
                    b: j as u16,
                    amount: 0,
                });
            } else {
                let w = to.water(j) as u16;
                to.fill[j].store(0, Relaxed);
                b.fill[a].store(w, Relaxed);
                clear_bit(&b.sand, a);
                set_bit(&to.sand, j);
                self.mark(id, a);
                self.mark(other, j);
            }
            return;
        }
    }

    /// Water units and sand cells held.
    pub fn volume(&self) -> (u64, u64) {
        let mut water = 0;
        let mut sand = 0;
        for b in &self.bricks {
            for i in 0..512 {
                water += u64::from(b.water(i));
            }
            sand += b
                .sand
                .iter()
                .map(|w| u64::from(w.load(Relaxed).count_ones()))
                .sum::<u64>();
        }
        (water, sand)
    }

    /// FNV-1a over the bricks in coordinate order.
    pub fn hash(&self) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut eat = |v: u64| h = (h ^ v).wrapping_mul(0x100_0000_01b3);
        for &id in &self.sorted {
            let b = &self.bricks[id as usize];
            if (0..512).all(|i| b.water(i) == 0) && !any(&b.sand) {
                continue;
            }
            b.coord.iter().for_each(|&c| eat(c as u64));
            (0..512).for_each(|i| eat(u64::from(b.water(i))));
            b.sand.iter().for_each(|w| eat(w.load(Relaxed)));
        }
        h
    }

    /// Bytes the simulation holds a brick: as built, and in a packed layout (fill, capacity as a
    /// bit, sand, awake, changed, links).
    pub fn bytes_per_brick(&self) -> (usize, usize) {
        let links = 27 * 4;
        let masks = 64 * 4;
        let built = std::mem::size_of::<Br>() + 512 * (2 + 2 + 2) + 512 * 8 * 2;
        let packed = 512 * 2 + 64 + masks + links + if self.cfg.n > 1 { 512 * 2 } else { 0 };
        (built, packed)
    }

    pub fn sorted(&self) -> &[u32] {
        &self.sorted
    }
}

/// Where the cell `far` steps along `o` from `c` is, in a cube 4 cells wider than a brick.
#[inline]
fn near_at(c: [i32; 3], o: [i32; 3], far: i32) -> usize {
    let [x, y, z]: [usize; 3] = std::array::from_fn(|a| (c[a] + o[a] * far + 4) as usize);
    x | y << 4 | z << 8
}

/// The first `k` set bits of `open`.
pub fn first_open(open: u64, k: u32) -> u64 {
    let mut rest = open;
    for _ in 0..k.min(open.count_ones()) {
        rest &= rest - 1;
    }
    open ^ rest
}

#[inline]
pub fn index(c: [i32; 3]) -> usize {
    (c[0] | c[1] << 3 | c[2] << 6) as usize
}

#[inline]
pub fn cell_of(i: usize) -> [i32; 3] {
    [(i & 7) as i32, (i >> 3 & 7) as i32, (i >> 6) as i32]
}

#[inline]
fn slot(x: i32, y: i32, z: i32) -> usize {
    ((x + 1) + 3 * (y + 1) + 9 * (z + 1)) as usize
}

fn hash(brick: [i32; 3], cell: u16, step: u32) -> usize {
    let mut h = u64::from(cell) | u64::from(step) << 32;
    for c in brick {
        h = (h ^ c as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    (h >> 40) as usize
}

/// Wakes the cells of brick `id` that are within one cell of a change.
fn dilate(bricks: &[Br], id: u32) {
    let b = &bricks[id as usize];
    // Rows of x from -1 to 8 (bit 0 to 9), for y and z from -1 to 8.
    let mut rows = [[0u16; 10]; 10];
    let mut some = false;
    for (zz, plane) in rows.iter_mut().enumerate() {
        let z = zz as i32 - 1;
        for (yy, row) in plane.iter_mut().enumerate() {
            let y = yy as i32 - 1;
            for (sx, shift_out, bits, shift_in) in [(-1, 7, 1u64, 0), (0, 0, 0xff, 1), (1, 0, 1, 9)]
            {
                let o = b.nb[slot(sx, y >> 3, z >> 3)];
                if o == NONE {
                    continue;
                }
                let word = bricks[o as usize].changed[(z & 7) as usize].load(Relaxed);
                let part = word >> ((y & 7) * 8) >> shift_out & bits;
                *row |= (part << shift_in) as u16;
            }
            some |= *row != 0;
        }
    }
    if !some {
        return;
    }
    let mut wide = [[0u16; 10]; 10];
    for z in 0..10 {
        for y in 0..10 {
            let r = rows[z][y];
            wide[z][y] = r | r << 1 | r >> 1;
        }
    }
    for z in 0..8usize {
        let mut word = 0u64;
        for y in 0..8usize {
            let mut r = 0;
            for dz in 0..3 {
                for dy in 0..3 {
                    r |= wide[z + dz][y + dy];
                }
            }
            word |= u64::from((r >> 1) as u8) << (y * 8);
        }
        b.awake[z].store(word, Relaxed);
    }
}
