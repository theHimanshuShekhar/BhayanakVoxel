//! Connectivity searches. A Voxel is held up when a path of structural Voxels leads from it to
//! one nearer the Planet's centre than `floor` (the ground).

use crate::grid::*;
use brick_store::{BrickCoord, VoxelMask};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

/// The search rules. `conn` is 6 (faces) or 26 (faces, edges and corners).
#[derive(Clone, Copy)]
pub struct Rules {
    pub conn: u8,
    /// Voxels whose middle is nearer the centre than this hold everything up. In fine Voxels.
    pub floor: Option<f64>,
    /// Fine Voxels in one cell of the grid (1, 2 or 4).
    pub scale: i32,
    pub budget: u64,
}

fn radius2(cell: [i32; 3], scale: i32) -> f64 {
    let p = cell.map(|c| (f64::from(c) + 0.5) * f64::from(scale));
    dot(p, p)
}

/// The Voxels of a brick that are ground.
pub fn ground_mask(coord: [i32; 3], mask: &VoxelMask, rules: Rules) -> VoxelMask {
    let Some(floor) = rules.floor else {
        return EMPTY;
    };
    let middle = coord.map(|c| (f64::from(c) * 8.0 + 4.0) * f64::from(rules.scale));
    let mid = dot(middle, middle).sqrt();
    let half = 4.0 * f64::from(rules.scale) * 1.7321;
    if mid - half >= floor {
        return EMPTY;
    }
    if mid + half < floor {
        return *mask;
    }
    let mut out = EMPTY;
    for i in bits(mask) {
        let cell = [
            coord[0] * 8 + (i & 7) as i32,
            coord[1] * 8 + (i >> 3 & 7) as i32,
            coord[2] * 8 + (i >> 6) as i32,
        ];
        if radius2(cell, rules.scale) < floor * floor {
            set(&mut out, i);
        }
    }
    out
}

const X0: u64 = 0x0101_0101_0101_0101;
const X7: u64 = 0x8080_8080_8080_8080;

fn grow_x(w: u64) -> u64 {
    ((w & !X7) << 1) | ((w & !X0) >> 1)
}
fn grow_y(w: u64) -> u64 {
    (w << 8) | (w >> 8)
}

/// One step of growth inside the brick.
pub fn dilate(m: &VoxelMask, conn: u8) -> VoxelMask {
    if conn == 6 {
        std::array::from_fn(|z| {
            let mut w = m[z] | grow_x(m[z]) | grow_y(m[z]);
            if z > 0 {
                w |= m[z - 1];
            }
            if z < 7 {
                w |= m[z + 1];
            }
            w
        })
    } else {
        let flat: VoxelMask = std::array::from_fn(|z| {
            let w = m[z] | grow_x(m[z]);
            w | grow_y(w)
        });
        std::array::from_fn(|z| {
            let mut w = flat[z];
            if z > 0 {
                w |= flat[z - 1];
            }
            if z < 7 {
                w |= flat[z + 1];
            }
            w
        })
    }
}

/// All the Voxels of `mask` that `start` reaches without leaving the brick.
pub fn close(start: &VoxelMask, mask: &VoxelMask, conn: u8) -> VoxelMask {
    let mut all = *start;
    loop {
        let mut next = dilate(&all, conn);
        for z in 0..8 {
            next[z] = (next[z] & mask[z]) | all[z];
        }
        if next == all {
            return all;
        }
        all = next;
    }
}

/// The neighbouring bricks that a Voxel can touch.
pub fn directions(conn: u8) -> &'static [[i8; 3]] {
    const FACES: [[i8; 3]; 6] = [
        [-1, 0, 0],
        [1, 0, 0],
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
    ];
    const ALL: [[i8; 3]; 26] = {
        let mut out = [[0i8; 3]; 26];
        let (mut i, mut n) = (0, 0);
        while i < 27 {
            if i != 13 {
                out[n] = [(i % 3) as i8 - 1, (i / 3 % 3) as i8 - 1, (i / 9) as i8 - 1];
                n += 1;
            }
            i += 1;
        }
        out
    };
    if conn == 6 { &FACES } else { &ALL }
}

/// What the Voxels `m` of a brick touch in the neighbour brick in direction `d`.
pub fn spill(m: &VoxelMask, d: [i8; 3], conn: u8) -> VoxelMask {
    let mut out = *m;
    let wide = conn == 26;
    for w in &mut out {
        match d[0] {
            1 => *w = (*w & X7) >> 7,
            -1 => *w = (*w & X0) << 7,
            _ if wide => *w |= grow_x(*w),
            _ => {}
        }
        match d[1] {
            1 => *w >>= 56,
            -1 => *w <<= 56,
            _ if wide => *w |= grow_y(*w),
            _ => {}
        }
    }
    match d[2] {
        1 => out = [out[7], 0, 0, 0, 0, 0, 0, 0],
        -1 => out = [0, 0, 0, 0, 0, 0, 0, out[0]],
        _ if wide => {
            let m = out;
            for z in 0..8 {
                if z > 0 {
                    out[z] |= m[z - 1];
                }
                if z < 7 {
                    out[z] |= m[z + 1];
                }
            }
        }
        _ => {}
    }
    out
}

pub fn step(c: [i32; 3], d: [i8; 3]) -> [i32; 3] {
    std::array::from_fn(|a| c[a] + i32::from(d[a]))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fate {
    /// Nothing holds it: it falls.
    Loose,
    /// It reaches the ground.
    Held,
    /// The last unfinished front, taken to be the rest of the world.
    AssumedHeld,
    /// The budget ran out first.
    Unknown,
}

pub struct Component {
    pub voxels: u64,
    pub fate: Fate,
    /// The Voxels found, by brick, sorted.
    pub bricks: Vec<([i32; 3], VoxelMask)>,
}

pub struct Found {
    pub components: Vec<Component>,
    pub visited: u64,
    pub bricks: usize,
}

impl Found {
    pub fn loose(&self) -> u64 {
        self.components
            .iter()
            .filter(|c| c.fate == Fate::Loose)
            .map(|c| c.voxels)
            .sum()
    }
    /// A hash of the loose Voxels, the same for any order of search.
    pub fn hash(&self) -> u64 {
        let mut all: Vec<([i32; 3], VoxelMask)> = self
            .components
            .iter()
            .filter(|c| c.fate == Fate::Loose)
            .flat_map(|c| c.bricks.iter().copied())
            .collect();
        all.sort_unstable();
        hash(&all)
    }
    pub fn summary(&self) -> String {
        let mut by = [0u64; 4];
        let mut n = [0u32; 4];
        for c in &self.components {
            by[c.fate as usize] += c.voxels;
            n[c.fate as usize] += 1;
        }
        format!(
            "loose {} in {}, held {} in {}, assumed {} in {}, unknown {} in {}; visited {} in {} bricks",
            by[0], n[0], by[1], n[1], by[2], n[2], by[3], n[3], self.visited, self.bricks
        )
    }
}

pub fn hash(all: &[([i32; 3], VoxelMask)]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for (c, m) in all {
        for v in c.iter().map(|&v| v as u32 as u64).chain(m.iter().copied()) {
            h = (h ^ v).wrapping_mul(0x100_0000_01b3);
        }
    }
    h
}

/// The Voxels that touch a removed Voxel: where a search has to start.
pub fn seeds(
    masks: &mut impl Source,
    removed: &[[i32; 3]],
    conn: u8,
) -> Vec<([i32; 3], VoxelMask)> {
    let mut gone = Masks::default();
    for &v in removed {
        gone.set_voxel(v);
    }
    let mut out: FastMap<[i32; 3], VoxelMask> = FastMap::default();
    for c in gone.sorted_coords() {
        let m = gone.0[&c];
        let mut add = |at: [i32; 3], touch: VoxelMask| {
            if any(&touch) {
                let there = masks.mask(BrickCoord(at));
                let e = out.entry(at).or_insert(EMPTY);
                for z in 0..8 {
                    e[z] |= touch[z] & there[z];
                }
            }
        };
        add(c, dilate(&m, conn));
        for &d in directions(conn) {
            add(step(c, d), spill(&m, d, conn));
        }
    }
    let mut out: Vec<_> = out.into_iter().filter(|(_, m)| any(m)).collect();
    out.sort_unstable();
    out
}

// ---------------------------------------------------------------- one Voxel at a time

/// A plain flood fill, one Voxel at a time, from the Voxel `start`: what the spec describes.
pub fn voxel_flood(source: &mut impl Source, start: [i32; 3], rules: Rules) -> Found {
    struct Slot {
        coord: [i32; 3],
        mask: VoxelMask,
        seen: VoxelMask,
        ground: VoxelMask,
        near: [u32; 27],
    }
    const NONE: u32 = u32::MAX;
    let mut slots: Vec<Slot> = Vec::new();
    let mut index: FastMap<[i32; 3], u32> = FastMap::default();
    let mut load = |slots: &mut Vec<Slot>, source: &mut dyn FnMut([i32; 3]) -> VoxelMask, c| {
        *index.entry(c).or_insert_with(|| {
            let mask = source(c);
            slots.push(Slot {
                coord: c,
                mask,
                seen: EMPTY,
                ground: ground_mask(c, &mask, rules),
                near: [NONE; 27],
            });
            slots.len() as u32 - 1
        })
    };
    let mut read = |c| source.mask(BrickCoord(c));
    let first = load(&mut slots, &mut read, start.map(|c| c.div_euclid(8)));
    let l = start.map(|c| c.rem_euclid(8) as usize);
    let at = l[0] + 8 * l[1] + 64 * l[2];
    let mut queue = VecDeque::new();
    let mut visited = 0u64;
    let mut fate = Fate::Loose;
    if get(&slots[first as usize].mask, at) {
        set(&mut slots[first as usize].seen, at);
        queue.push_back((first, at as u16));
        visited = 1;
    }
    let dirs = directions(rules.conn);
    'search: while let Some((s, i)) = queue.pop_front() {
        let i = usize::from(i);
        if get(&slots[s as usize].ground, i) {
            fate = Fate::Held;
            break;
        }
        let p = [(i & 7) as i32, (i >> 3 & 7) as i32, (i >> 6) as i32];
        for d in dirs {
            let q: [i32; 3] = std::array::from_fn(|a| p[a] + i32::from(d[a]));
            let over = q.map(|v| v.div_euclid(8));
            let mut t = s;
            if over != [0; 3] {
                let k = ((over[0] + 1) + 3 * (over[1] + 1) + 9 * (over[2] + 1)) as usize;
                t = slots[s as usize].near[k];
                if t == NONE {
                    let c = slots[s as usize].coord;
                    let c = std::array::from_fn(|a| c[a] + over[a]);
                    t = load(&mut slots, &mut read, c);
                    slots[s as usize].near[k] = t;
                }
            }
            let j =
                (q[0].rem_euclid(8) + 8 * q[1].rem_euclid(8) + 64 * q[2].rem_euclid(8)) as usize;
            let slot = &mut slots[t as usize];
            if get(&slot.mask, j) && !get(&slot.seen, j) {
                set(&mut slot.seen, j);
                visited += 1;
                if visited >= rules.budget {
                    fate = Fate::Unknown;
                    break 'search;
                }
                queue.push_back((t, j as u16));
            }
        }
    }
    let mut bricks: Vec<_> = slots
        .iter()
        .filter(|s| any(&s.seen))
        .map(|s| (s.coord, s.seen))
        .collect();
    bricks.sort_unstable();
    Found {
        visited,
        bricks: slots.len(),
        components: vec![Component {
            voxels: visited,
            fate,
            bricks,
        }],
    }
}

// ---------------------------------------------------------------- a brick of bits at a time

#[derive(Clone, Copy)]
pub struct Plan {
    /// Take the brick nearest the Planet's centre first, not the oldest.
    pub down: bool,
    /// Grow the smallest front first, so that both sides of a cut are searched at once.
    pub smallest: bool,
    /// Stop when one front alone is unfinished: it is the rest of the world.
    pub last: bool,
}

struct Share {
    front: u32,
    reached: VoxelMask,
    pending: VoxelMask,
}

struct Slot {
    coord: [i32; 3],
    mask: VoxelMask,
    ground: VoxelMask,
    reached: VoxelMask,
    shares: Vec<Share>,
    near: [u32; 27],
}

struct Front {
    parent: u32,
    queue: BinaryHeap<Reverse<(u64, u32, u32)>>,
    voxels: u64,
    held: bool,
}

const NONE: u32 = u32::MAX;

struct Fronts {
    slots: Vec<Slot>,
    index: FastMap<[i32; 3], u32>,
    fronts: Vec<Front>,
    rules: Rules,
    down: bool,
    order: u64,
    visited: u64,
}

impl Fronts {
    fn load(&mut self, source: &mut impl Source, c: [i32; 3]) -> u32 {
        if let Some(&s) = self.index.get(&c) {
            return s;
        }
        let mask = source.mask(BrickCoord(c));
        let s = self.slots.len() as u32;
        self.slots.push(Slot {
            coord: c,
            mask,
            ground: ground_mask(c, &mask, self.rules),
            reached: EMPTY,
            shares: Vec::new(),
            near: [NONE; 27],
        });
        self.index.insert(c, s);
        s
    }

    fn root(&mut self, mut f: u32) -> u32 {
        while self.fronts[f as usize].parent != f {
            let up = self.fronts[self.fronts[f as usize].parent as usize].parent;
            self.fronts[f as usize].parent = up;
            f = up;
        }
        f
    }

    fn union(&mut self, a: u32, b: u32) -> u32 {
        let (mut a, mut b) = (self.root(a), self.root(b));
        if a == b {
            return a;
        }
        if self.fronts[a as usize].queue.len() < self.fronts[b as usize].queue.len() {
            std::mem::swap(&mut a, &mut b);
        }
        let mut queue = std::mem::take(&mut self.fronts[b as usize].queue);
        let (voxels, held) = (self.fronts[b as usize].voxels, self.fronts[b as usize].held);
        self.fronts[b as usize].parent = a;
        let keep = &mut self.fronts[a as usize];
        keep.queue.append(&mut queue);
        keep.voxels += voxels;
        keep.held |= held;
        a
    }

    /// Front `f` has reached `bits` of slot `s`: join the fronts that are there, and keep what is
    /// new. `grow` says that the new Voxels still have to be spread.
    fn give(&mut self, f: u32, s: u32, bits_in: VoxelMask) {
        let mut f = self.root(f);
        let slot = &self.slots[s as usize];
        let mut old = EMPTY;
        for z in 0..8 {
            old[z] = bits_in[z] & slot.reached[z];
        }
        if any(&old) {
            let others: Vec<u32> = slot
                .shares
                .iter()
                .filter(|h| (0..8).any(|z| h.reached[z] & old[z] != 0))
                .map(|h| h.front)
                .collect();
            for g in others {
                f = self.union(f, g);
            }
        }
        let slot = &mut self.slots[s as usize];
        let mut new = EMPTY;
        for z in 0..8 {
            new[z] = bits_in[z] & !slot.reached[z];
        }
        if !any(&new) {
            return;
        }
        let held = (0..8).any(|z| new[z] & slot.ground[z] != 0);
        let key = if self.down {
            let c = slot.coord;
            radius2(c.map(|v| v * 8 + 4), self.rules.scale) as u64
        } else {
            self.order += 1;
            self.order
        };
        let k = match slot.shares.iter().position(|h| h.front == f) {
            Some(k) => k,
            None => {
                slot.shares.push(Share {
                    front: f,
                    reached: EMPTY,
                    pending: EMPTY,
                });
                slot.shares.len() - 1
            }
        };
        let idle = !any(&slot.shares[k].pending);
        for z in 0..8 {
            slot.reached[z] |= new[z];
            slot.shares[k].reached[z] |= new[z];
            slot.shares[k].pending[z] |= new[z];
        }
        let n = count(&new);
        self.visited += n;
        let front = &mut self.fronts[f as usize];
        front.voxels += n;
        front.held |= held;
        if idle {
            front.queue.push(Reverse((key, s, k as u32)));
        }
    }

    fn expand(&mut self, source: &mut impl Source, f: u32, s: u32, k: u32) {
        let conn = self.rules.conn;
        let slot = &mut self.slots[s as usize];
        let start = std::mem::replace(&mut slot.shares[k as usize].pending, EMPTY);
        if !any(&start) {
            return;
        }
        let all = close(&start, &slot.mask, conn);
        let mut grown = EMPTY;
        for z in 0..8 {
            grown[z] = all[z] & !start[z];
        }
        // What grew inside this brick is not spread again: this pass spreads it.
        if any(&grown) {
            self.give(f, s, grown);
            let slot = &mut self.slots[s as usize];
            for share in &mut slot.shares {
                for z in 0..8 {
                    share.pending[z] &= !all[z];
                }
            }
        }
        for &d in directions(conn) {
            let over = spill(&all, d, conn);
            if !any(&over) {
                continue;
            }
            let i = ((d[0] + 1) + 3 * (d[1] + 1) + 9 * (d[2] + 1)) as usize;
            let mut n = self.slots[s as usize].near[i];
            if n == NONE {
                let c = step(self.slots[s as usize].coord, d);
                n = self.load(source, c);
                self.slots[s as usize].near[i] = n;
            }
            let mut there = EMPTY;
            let mask = &self.slots[n as usize].mask;
            for z in 0..8 {
                there[z] = over[z] & mask[z];
            }
            if any(&there) {
                self.give(f, n, there);
            }
        }
    }
}

/// Flood from `seeds` a brick of bits at a time, one front for each piece of the seeds that is
/// joined inside its brick.
pub fn fronts(
    source: &mut impl Source,
    seeds: &[([i32; 3], VoxelMask)],
    rules: Rules,
    plan: Plan,
) -> Found {
    let mut it = Fronts {
        slots: Vec::new(),
        index: FastMap::default(),
        fronts: Vec::new(),
        rules,
        down: plan.down,
        order: 0,
        visited: 0,
    };
    for &(c, m) in seeds {
        let s = it.load(source, c);
        let mask = it.slots[s as usize].mask;
        let mut left: VoxelMask = std::array::from_fn(|z| m[z] & mask[z]);
        while any(&left) {
            let first = bits(&left).next().expect("a bit");
            let mut one = EMPTY;
            set(&mut one, first);
            let part = close(&one, &mask, rules.conn);
            let mut start = EMPTY;
            for z in 0..8 {
                start[z] = part[z] & left[z];
                left[z] &= !part[z];
            }
            let f = it.fronts.len() as u32;
            it.fronts.push(Front {
                parent: f,
                queue: BinaryHeap::new(),
                voxels: 0,
                held: false,
            });
            it.give(f, s, start);
        }
    }
    let mut live: Vec<u32> = (0..it.fronts.len() as u32).collect();
    let mut out_of_budget = false;
    loop {
        live.retain(|&f| {
            let x = &it.fronts[f as usize];
            x.parent == f && !x.queue.is_empty() && !x.held
        });
        if live.is_empty() || (plan.last && live.len() == 1 && !held_any(&it)) {
            break;
        }
        if it.visited >= rules.budget {
            out_of_budget = true;
            break;
        }
        let f = if plan.smallest {
            *live
                .iter()
                .min_by_key(|&&f| (it.fronts[f as usize].voxels, f))
                .expect("a front")
        } else {
            live[0]
        };
        // A few bricks at a time, so that choosing a front is not the whole cost.
        for _ in 0..8 {
            let f = it.root(f);
            if it.fronts[f as usize].held {
                break;
            }
            let Some(Reverse((_, s, k))) = it.fronts[f as usize].queue.pop() else {
                break;
            };
            it.expand(source, f, s, k);
        }
    }
    let any_held = held_any(&it);
    let mut parts: Vec<Vec<([i32; 3], VoxelMask)>> = vec![Vec::new(); it.fronts.len()];
    for s in 0..it.slots.len() {
        for k in 0..it.slots[s].shares.len() {
            let f = it.root(it.slots[s].shares[k].front) as usize;
            let c = it.slots[s].coord;
            let m = it.slots[s].shares[k].reached;
            match parts[f].last_mut() {
                Some(last) if last.0 == c => {
                    for z in 0..8 {
                        last.1[z] |= m[z];
                    }
                }
                _ => parts[f].push((c, m)),
            }
        }
    }
    let mut components = Vec::new();
    for (f, mut bricks) in parts.into_iter().enumerate() {
        if bricks.is_empty() {
            continue;
        }
        bricks.sort_unstable();
        let x = &it.fronts[f];
        let fate = if x.held {
            Fate::Held
        } else if x.queue.is_empty() {
            Fate::Loose
        } else if plan.last && !out_of_budget && !any_held && live.len() == 1 {
            Fate::AssumedHeld
        } else {
            Fate::Unknown
        };
        components.push(Component {
            voxels: x.voxels,
            fate,
            bricks,
        });
    }
    Found {
        visited: it.visited,
        bricks: it.slots.len(),
        components,
    }
}

fn held_any(it: &Fronts) -> bool {
    it.fronts
        .iter()
        .enumerate()
        .any(|(f, x)| x.parent == f as u32 && x.held)
}

// ---------------------------------------------------------------- on many threads

/// A flood from `seeds` in waves: all the bricks of a wave are spread at once on `threads`
/// threads, and their results joined in order.
pub fn waves(
    masks: &Masks,
    seeds: &[([i32; 3], VoxelMask)],
    rules: Rules,
    threads: usize,
) -> Found {
    struct Out {
        slot: u32,
        all: VoxelMask,
        over: Vec<([i32; 3], VoxelMask)>,
    }
    let mut index: FastMap<[i32; 3], u32> = FastMap::default();
    // coord, reached, pending
    let mut slots: Vec<([i32; 3], VoxelMask, VoxelMask)> = Vec::new();
    let mut wave: Vec<u32> = Vec::new();
    let mut visited = 0;
    let mut give = |slots: &mut Vec<([i32; 3], VoxelMask, VoxelMask)>,
                    wave: &mut Vec<u32>,
                    visited: &mut u64,
                    c: [i32; 3],
                    m: VoxelMask| {
        let s = *index.entry(c).or_insert_with(|| {
            slots.push((c, EMPTY, EMPTY));
            slots.len() as u32 - 1
        });
        let slot = &mut slots[s as usize];
        let idle = !any(&slot.2);
        let mut added = false;
        for z in 0..8 {
            let new = m[z] & !slot.1[z];
            slot.1[z] |= new;
            slot.2[z] |= new;
            *visited += u64::from(new.count_ones());
            added |= new != 0;
        }
        if idle && added {
            wave.push(s);
        }
    };
    for &(c, m) in seeds {
        give(&mut slots, &mut wave, &mut visited, c, m);
    }
    while !wave.is_empty() && visited < rules.budget {
        let work: Vec<(u32, [i32; 3], VoxelMask)> = wave
            .drain(..)
            .map(|s| {
                let slot = &mut slots[s as usize];
                (s, slot.0, std::mem::replace(&mut slot.2, EMPTY))
            })
            .collect();
        let spread = |&(slot, c, start): &(u32, [i32; 3], VoxelMask)| {
            let mask = masks.0.get(&c).copied().unwrap_or(EMPTY);
            let all = close(&start, &mask, rules.conn);
            let mut over = Vec::new();
            for &d in directions(rules.conn) {
                let m = spill(&all, d, rules.conn);
                if !any(&m) {
                    continue;
                }
                let n = step(c, d);
                if let Some(there) = masks.0.get(&n) {
                    let m: VoxelMask = std::array::from_fn(|z| m[z] & there[z]);
                    if any(&m) {
                        over.push((n, m));
                    }
                }
            }
            Out { slot, all, over }
        };
        // A short wave costs more to share out than to do.
        let out = if work.len() < 64 {
            work.iter().map(spread).collect()
        } else {
            machine::par_map(&work, 32, threads, spread)
        };
        for o in out {
            let c = slots[o.slot as usize].0;
            give(&mut slots, &mut wave, &mut visited, c, o.all);
            // What grew inside the brick has been spread.
            let slot = &mut slots[o.slot as usize];
            for z in 0..8 {
                slot.2[z] &= !o.all[z];
            }
            for (n, m) in o.over {
                give(&mut slots, &mut wave, &mut visited, n, m);
            }
        }
        // A brick whose pending was spread by its own pass has nothing to do.
        wave.retain(|&s| any(&slots[s as usize].2));
    }
    let mut bricks: Vec<_> = slots.iter().map(|s| (s.0, s.1)).collect();
    bricks.sort_unstable();
    Found {
        visited,
        bricks: slots.len(),
        components: vec![Component {
            voxels: visited,
            fate: if visited >= rules.budget {
                Fate::Unknown
            } else {
                Fate::Loose
            },
            bricks,
        }],
    }
}
