//! Throwaway water flow with pressure and momentum on 10 cm cells (#696). Not production code.
//!
//! A *cell* is 2×2×2 Voxels and a *brick* is 8³ cells. Each cell holds whole water units (1,000 a
//! Voxel) and each of its three `+` faces holds a signed speed that lasts between steps. Water
//! moves through a face as `speed × the water of the cell it leaves` (whole units, so nothing is
//! ever made or lost). The speed is changed by the difference in **head** across the face:
//!
//! head = height of the water in the cell
//!      + a push from water above a full cell (the cell may hold slightly more than full, so
//!        pressure travels up and round a U-pipe)
//!      + the cell's stored pressure: it rises while the cell is over full and falls while it is
//!        short, so resting water ends up not squeezed, at any tilt of the ground. Water that is
//!        loaded starts with the weight of the water above it.
//!
//! There are several sub-steps a tick. A cell that has been calm for a while sleeps, so its
//! water is no longer worked out until something next to it moves.
//!
//! A face is open only where Voxels on **both** sides of it are open, and a cell holds only its
//! largest connected group of open Voxels, so a 5 cm wall never leaks.
//!
//! A river with a set flow pushes on whatever is in its way, so there a cell takes in no more than
//! it has room for, and what is refused stays upstream.
//!
//! Switches, so that each change can be measured alone: `room` (the limit above), `skip` and
//! `cache` (less work, same result), and `rest` and `film` (let more water sleep; these change the
//! result and are off).
//!
//! Deterministic: every pass reads only what the pass before wrote, all numbers are whole, and
//! work is cut into pieces of a fixed size.

use crate::method::{CellIn, StepStats, Water};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

pub const VOXEL: i32 = 1000;
pub const FULL_CELL: i32 = 8 * VOXEL;
/// Head: one cell of height.
const H1: i64 = 1 << 16;
/// Speed: one cell a sub-step.
const V1: i64 = 1 << 24;
const NONE: u32 = u32::MAX;
/// Bricks a parallel piece takes (fixed size, never one piece a thread).
const PIECE: usize = 4;
/// A cell with less water than this sends it all through its fastest face.
const DROP: i32 = 64;
/// A sub-step adds to the stored pressure this share (`1 / HOLD`) of the water over full, as
/// cells of head.
const HOLD: i64 = 32;
/// The most stored pressure (100 m of water).
const PMAX: i64 = 1024 * H1;
/// A cell is calm while its water stays this close to what it was when it last counted as moving,
const STIR: i32 = 16;
/// and after this many calm sub-steps (0.4 s) it counts as at rest. It then stops being worked
/// out until something next to it moves; its water is never touched by that.
const CALM: i32 = 64;

#[derive(Clone, Copy)]
pub struct Cfg {
    /// The true up of the place, a unit vector in grid axes.
    pub up: [f64; 3],
    pub substeps: u32,
    /// Head, in cells, for a cell that holds twice what it can.
    pub stiff: i64,
    /// Head, in cells, for a full cell's worth of water gained in one sub-step (damps sound).
    pub damp: i64,
    /// Keep the weight of the water above as stored pressure, so that resting water is not
    /// squeezed. Without it only the over-full push is left.
    pub column: bool,
    /// A cell takes in no more than it has room for: what it cannot take stays where it was.
    pub room: bool,
    /// Still water starts to move only for a head difference over this (hundredths of a cell).
    pub rest: i64,
    /// Visit only the cells that water can go through, not every cell of an awake brick.
    pub skip: bool,
    /// Work out a cell's head and outflow once a sub-step, not once for each of its faces.
    pub cache: bool,
    /// Water shallower than this many units, lying on solid ground, stays where it is. It may
    /// still drop. 0 is off.
    pub film: i32,
    pub threads: usize,
}

impl Cfg {
    pub fn new(up: [f64; 3], threads: usize) -> Cfg {
        Cfg {
            up,
            substeps: 8,
            stiff: 48,
            damp: 12,
            column: true,
            room: true,
            rest: 0,
            skip: true,
            cache: true,
            film: 0,
            threads,
        }
    }
}

/// Numbers worked out once from [`Cfg`].
#[derive(Clone, Copy)]
struct Consts {
    /// Speed gained a sub-step for one cell of head across a face.
    g: i64,
    /// Up, in head units.
    up: [i64; 3],
    /// The face (0 to 5) that points most nearly down.
    down: usize,
    /// Friction: a share `1 >> drag` of the speed, and a fixed amount that stops the slowest.
    drag: u32,
    dry: i32,
    vmax: i32,
    stiff: i64,
    damp: i64,
    column: bool,
    room: bool,
    rest: i64,
    skip: bool,
    cache: bool,
    film: i32,
}

impl Consts {
    fn new(cfg: &Cfg) -> Consts {
        let dt = 0.05 / f64::from(cfg.substeps);
        let g = (9.81 * dt * dt / 0.1 * V1 as f64).round() as i64;
        let up = cfg.up.map(|c| (c * H1 as f64).round() as i64);
        let main = (0..3)
            .max_by(|&a, &b| cfg.up[a].abs().total_cmp(&cfg.up[b].abs()))
            .unwrap_or(2);
        Consts {
            g,
            up,
            down: 2 * main + usize::from(cfg.up[main] < 0.0),
            drag: 6 + cfg.substeps.max(1).ilog2(),
            dry: (g / 256) as i32,
            vmax: (V1 * 3 / 4) as i32,
            stiff: cfg.stiff,
            damp: cfg.damp,
            column: cfg.column,
            room: cfg.room,
            rest: cfg.rest * H1 / 100,
            skip: cfg.skip,
            cache: cfg.cache,
            film: cfg.film,
        }
    }
}

type Cells = Box<[AtomicI32; 512]>;
type Mask = [AtomicU64; 8];

fn cells() -> Cells {
    let v: Box<[AtomicI32]> = (0..512).map(|_| AtomicI32::new(0)).collect();
    v.try_into().expect("512 cells")
}

fn mask() -> Mask {
    std::array::from_fn(|_| AtomicU64::new(0))
}

#[inline]
fn bit(m: &Mask, i: usize) -> bool {
    m[i >> 6 & 7].load(Relaxed) >> (i & 63) & 1 != 0
}

#[inline]
fn set_bit(m: &Mask, i: usize) {
    m[i >> 6 & 7].fetch_or(1 << (i & 63), Relaxed);
}

#[inline]
fn put_bit(m: &Mask, i: usize, on: bool) {
    if on {
        set_bit(m, i);
    } else {
        m[i >> 6 & 7].fetch_and(!(1 << (i & 63)), Relaxed);
    }
}

fn any(m: &Mask) -> bool {
    m.iter().any(|w| w.load(Relaxed) != 0)
}

pub struct Br {
    pub coord: [i32; 3],
    /// The bricks at `-x, +x, -y, +y, -z, +z`.
    nb: [u32; 6],
    /// The Voxels the cell holds water in, bit `x | y << 1 | z << 2`.
    kept: Box<[u8; 512]>,
    cap: Box<[i32; 512]>,
    /// The height, in head units, of the bottom and the top of what the cell holds.
    base: Box<[i32; 512]>,
    top: Box<[i32; 512]>,
    /// Open Voxel pairs (0 to 4) on the `+x`, `+y` and `+z` faces.
    ap: [Box<[u8; 512]>; 3],
    m: Cells,
    /// The water as the sub-step began.
    mp: Cells,
    /// The water a cell had when it last counted as moving, and the calm sub-steps since.
    held: Cells,
    calm: Cells,
    /// Speeds of the `+` faces, and the buffer they are made in.
    v: [[Cells; 3]; 2],
    /// Units that went through each `+` face in this sub-step and in the one before.
    flux: [[Cells; 3]; 2],
    /// Whether `flux` may hold anything.
    flows: AtomicBool,
    /// `+` faces through which less went than their speed would carry, for want of room.
    limited: [Mask; 3],
    /// Head of the column above, and whether the column rests on the ground.
    p: [Cells; 2],
    rests: [Mask; 2],
    awake: Mask,
    changed: Mask,
    /// Cells whose water moved enough in this sub-step to count.
    stirred: Mask,
    /// Cells that took in water in this sub-step.
    got: Mask,
    /// Cells that may hold a flow in each buffer of `flux`.
    carries: [Mask; 2],
    /// Cells whose water changed in the last mass pass, so `mp` still differs from `m`.
    moved: Mask,
    /// Cells whose water changed since the last write-back.
    unwritten: Mask,
    /// Cells of a river that has a set flow.
    pub river: [u64; 8],
}

impl Br {
    fn new(coord: [i32; 3]) -> Br {
        Br {
            coord,
            nb: [NONE; 6],
            kept: Box::new([0; 512]),
            cap: Box::new([0; 512]),
            base: Box::new([0; 512]),
            top: Box::new([0; 512]),
            ap: std::array::from_fn(|_| Box::new([0; 512])),
            m: cells(),
            mp: cells(),
            held: cells(),
            calm: cells(),
            v: std::array::from_fn(|_| std::array::from_fn(|_| cells())),
            flux: std::array::from_fn(|_| std::array::from_fn(|_| cells())),
            flows: AtomicBool::new(false),
            limited: std::array::from_fn(|_| mask()),
            p: std::array::from_fn(|_| cells()),
            rests: std::array::from_fn(|_| mask()),
            awake: mask(),
            changed: mask(),
            stirred: mask(),
            got: mask(),
            carries: std::array::from_fn(|_| mask()),
            moved: mask(),
            unwritten: mask(),
            river: [0; 8],
        }
    }
}

/// The largest group of open Voxels of a 2×2×2 cell that touch by faces (ties: the one that
/// holds the lowest bit).
pub fn largest_group(open: u8) -> u8 {
    let mut left = open;
    let mut best = 0u8;
    while left != 0 {
        let mut group = left & left.wrapping_neg();
        loop {
            let mut grown = group;
            grown |= (group & 0xaa) >> 1 | (group & 0x55) << 1;
            grown |= (group & 0xcc) >> 2 | (group & 0x33) << 2;
            grown |= (group & 0xf0) >> 4 | (group & 0x0f) << 4;
            grown &= left;
            if grown == group {
                break;
            }
            group = grown;
        }
        if group.count_ones() > best.count_ones() {
            best = group;
        }
        left &= !group;
    }
    best
}

/// Open Voxel pairs on the `+k` face between a cell that keeps `a` and its neighbour that keeps
/// `b`.
fn pairs(k: usize, a: u8, b: u8) -> u8 {
    let across = match k {
        0 => (a >> 1) & b & 0x55,
        1 => (a >> 2) & b & 0x33,
        _ => (a >> 4) & b & 0x0f,
    };
    across.count_ones() as u8
}

#[derive(Clone, Copy)]
enum Pass {
    Flux,
    Mass,
    Speed,
    Wake,
}

#[derive(Clone, Copy)]
struct Job {
    pass: Pass,
    buf: usize,
    len: usize,
}

pub struct Grid {
    pub cfg: Cfg,
    c: Consts,
    pub bricks: Vec<Br>,
    map: std::collections::HashMap<[i32; 3], u32>,
    /// Brick indices in coordinate order.
    sorted: Vec<u32>,
    active: Vec<u32>,
    buf: usize,
    /// The set flow of a river, in speed units along each axis; `None` for still water.
    pub drive: Option<[i32; 3]>,
    /// Counts of work done: cells visited by the flux, mass and speed passes, heads worked out,
    /// and outflow sums worked out. Added to once a brick, for the report.
    work: [AtomicU64; 5],
}

/// The cell next to `(id, i)` through face `f` (`-x, +x, -y, +y, -z, +z`).
#[inline]
fn next(bricks: &[Br], id: u32, i: usize, f: usize) -> Option<(u32, usize)> {
    let shift = 3 * (f >> 1);
    let c = (i >> shift) & 7;
    let (inside, j) = if f & 1 == 1 {
        if c < 7 {
            (true, i + (1 << shift))
        } else {
            (false, i - (7 << shift))
        }
    } else if c > 0 {
        (true, i - (1 << shift))
    } else {
        (false, i + (7 << shift))
    };
    if inside {
        return Some((id, j));
    }
    let o = bricks[id as usize].nb[f];
    (o != NONE).then_some((o, j))
}

impl Grid {
    pub fn new(cfg: Cfg) -> Grid {
        Grid {
            cfg,
            c: Consts::new(&cfg),
            bricks: Vec::new(),
            map: Default::default(),
            sorted: Vec::new(),
            active: Vec::new(),
            buf: 0,
            drive: None,
            work: Default::default(),
        }
    }

    /// Sets what a cell keeps, its capacity and the heights of its bottom and top.
    fn shape(&mut self, id: usize, i: usize, open: u8) {
        let kept = largest_group(open);
        let up = self.cfg.up;
        let height = |v: usize| {
            (0..3)
                .map(|a| if v >> a & 1 != 0 { 0.25 } else { -0.25 } * up[a])
                .sum::<f64>()
        };
        let (low, high) = (0..8).fold((f64::MAX, f64::MIN), |(l, h), v| {
            (l.min(height(v)), h.max(height(v)))
        });
        let (mut lo, mut hi) = (high, low);
        for v in 0..8 {
            if kept >> v & 1 != 0 {
                lo = lo.min(height(v));
                hi = hi.max(height(v));
            }
        }
        let b = &mut self.bricks[id];
        b.kept[i] = kept;
        b.cap[i] = kept.count_ones() as i32 * VOXEL;
        let at = |h: f64| (h - low) / (high - low).max(1e-9);
        b.base[i] = if kept == 0 {
            0
        } else {
            (at(lo) * 0.5 * H1 as f64) as i32
        };
        b.top[i] = if kept == 0 {
            0
        } else {
            ((0.5 + at(hi) * 0.5) * H1 as f64) as i32
        };
    }

    /// Recomputes the three `+` face openings of a cell.
    fn openings(&mut self, id: u32, i: usize) {
        for k in 0..3 {
            let a = self.bricks[id as usize].kept[i];
            let open = next(&self.bricks, id, i, 2 * k + 1)
                .map_or(0, |(o, j)| pairs(k, a, self.bricks[o as usize].kept[j]));
            self.bricks[id as usize].ap[k][i] = open;
        }
    }

    /// Height of the water in a cell, without the pushes (0 to one cell).
    #[inline]
    fn level(b: &Br, i: usize) -> i64 {
        let cap = i64::from(b.cap[i]);
        if cap == 0 {
            return 0;
        }
        let m = i64::from(b.m[i].load(Relaxed)).min(cap);
        let (base, top) = (i64::from(b.base[i]), i64::from(b.top[i]));
        base + (top - base) * m / cap
    }

    #[inline]
    fn head(&self, b: &Br, i: usize, buf: usize) -> i64 {
        let m = i64::from(b.m[i].load(Relaxed));
        let over = m - i64::from(b.cap[i]);
        // A cell short of full takes less of the weight above, as steeply as an over-full one
        // presses more. The weight passed to the cells below is not softened.
        let short = self.c.stiff * (-over).max(0) * H1 / i64::from(FULL_CELL);
        let p = (i64::from(b.p[buf][i].load(Relaxed)) - short).max(0);
        let mut h = Self::level(b, i) + p;
        if over > 0 {
            h += self.c.stiff * over * H1 / i64::from(FULL_CELL);
        }
        if over > 0 || p > 0 {
            let gained = m - i64::from(b.mp[i].load(Relaxed));
            h += self.c.damp * gained * H1 / i64::from(FULL_CELL);
        }
        h
    }

    /// Whether the face of a cell that points down is closed.
    fn grounded(&self, id: u32, i: usize) -> bool {
        let k = self.c.down >> 1;
        if self.c.down & 1 == 1 {
            return self.bricks[id as usize].ap[k][i] == 0;
        }
        next(&self.bricks, id, i, self.c.down)
            .is_none_or(|(o, j)| self.bricks[o as usize].ap[k][j] == 0)
    }

    /// The head of the column above a cell, and whether the column rests on the ground. Reads the
    /// neighbours' values from the buffer `buf`.
    fn column(&self, id: u32, i: usize, buf: usize) -> (i32, bool) {
        let b = &self.bricks[id as usize];
        let cap = b.cap[i];
        let m = b.m[i].load(Relaxed);
        if !self.c.column || cap == 0 || m < cap - cap / 4 {
            return (0, false);
        }
        let open = |f: usize| -> Option<(u32, usize)> {
            let (o, j) = next(&self.bricks, id, i, f)?;
            let k = f >> 1;
            let pairs = if f & 1 == 1 {
                b.ap[k][i]
            } else {
                self.bricks[o as usize].ap[k][j]
            };
            (pairs > 0).then_some((o, j))
        };
        let rests =
            open(self.c.down).is_none_or(|(o, j)| bit(&self.bricks[o as usize].rests[buf], j));
        if !rests {
            return (0, false);
        }
        let own = Self::level(b, i);
        let from = |o: u32, j: usize, rise: i64| {
            let n = &self.bricks[o as usize];
            i64::from(n.p[buf][j].load(Relaxed)) + Self::level(n, j) + rise - own
        };
        // The cells above, by the square of how much their face points up.
        let (mut sum, mut weight) = (0i64, 0i64);
        for k in 0..3 {
            let up = self.c.up[k];
            if up.abs() < H1 / 8 {
                continue;
            }
            if let Some((o, j)) = open(2 * k + usize::from(up > 0)) {
                let w = up * up / H1;
                if self.bricks[o as usize].m[j].load(Relaxed) > 0 {
                    sum += from(o, j, up.abs()) * w;
                }
                weight += w;
            }
        }
        // Under a roof the head comes from the side.
        if weight == 0 {
            for f in 0..6 {
                if f == self.c.down {
                    continue;
                }
                if let Some((o, j)) = open(f) {
                    let up = self.c.up[f >> 1];
                    sum += from(o, j, if f & 1 == 1 { up } else { -up });
                    weight += 1;
                }
            }
        }
        let p = if weight == 0 { 0 } else { sum / weight };
        (p.max(0) as i32, true)
    }

    /// The summed speed of the faces water leaves a cell by, and the fastest of them.
    #[inline]
    fn leaving(&self, id: u32, i: usize, buf: usize) -> (i64, usize) {
        let b = &self.bricks[id as usize];
        let (mut sum, mut best, mut face) = (0i64, 0i64, 6);
        for k in 0..3 {
            let v = i64::from(b.v[buf][k][i].load(Relaxed));
            if v > 0 {
                let s = v * i64::from(b.ap[k][i]) / 4;
                sum += s;
                if s > best {
                    (best, face) = (s, 2 * k + 1);
                }
            }
            if let Some((o, j)) = next(&self.bricks, id, i, 2 * k) {
                let n = &self.bricks[o as usize];
                let v = i64::from(n.v[buf][k][j].load(Relaxed));
                if v < 0 {
                    let s = -v * i64::from(n.ap[k][j]) / 4;
                    sum += s;
                    if s > best {
                        (best, face) = (s, 2 * k);
                    }
                }
            }
        }
        (sum, face)
    }

    /// The units one face may bring into the cell `(id, i)` of a set-flow river: the room it had
    /// as the sub-step began, shared by what each face would bring. No flow can so leave such a
    /// cell more than an eighth over full, and no such cell takes in more than an eighth of
    /// itself in a sub-step (2 m/s for a full stream).
    fn room(&self, id: u32, i: usize, mine: i64, buf: usize) -> i64 {
        let b = &self.bricks[id as usize];
        let cap = i64::from(b.cap[i]);
        let room = cap + cap / 8 - i64::from(b.m[i].load(Relaxed));
        let mut all = 0;
        for f in 0..6 {
            let k = f >> 1;
            let Some((o, j)) = next(&self.bricks, id, i, f) else {
                continue;
            };
            // The face belongs to the cell on its `-` side.
            let (own, at, sign) = if f & 1 == 1 {
                (b, i, -1)
            } else {
                (&self.bricks[o as usize], j, 1)
            };
            let into = i64::from(sign * own.v[buf][k][at].load(Relaxed));
            if into > 0 && own.ap[k][at] > 0 && bit(&own.awake, at) {
                let d = &self.bricks[o as usize];
                let cap = i64::from(d.cap[j]);
                let m = i64::from(d.m[j].load(Relaxed)).min(cap + cap / 8);
                all += m * (into * i64::from(own.ap[k][at]) / 4);
            }
        }
        if all <= 0 {
            return 0;
        }
        room.max(0) * mine.min(all) / all
    }

    /// Pass 1: how many units go through each `+` face of the awake cells.
    fn flux(&self, id: u32, buf: usize) -> u64 {
        let b = &self.bricks[id as usize];
        b.flows.store(true, Relaxed);
        let mut wet = 0;
        // The outflow sums of this brick's cells, worked out when first asked for.
        let mut outflow = [(-1i64, 6usize); 512];
        let (mut visits, mut sums) = (0u64, 0u64);
        for w in 0..8 {
            // The awake cells, and those whose old flow has to be cleared.
            let mut todo = if self.c.skip {
                b.awake[w].load(Relaxed) | b.carries[buf][w].load(Relaxed)
            } else {
                !0
            };
            visits += u64::from(todo.count_ones());
            let mut carries = 0u64;
            let mut refused = [0u64; 3];
            while todo != 0 {
                let bit_at = todo.trailing_zeros() as usize;
                todo &= todo - 1;
                let i = w * 64 + bit_at;
                let awake = bit(&b.awake, i);
                if awake && b.m[i].load(Relaxed) > 0 {
                    wet += 1;
                }
                for k in 0..3 {
                    let v = if awake {
                        i64::from(b.v[buf][k][i].load(Relaxed))
                    } else {
                        0
                    };
                    let (mut flux, mut limited) = (0, false);
                    if v != 0
                        && b.ap[k][i] > 0
                        && let Some((o, j)) = next(&self.bricks, id, i, 2 * k + 1)
                    {
                        let (from, cell, face) = if v > 0 {
                            (id, i, 2 * k + 1)
                        } else {
                            (o, j, 2 * k)
                        };
                        let m = self.bricks[from as usize].m[cell].load(Relaxed);
                        if m > 0 {
                            let (sum, fastest) = if self.c.cache && from == id {
                                if outflow[cell].0 < 0 {
                                    sums += 1;
                                    outflow[cell] = self.leaving(from, cell, buf);
                                }
                                outflow[cell]
                            } else {
                                sums += 1;
                                self.leaving(from, cell, buf)
                            };
                            let speed = v.abs() * i64::from(b.ap[k][i]) / 4;
                            // A squeezed cell flows as one little over full: if all it holds
                            // counted, squeezing would make it stiffer, and the step would blow up.
                            let cap = self.bricks[from as usize].cap[cell];
                            let flows = i64::from(m.min(cap + cap / 8));
                            // A scrap of water leaves by its fastest face only, rounded up so
                            // that it does not stay behind for ever.
                            let units = if m < DROP {
                                if face == fastest {
                                    (i64::from(m) * speed.min(V1) + V1 - 1) >> 24
                                } else {
                                    0
                                }
                            } else if sum <= V1 {
                                (flows * speed) >> 24
                            } else {
                                flows * speed / sum
                            };
                            let (to, at) = if v > 0 { (o, j) } else { (id, i) };
                            // Only a set flow pushes on whatever is in its way.
                            let river = self.drive.is_some()
                                && self.bricks[to as usize].river[at >> 6] >> (at & 63) & 1 != 0;
                            let units = if self.c.room && river && units > 0 {
                                let most = self.room(to, at, flows.max(0) * speed, buf);
                                limited = most < units;
                                units.min(most)
                            } else {
                                units
                            };
                            flux = units as i32 * v.signum() as i32;
                        }
                    }
                    b.flux[buf][k][i].store(flux, Relaxed);
                    carries |= u64::from(flux != 0) << bit_at;
                    refused[k] |= u64::from(limited) << bit_at;
                }
            }
            b.carries[buf][w].store(carries, Relaxed);
            for k in 0..3 {
                b.limited[k][w].store(refused[k], Relaxed);
            }
        }
        self.work[0].fetch_add(visits, Relaxed);
        self.work[4].fetch_add(sums, Relaxed);
        wet
    }

    /// Pass 2: the water of each cell from what went through its six faces.
    fn mass(&self, id: u32, buf: usize) {
        let b = &self.bricks[id as usize];
        let mut changed = [0u64; 8];
        let mut got = [0u64; 8];
        let mut unwritten = [0u64; 8];
        let mut visits = 0u64;
        let mut todo = 0u64;
        for i in 0..512 {
            if i % 64 == 0 {
                // Water changes only next to a flow. `awake` covers a cell that was touched,
                // and `moved` brings `mp` up to date after the last change.
                let w = i / 64;
                todo = if self.c.skip {
                    self.around(b, w, |b| &b.carries[buf])
                        | b.awake[w].load(Relaxed)
                        | b.moved[w].load(Relaxed)
                } else {
                    !0
                };
                visits += u64::from(todo.count_ones());
            }
            if todo >> (i % 64) & 1 == 0 {
                continue;
            }
            let (mut delta, mut inflow) = (0i32, false);
            for k in 0..3 {
                let out = b.flux[buf][k][i].load(Relaxed);
                delta -= out;
                inflow |= out < 0;
                if let Some((o, j)) = next(&self.bricks, id, i, 2 * k) {
                    let into = self.bricks[o as usize].flux[buf][k][j].load(Relaxed);
                    delta += into;
                    inflow |= into > 0;
                }
            }
            let m = b.m[i].load(Relaxed);
            b.mp[i].store(m, Relaxed);
            if delta != 0 {
                b.m[i].store(m + delta, Relaxed);
                unwritten[i >> 6] |= 1 << (i & 63);
            }
            // The first water into a dry cell is a change however little it is: a falling or
            // spreading front is thin.
            let held = b.held[i].load(Relaxed);
            if (m + delta - held).abs() > STIR || (held == 0 && m + delta > 0) {
                changed[i >> 6] |= 1 << (i & 63);
            }
            if inflow {
                got[i >> 6] |= 1 << (i & 63);
            }
        }
        for w in 0..8 {
            b.changed[w].store(changed[w], Relaxed);
            b.stirred[w].store(changed[w], Relaxed);
            b.got[w].store(got[w], Relaxed);
            b.unwritten[w].fetch_or(unwritten[w], Relaxed);
            b.moved[w].store(unwritten[w], Relaxed);
        }
        self.work[1].fetch_add(visits, Relaxed);
    }

    /// The speed of the face `(a, k)` after the water that came into its two cells has brought its
    /// own speed along.
    fn carried(&self, a: (u32, usize), far: (u32, usize), k: usize, v: i64, buf: usize) -> i64 {
        let (mut water, mut momentum) = (0i64, 0i64);
        for (end, cell) in [a, far].into_iter().enumerate() {
            let b = &self.bricks[cell.0 as usize];
            if !bit(&b.got, cell.1) {
                continue;
            }
            for f in 0..6 {
                // The face between the two cells is the one being worked out.
                if f >> 1 == k && (f & 1 == 1) == (end == 0) {
                    continue;
                }
                let j = f >> 1;
                let into = if f & 1 == 1 {
                    -b.flux[buf][j][cell.1].load(Relaxed)
                } else {
                    next(&self.bricks, cell.0, cell.1, f).map_or(0, |(o, c)| {
                        self.bricks[o as usize].flux[buf][j][c].load(Relaxed)
                    })
                };
                if into <= 0 {
                    continue;
                }
                // The same face, one step towards where the water came from.
                let Some((o, c)) = next(&self.bricks, a.0, a.1, f) else {
                    continue;
                };
                let n = &self.bricks[o as usize];
                if n.ap[k][c] == 0 {
                    continue;
                }
                water += i64::from(into);
                momentum += i64::from(into) * i64::from(n.v[buf][k][c].load(Relaxed));
            }
        }
        if water == 0 {
            return v;
        }
        let held = i64::from(self.bricks[a.0 as usize].m[a.1].load(Relaxed))
            + i64::from(self.bricks[far.0 as usize].m[far.1].load(Relaxed));
        let stayed = (held - water).max(0);
        (stayed * v + momentum) / (stayed + water)
    }

    /// Pass 3: new speeds and new stored pressures of the awake cells.
    fn speed(&self, id: u32, buf: usize) {
        let b = &self.bricks[id as usize];
        let c = &self.c;
        let new = buf ^ 1;
        // The heads of this brick's cells, worked out when first asked for.
        let mut heads = [i64::MIN; 512];
        let (mut visits, mut worked) = (0u64, 0u64);
        for w in 0..8 {
            // Cells next to water that has just moved take part at once, so that what flows into
            // them keeps its speed.
            let mut awake = b.awake[w].load(Relaxed) | self.around(b, w, |b| &b.stirred);
            let mut changed = 0u64;
            let stirred = b.stirred[w].load(Relaxed);
            visits += u64::from(awake.count_ones());
            while awake != 0 {
                let bit_at = awake.trailing_zeros() as usize;
                awake &= awake - 1;
                let i = w * 64 + bit_at;
                for k in 0..3 {
                    let old = b.v[buf][k][i].load(Relaxed);
                    let mut v = 0i64;
                    if b.ap[k][i] > 0
                        && let Some((o, j)) = next(&self.bricks, id, i, 2 * k + 1)
                    {
                        let far = &self.bricks[o as usize];
                        let (ma, mb) = (b.m[i].load(Relaxed), far.m[j].load(Relaxed));
                        if ma > 0 || mb > 0 {
                            let mut old = i64::from(old);
                            // Water that was refused loses its speed: what is left is what went.
                            if bit(&b.limited[k], i) {
                                let flux = i64::from(b.flux[buf][k][i].load(Relaxed));
                                let from = if flux > 0 { &b.mp[i] } else { &far.mp[j] };
                                let from = i64::from(from.load(Relaxed)).max(1);
                                old = (flux * V1 / from * 4 / i64::from(b.ap[k][i]))
                                    .clamp(-i64::from(c.vmax), i64::from(c.vmax));
                            }
                            v = self.carried((id, i), (o, j), k, old, buf);
                            let mut head_of = |o: u32, j: usize| {
                                if c.cache && o == id {
                                    if heads[j] == i64::MIN {
                                        worked += 1;
                                        heads[j] = self.head(b, j, buf);
                                    }
                                    heads[j]
                                } else {
                                    worked += 1;
                                    self.head(&self.bricks[o as usize], j, buf)
                                }
                            };
                            let head = head_of(id, i) - head_of(o, j) - c.up[k];
                            if v != 0 || head.abs() > c.rest {
                                v += (head * c.g) >> 16;
                            }
                            // Friction, towards zero.
                            v -= v / (1 << c.drag);
                            v = v.signum() * (v.abs() - i64::from(c.dry)).max(0);
                            if let Some(flow) = self.drive
                                && b.river[w] >> bit_at & 1 != 0
                                && far.river[j >> 6] >> (j & 63) & 1 != 0
                            {
                                let f = i64::from(flow[k]);
                                if f > 0 && v < f {
                                    v = (v + (f >> 9).max(1)).min(f);
                                } else if f < 0 && v > f {
                                    v = (v + (f >> 9)).max(f);
                                }
                            }
                            v = v.clamp(-i64::from(c.vmax), i64::from(c.vmax));
                            let (md, mr, cap) = if v > 0 {
                                (ma, mb, b.cap[i])
                            } else {
                                (mb, ma, far.cap[j])
                            };
                            // Nothing to push; or a thin film at the edge of dry flat ground
                            // (surface tension).
                            let resting_film = || {
                                let (cell, face) = if v > 0 {
                                    ((id, i), 2 * k + 1)
                                } else {
                                    ((o, j), 2 * k)
                                };
                                face != c.down && self.grounded(cell.0, cell.1)
                            };
                            if md == 0
                                || (c.up[k].abs() < H1 * 3 / 10 && mr == 0 && md < cap / 16)
                                || (md < c.film && resting_film())
                            {
                                v = 0;
                            }
                        }
                    }
                    let v = v as i32;
                    b.v[new][k][i].store(v, Relaxed);
                }
                let (m, cap) = (b.m[i].load(Relaxed), b.cap[i]);
                let old_p = i64::from(b.p[buf][i].load(Relaxed));
                let p = if !c.column || cap == 0 || m < cap - cap / 4 {
                    0
                } else {
                    let over = i64::from(m - cap);
                    (old_p + over * H1 / (i64::from(FULL_CELL) * HOLD)).clamp(0, PMAX)
                };
                b.p[new][i].store(p as i32, Relaxed);
                let calm = if stirred >> bit_at & 1 != 0 {
                    b.held[i].store(m, Relaxed);
                    0
                } else {
                    (b.calm[i].load(Relaxed) + 1).min(CALM)
                };
                b.calm[i].store(calm, Relaxed);
                if calm < CALM {
                    changed |= 1 << bit_at;
                }
            }
            if changed != 0 {
                b.changed[w].fetch_or(changed, Relaxed);
            }
        }
        self.work[2].fetch_add(visits, Relaxed);
        self.work[3].fetch_add(worked, Relaxed);
    }

    /// The cells of layer `z` of a brick that are set in a mask or are next to one that is.
    fn around(&self, b: &Br, z: usize, mask: impl Fn(&Br) -> &Mask) -> u64 {
        const X0: u64 = 0x0101_0101_0101_0101;
        const X7: u64 = 0x8080_8080_8080_8080;
        let word = |brick: u32, z: usize| -> u64 {
            if brick == NONE {
                0
            } else {
                mask(&self.bricks[brick as usize])[z].load(Relaxed)
            }
        };
        let own = mask(b)[z].load(Relaxed);
        let mut out = own | (own << 1 & !X0) | (own >> 1 & !X7) | own << 8 | own >> 8;
        out |= (word(b.nb[0], z) >> 7) & X0;
        out |= (word(b.nb[1], z) & X0) << 7;
        out |= word(b.nb[2], z) >> 56;
        out |= word(b.nb[3], z) << 56;
        out |= if z > 0 {
            mask(b)[z - 1].load(Relaxed)
        } else {
            word(b.nb[4], 7)
        };
        out |= if z < 7 {
            mask(b)[z + 1].load(Relaxed)
        } else {
            word(b.nb[5], 0)
        };
        out
    }

    /// Pass 4: the cells at and next to a change are awake in the next sub-step.
    fn wake(&self, id: u32) {
        let b = &self.bricks[id as usize];
        for z in 0..8 {
            b.awake[z].store(self.around(b, z, |b| &b.changed), Relaxed);
        }
        // A brick that sleeps must not leave its last flows behind: a neighbour would add them
        // again.
        if !any(&b.awake) && b.flows.swap(false, Relaxed) {
            for cells in b.flux.iter().flatten() {
                for c in cells.iter() {
                    c.store(0, Relaxed);
                }
            }
            for word in b.carries.iter().chain(&b.limited).flatten() {
                word.store(0, Relaxed);
            }
        }
    }

    /// Gives newly loaded bricks the weight of the water above as stored pressure, so that still
    /// water starts still. This adds up columns from the top, round by round, and is used at load
    /// only; after that each cell's own pressure follows its own water.
    fn settle_columns(&mut self, around: &[u32]) {
        if !self.c.column {
            return;
        }
        let mut list: Vec<u32> = around.to_vec();
        for &id in around {
            let still = |&&o: &&u32| o != NONE && !any(&self.bricks[o as usize].awake);
            list.extend(self.bricks[id as usize].nb.iter().filter(still));
        }
        list.sort_unstable();
        list.dedup();
        let (buf, threads) = (self.buf, self.cfg.threads);
        for _ in 0..512 {
            let moved: Vec<bool> =
                machine::par_pieces(list.len().div_ceil(PIECE), threads, |piece| {
                    let mut moved = false;
                    for &id in &list[piece * PIECE..((piece + 1) * PIECE).min(list.len())] {
                        let b = &self.bricks[id as usize];
                        for i in 0..512 {
                            let (mut p, rests) = self.column(id, i, buf);
                            let old = b.p[buf][i].load(Relaxed);
                            if (p - old).abs() <= 64 {
                                p = old;
                            }
                            b.p[buf ^ 1][i].store(p, Relaxed);
                            put_bit(&b.rests[buf ^ 1], i, rests);
                            moved |= p != old || rests != bit(&b.rests[buf], i);
                        }
                    }
                    moved
                });
            machine::par_pieces(list.len().div_ceil(PIECE), threads, |piece| {
                for &id in &list[piece * PIECE..((piece + 1) * PIECE).min(list.len())] {
                    let b = &self.bricks[id as usize];
                    for i in 0..512 {
                        b.p[buf][i].store(b.p[buf ^ 1][i].load(Relaxed), Relaxed);
                    }
                    for w in 0..8 {
                        b.rests[buf][w].store(b.rests[buf ^ 1][w].load(Relaxed), Relaxed);
                    }
                }
            });
            if !moved.contains(&true) {
                break;
            }
        }
    }

    fn refresh_active(&mut self) {
        self.active = self
            .sorted
            .iter()
            .copied()
            .filter(|&id| any(&self.bricks[id as usize].awake))
            .collect();
    }

    /// One sub-step on a crew. Returns the awake cells that held water.
    fn substep(
        &self,
        crew: &machine::Crew<'_, Job>,
        active: &mut Vec<u32>,
        buf: usize,
        list: &[AtomicU32],
        wet: &AtomicU64,
        flags: &mut [u8],
        serial: &mut std::time::Duration,
    ) -> u64 {
        let run = |crew: &machine::Crew<'_, Job>, pass: Pass, ids: &[u32]| {
            for (slot, &id) in list.iter().zip(ids) {
                slot.store(id, Relaxed);
            }
            let job = Job {
                pass,
                buf,
                len: ids.len(),
            };
            crew.run(job, ids.len().div_ceil(PIECE));
        };
        wet.store(0, Relaxed);
        run(crew, Pass::Flux, active);

        // The water of an awake brick's neighbours may change too.
        let t = Instant::now();
        flags.fill(0);
        for &id in active.iter() {
            flags[id as usize] = 1;
            for &o in &self.bricks[id as usize].nb {
                if o != NONE {
                    flags[o as usize] = 1;
                }
            }
        }
        let touched: Vec<u32> = self
            .sorted
            .iter()
            .copied()
            .filter(|&id| flags[id as usize] != 0)
            .collect();
        *serial += t.elapsed();
        run(crew, Pass::Mass, &touched);
        run(crew, Pass::Speed, &touched);

        let t = Instant::now();
        flags.fill(0);
        for &id in active.iter() {
            flags[id as usize] = 1;
        }
        for &id in &touched {
            let b = &self.bricks[id as usize];
            if any(&b.changed) {
                flags[id as usize] = 1;
                for &o in &b.nb {
                    if o != NONE {
                        flags[o as usize] = 1;
                    }
                }
            }
        }
        let wake: Vec<u32> = self
            .sorted
            .iter()
            .copied()
            .filter(|&id| flags[id as usize] != 0)
            .collect();
        *serial += t.elapsed();
        run(crew, Pass::Wake, &wake);
        let t = Instant::now();
        *active = wake
            .into_iter()
            .filter(|&id| any(&self.bricks[id as usize].awake))
            .collect();
        *serial += t.elapsed();
        wet.load(Relaxed)
    }
}

impl Water for Grid {
    fn bytes_per_brick(&self) -> usize {
        // The struct, the kept and face bytes, then the 4-byte fields of each cell.
        std::mem::size_of::<Br>() + 512 * (1 + 3) + 512 * 4 * (4 + 2 + 6 + 6 + 2)
    }

    /// Gives the water that is held now a speed along `dir`, as stored data: nothing is woken.
    fn set_flow(&mut self, speed: f64, dir: [f64; 3]) {
        let dt = 0.05 / f64::from(self.cfg.substeps);
        let flow = dir.map(|d| (d * speed * dt / 0.1 * V1 as f64).round() as i32);
        self.drive = Some(flow);
        for b in &mut self.bricks {
            for i in 0..512 {
                if b.m[i].load(Relaxed) > 0 {
                    b.river[i >> 6] |= 1 << (i & 63);
                }
            }
        }
        for id in 0..self.bricks.len() as u32 {
            let b = &self.bricks[id as usize];
            for i in 0..512 {
                for k in 0..3 {
                    let both = b.river[i >> 6] >> (i & 63) & 1 != 0
                        && b.ap[k][i] > 0
                        && next(&self.bricks, id, i, 2 * k + 1).is_some_and(|(o, j)| {
                            self.bricks[o as usize].river[j >> 6] >> (j & 63) & 1 != 0
                        });
                    if both {
                        b.v[0][k][i].store(flow[k], Relaxed);
                        b.v[1][k][i].store(flow[k], Relaxed);
                    }
                }
            }
        }
    }

    /// Works out every cell's shape and face openings again: what the face rule costs.
    fn rebuild_faces(&mut self) {
        for id in 0..self.bricks.len() {
            for i in 0..512 {
                let kept = self.bricks[id].kept[i];
                self.shape(id, i, kept);
            }
            for i in 0..512 {
                self.openings(id as u32, i);
            }
        }
    }

    fn insert(&mut self, new: Vec<([i32; 3], Vec<CellIn>)>) {
        let mut added = Vec::new();
        for (coord, cells) in new {
            if self.map.contains_key(&coord) {
                continue;
            }
            let id = self.bricks.len() as u32;
            let mut b = Br::new(coord);
            for f in 0..6 {
                let mut at = coord;
                at[f >> 1] += if f & 1 == 1 { 1 } else { -1 };
                if let Some(&o) = self.map.get(&at) {
                    b.nb[f] = o;
                    self.bricks[o as usize].nb[f ^ 1] = id;
                }
            }
            self.map.insert(coord, id);
            let at = self
                .sorted
                .partition_point(|&o| self.bricks[o as usize].coord < coord);
            self.sorted.insert(at, id);
            self.bricks.push(b);
            for (i, c) in cells.iter().enumerate() {
                self.shape(id as usize, i, c.open);
                let b = &self.bricks[id as usize];
                let water = (c.wet & b.kept[i]).count_ones() as i32 * VOXEL;
                b.m[i].store(water, Relaxed);
                b.mp[i].store(water, Relaxed);
                b.held[i].store(water, Relaxed);
                // As loaded, water is at rest: only a real change wakes what is next to it.
                b.calm[i].store(CALM, Relaxed);
                // Water of a set-flow river that is loaded late is river water too.
                if self.drive.is_some() && water > 0 {
                    self.bricks[id as usize].river[i >> 6] |= 1 << (i & 63);
                }
            }
            added.push(id);
        }
        // The new bricks' own openings, and those of the cells that look into them.
        let mut faced = added.clone();
        for &id in &added {
            for f in [0, 2, 4] {
                let o = self.bricks[id as usize].nb[f];
                if o != NONE {
                    faced.push(o);
                }
            }
        }
        faced.sort_unstable();
        faced.dedup();
        for &id in &faced {
            for i in 0..512 {
                self.openings(id, i);
            }
        }
        self.settle_columns(&added);
    }

    fn holds(&self, coord: [i32; 3]) -> bool {
        self.map.contains_key(&coord)
    }

    fn brick_count(&self) -> usize {
        self.bricks.len()
    }

    fn sorted(&self) -> &[u32] {
        &self.sorted
    }

    fn coord(&self, id: u32) -> [i32; 3] {
        self.bricks[id as usize].coord
    }

    fn kept(&self, id: u32, i: usize) -> u8 {
        self.bricks[id as usize].kept[i]
    }

    fn mass(&self, id: u32, i: usize) -> i32 {
        self.bricks[id as usize].m[i].load(Relaxed)
    }

    fn set_mass(&mut self, id: u32, i: usize, m: i32) {
        let b = &self.bricks[id as usize];
        b.m[i].store(m, Relaxed);
        b.mp[i].store(m, Relaxed);
        set_bit(&b.unwritten, i);
    }

    fn set_open(&mut self, cells: &[(u32, usize, u8)]) {
        for &(id, i, open) in cells {
            self.shape(id as usize, i, open);
        }
        for &(id, i, _) in cells {
            self.openings(id, i);
            for k in 0..3 {
                if let Some((o, j)) = next(&self.bricks, id, i, 2 * k) {
                    self.openings(o, j);
                }
            }
        }
        let woken: Vec<(u32, usize)> = cells.iter().map(|&(id, i, _)| (id, i)).collect();
        self.touch(&woken);
    }

    fn touch(&mut self, cells: &[(u32, usize)]) {
        if cells.is_empty() {
            return;
        }
        for &(id, i) in cells {
            self.bricks[id as usize].calm[i].store(0, Relaxed);
            set_bit(&self.bricks[id as usize].awake, i);
            for f in 0..6 {
                if let Some((o, j)) = next(&self.bricks, id, i, f) {
                    set_bit(&self.bricks[o as usize].awake, j);
                }
            }
        }
        self.refresh_active();
    }

    fn wake_all(&mut self) {
        let mut wet = Vec::new();
        for &id in &self.sorted {
            for i in 0..512 {
                if self.bricks[id as usize].m[i].load(Relaxed) > 0 {
                    wet.push((id, i));
                }
            }
        }
        self.touch(&wet);
    }

    fn tick(&mut self) -> StepStats {
        let started = Instant::now();
        let mut st = StepStats::default();
        if self.active.is_empty() {
            return st;
        }
        st.active_bricks = self.active.len() as u64;
        let mut active = std::mem::take(&mut self.active);
        let mut buf = self.buf;
        let list: Vec<AtomicU32> = (0..self.bricks.len()).map(|_| AtomicU32::new(0)).collect();
        let wet = AtomicU64::new(0);
        let mut flags = vec![0u8; self.bricks.len()];
        let mut serial = std::time::Duration::ZERO;
        let grid = &*self;
        machine::with_crew(
            grid.cfg.threads,
            |job: Job, piece| {
                let range = piece * PIECE..((piece + 1) * PIECE).min(job.len);
                let mut count = 0;
                for slot in &list[range] {
                    let id = slot.load(Relaxed);
                    match job.pass {
                        Pass::Flux => count += grid.flux(id, job.buf),
                        Pass::Mass => grid.mass(id, job.buf),
                        Pass::Speed => grid.speed(id, job.buf),
                        Pass::Wake => grid.wake(id),
                    }
                }
                wet.fetch_add(count, Relaxed);
            },
            |crew| {
                for _ in 0..grid.cfg.substeps {
                    if active.is_empty() {
                        break;
                    }
                    let n =
                        grid.substep(crew, &mut active, buf, &list, &wet, &mut flags, &mut serial);
                    st.active = st.active.max(n);
                    buf ^= 1;
                }
            },
        );
        self.active = active;
        self.buf = buf;
        st.serial = serial;
        st.total = started.elapsed();
        st
    }

    fn work(&self) -> [u64; 5] {
        std::array::from_fn(|i| self.work[i].load(Relaxed))
    }

    fn take_unwritten(&mut self) -> Vec<(u32, [u64; 8])> {
        let mut out = Vec::new();
        for &id in &self.sorted {
            let words: [u64; 8] =
                std::array::from_fn(|w| self.bricks[id as usize].unwritten[w].swap(0, Relaxed));
            if words != [0; 8] {
                out.push((id, words));
            }
        }
        out
    }

    fn missing_neighbours(&self) -> Vec<[i32; 3]> {
        let mut out = Vec::new();
        for &id in &self.active {
            let b = &self.bricks[id as usize];
            for z in -1..=1 {
                for y in -1..=1 {
                    for x in -1..=1 {
                        let at = [b.coord[0] + x, b.coord[1] + y, b.coord[2] + z];
                        if !self.map.contains_key(&at) {
                            out.push(at);
                        }
                    }
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    fn asleep(&self) -> bool {
        self.active.is_empty()
    }

    fn capacity(&self, id: u32, i: usize) -> i32 {
        self.bricks[id as usize].cap[i]
    }

    /// FNV-1a over water, speeds and column heads in coordinate order.
    fn hash(&self) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut eat = |v: u64| h = (h ^ v).wrapping_mul(0x100_0000_01b3);
        for &id in &self.sorted {
            let b = &self.bricks[id as usize];
            if (0..512).all(|i| b.m[i].load(Relaxed) == 0) {
                continue;
            }
            b.coord.iter().for_each(|&c| eat(c as u64));
            for i in 0..512 {
                eat(b.m[i].load(Relaxed) as u64);
                for k in 0..3 {
                    eat(b.v[self.buf][k][i].load(Relaxed) as u64);
                }
                eat(b.p[self.buf][i].load(Relaxed) as u64);
                for k in 0..3 {
                    eat(b.flux[self.buf ^ 1][k][i].load(Relaxed) as u64);
                }
            }
        }
        h
    }
}
