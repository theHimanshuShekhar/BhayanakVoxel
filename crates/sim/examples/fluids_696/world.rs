//! The real brick store under a flow method: cells are made from it, and changes written back.
//! Taken from `fluids_172/world.rs`, without sand.

use crate::method::{CellIn, StepStats, Water, cell_of, height_order, spatial};
use brick_store::{
    Brick, BrickCoord, BrickStore, Material, VOXELS_PER_METRE as VPM, VoxelCoord, is_small_plant,
    is_wet,
};
use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

pub const WATER: Material = brick_store::WATER_MATERIAL;
pub const SOLID: Material = Material(1);

/// A place with its own axes: `ex`, `ey` along the ground and `up` away from the Planet's centre.
#[derive(Clone, Copy)]
pub struct Frame {
    pub origin: [f64; 3],
    pub ex: [f64; 3],
    pub ey: [f64; 3],
    pub up: [f64; 3],
}

impl Frame {
    /// `[x, y, height]` in metres of the middle of the Voxel.
    pub fn local(&self, v: [i32; 3]) -> [f64; 3] {
        self.local_at(v.map(|c| f64::from(c) + 0.5))
    }

    fn local_at(&self, p: [f64; 3]) -> [f64; 3] {
        let d: [f64; 3] = std::array::from_fn(|a| p[a] - self.origin[a]);
        [self.ex, self.ey, self.up].map(|e| (d[0] * e[0] + d[1] * e[1] + d[2] * e[2]) / VPM)
    }

    /// The Voxel-space point at `[x, y, height]` metres.
    pub fn global(&self, l: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|a| {
            self.origin[a] + (self.ex[a] * l[0] + self.ey[a] * l[1] + self.up[a] * l[2]) * VPM
        })
    }
}

pub type Source<'a> = Box<dyn Fn(BrickCoord) -> Brick + Sync + 'a>;
pub type Region = Box<dyn Fn([f64; 3]) -> bool>;

/// A cell held at a level, for the ends of a river.
#[derive(Clone, Copy, PartialEq)]
pub enum Hold {
    /// A spring: fills up to the level.
    Add,
    /// A mouth: takes away what is above the level.
    Drain,
    /// An endless body of water: both.
    Both,
}

#[derive(Default, Clone, Copy)]
pub struct Bytes {
    pub voxels: u64,
    pub bricks: u64,
}

impl Bytes {
    /// As changes: 2 bytes a Voxel and 8 a brick.
    pub fn delta(&self) -> u64 {
        self.voxels * 2 + self.bricks * 8
    }
}

#[derive(Default, Clone, Copy)]
pub struct Tick {
    pub sim: StepStats,
    pub write: Duration,
    pub load: Duration,
    pub bytes: Bytes,
    /// Farthest `x` (metres) at which a cell that changed holds water.
    pub front_x: f64,
    /// Lowest height (metres) at which a cell that changed holds water.
    pub low_h: f64,
}

pub struct World<'a> {
    pub grid: Box<dyn Water>,
    pub store: BrickStore,
    pub frame: Frame,
    source: Source<'a>,
    /// Bounds in local metres outside which no brick is loaded (walls).
    domain: [[f64; 3]; 2],
    order: [[i32; 3]; 8],
    map: HashMap<[i32; 3], u32>,
    /// The Voxels written as water, a brick by id.
    shown: Vec<Box<[u8; 512]>>,
    pub sink: Option<Region>,
    pub holds: Vec<(u32, usize, i32, Hold)>,
    pub drained: u64,
    pub added: u64,
    /// Water units the grid took at load, and the water Voxels the source had there.
    pub loaded_units: u64,
    pub loaded_voxels: u64,
}

struct Made {
    coord: [i32; 3],
    cells: Vec<CellIn>,
    voxels: u64,
}

fn open_to_water(v: Option<Material>) -> bool {
    v.is_none_or(|m| is_wet(m) || is_small_plant(m))
}

fn voxel(store: &BrickStore, v: [i32; 3]) -> Option<Material> {
    let c = VoxelCoord(v);
    store.brick(c.brick()).and_then(|b| b.get(c.local()))
}

fn make(store: &BrickStore, sim: [i32; 3]) -> Made {
    let mut voxels = 0;
    let cells = (0..512)
        .map(|i| {
            let c = cell_of(i);
            let (mut open, mut wet) = (0u8, 0u8);
            for k in 0..8 {
                let v: [i32; 3] =
                    std::array::from_fn(|a| (sim[a] * 8 + c[a]) * 2 + ((k >> a) & 1) as i32);
                let m = voxel(store, v);
                if open_to_water(m) {
                    open |= 1 << k;
                }
                if m.is_some_and(is_wet) {
                    wet |= 1 << k;
                }
            }
            voxels += u64::from(wet.count_ones());
            CellIn { open, wet }
        })
        .collect();
    Made {
        coord: sim,
        cells,
        voxels,
    }
}

impl<'a> World<'a> {
    pub fn new(
        grid: Box<dyn Water>,
        frame: Frame,
        domain: [[f64; 3]; 2],
        source: Source<'a>,
    ) -> World<'a> {
        World {
            grid,
            store: BrickStore::new(),
            order: height_order(frame.up),
            frame,
            source,
            domain,
            map: HashMap::new(),
            shown: Vec::new(),
            sink: None,
            holds: Vec::new(),
            drained: 0,
            added: 0,
            loaded_units: 0,
            loaded_voxels: 0,
        }
    }

    fn in_domain(&self, sim: [i32; 3]) -> bool {
        let centre = sim.map(|c| c * 16 + 8);
        let l = self.frame.local(centre);
        let half = 8.0 / VPM;
        (0..3).all(|a| l[a] + half > self.domain[0][a] && l[a] - half < self.domain[1][a])
    }

    /// Loads sim bricks: generates their Voxels into the store and makes the cells.
    pub fn load(&mut self, mut sims: Vec<[i32; 3]>) {
        sims.retain(|&s| !self.grid.holds(s) && self.in_domain(s));
        if sims.is_empty() {
            return;
        }
        let mut want = BTreeSet::new();
        for s in &sims {
            for k in 0..8 {
                let c = BrickCoord(std::array::from_fn(|a| s[a] * 2 + ((k >> a) & 1) as i32));
                if self.store.brick(c).is_none() {
                    want.insert(c);
                }
            }
        }
        let want: Vec<BrickCoord> = want.into_iter().collect();
        let source = &self.source;
        let made = machine::par_map(&want, 8, machine::threads(), |&c| source(c));
        for (c, b) in want.into_iter().zip(made) {
            self.store.insert(c, b);
        }
        let store = &self.store;
        let made = machine::par_map(&sims, 4, machine::threads(), |&s| make(store, s));
        let first = self.grid.brick_count() as u32;
        let mut insert = Vec::with_capacity(made.len());
        let mut wet = Vec::with_capacity(made.len());
        for m in made {
            self.loaded_voxels += m.voxels;
            wet.push((m.coord, m.cells.iter().map(|c| c.wet).collect::<Vec<u8>>()));
            insert.push((m.coord, m.cells));
        }
        self.grid.insert(insert);
        for (n, (coord, wet)) in wet.into_iter().enumerate() {
            let id = first + n as u32;
            self.map.insert(coord, id);
            let mut shown = Box::new([0u8; 512]);
            for i in 0..512 {
                shown[i] = wet[i] & self.grid.kept(id, i);
                self.loaded_units += self.grid.mass(id, i) as u64;
            }
            self.shown.push(shown);
        }
    }

    /// Loads every sim brick that a box of local metres touches.
    pub fn load_box(&mut self, low: [f64; 3], high: [f64; 3]) {
        let mut min = [i32::MAX; 3];
        let mut max = [i32::MIN; 3];
        for k in 0..8 {
            let p = self.frame.global(std::array::from_fn(|a| {
                if k >> a & 1 == 0 { low[a] } else { high[a] }
            }));
            for a in 0..3 {
                let s = (p[a].floor() as i32).div_euclid(16);
                min[a] = min[a].min(s);
                max[a] = max[a].max(s);
            }
        }
        let half = 8.0 / VPM;
        let mut sims = Vec::new();
        for z in min[2]..=max[2] {
            for y in min[1]..=max[1] {
                for x in min[0]..=max[0] {
                    let l = self.frame.local([x, y, z].map(|c| c * 16 + 8));
                    if (0..3).all(|a| l[a] + half > low[a] && l[a] - half < high[a]) {
                        sims.push([x, y, z]);
                    }
                }
            }
        }
        self.load(sims);
    }

    fn cell(&self, id: u32, i: usize) -> [i32; 3] {
        let s = self.grid.coord(id);
        let c = cell_of(i);
        std::array::from_fn(|a| s[a] * 8 + c[a])
    }

    /// The middle of a cell in local metres.
    pub fn cell_local(&self, id: u32, i: usize) -> [f64; 3] {
        let c = self.cell(id, i);
        self.frame.local_at(c.map(|c| f64::from(c * 2 + 1)))
    }

    /// The water units of the cells whose middle passes the test.
    pub fn units_where(&self, test: impl Fn([f64; 3]) -> bool) -> u64 {
        let mut sum = 0;
        for &id in self.grid.sorted() {
            for i in 0..512 {
                let m = self.grid.mass(id, i);
                if m > 0 && test(self.cell_local(id, i)) {
                    sum += m as u64;
                }
            }
        }
        sum
    }

    /// The cells that hold water and pass the test.
    pub fn cells_where(&self, test: impl Fn([f64; 3]) -> bool) -> Vec<(u32, usize, i32)> {
        let mut out = Vec::new();
        for &id in self.grid.sorted() {
            for i in 0..512 {
                let m = self.grid.mass(id, i);
                if m > 0 && test(self.cell_local(id, i)) {
                    out.push((id, i, m));
                }
            }
        }
        out
    }

    /// Changes Voxels of loaded bricks (an Edit) and wakes the cells round the change.
    pub fn edit(&mut self, f: &dyn Fn([f64; 3], Option<Material>) -> Option<Material>) {
        let mut changed = Vec::new();
        for id in self.grid.sorted().to_vec() {
            for i in 0..512 {
                let cell = self.cell(id, i);
                let (mut open, mut wet, mut touched) = (0u8, 0u8, false);
                for k in 0..8 {
                    let v: [i32; 3] = std::array::from_fn(|a| cell[a] * 2 + ((k >> a) & 1) as i32);
                    let old = voxel(&self.store, v);
                    let new = f(self.frame.local(v), old);
                    if new != old {
                        touched = true;
                        let at = VoxelCoord(v);
                        self.store
                            .change_brick(at.brick(), |b| b.set(at.local(), new));
                    }
                    if open_to_water(new) {
                        open |= 1 << k;
                    }
                    if new.is_some_and(is_wet) {
                        wet |= 1 << k;
                    }
                }
                if touched {
                    self.shown[id as usize][i] = wet;
                    changed.push((id, i, open));
                }
            }
        }
        self.grid.set_open(&changed);
        let mut moved = Vec::new();
        // Water a cell can no longer hold fills the free room in the cells above it, one after
        // the other. (Putting it all in one cell would read as metres of pressure.)
        let main = (0..3)
            .max_by(|&a, &b| self.frame.up[a].abs().total_cmp(&self.frame.up[b].abs()))
            .unwrap_or(2);
        let step = if self.frame.up[main] > 0.0 { 1 } else { -1 };
        for &(id, i, _) in &changed {
            let m = self.grid.mass(id, i);
            if m == 0 {
                continue;
            }
            // A write-back is due for the cell either way.
            self.grid.set_mass(id, i, m);
            let mut left = m - self.grid.capacity(id, i);
            if left <= 0 {
                continue;
            }
            let (mut at, mut last) = (self.cell(id, i), None);
            for _ in 0..64 {
                at[main] += step;
                let brick = at.map(|c| c.div_euclid(8));
                let Some(&o) = self.map.get(&brick) else {
                    break;
                };
                let c = at.map(|c| c.rem_euclid(8) as usize);
                let j = c[0] | c[1] << 3 | c[2] << 6;
                if self.grid.capacity(o, j) == 0 {
                    continue;
                }
                last = Some((o, j));
                let had = self.grid.mass(o, j);
                let take = left.min(self.grid.capacity(o, j) - had);
                if take > 0 {
                    self.grid.set_mass(o, j, had + take);
                    left -= take;
                    moved.push((o, j));
                }
                if left == 0 {
                    break;
                }
            }
            // With no room at all above, the rest goes in the last open cell, or stays.
            if let Some((o, j)) = last.filter(|_| left > 0) {
                self.grid.set_mass(o, j, self.grid.mass(o, j) + left);
                moved.push((o, j));
                left = 0;
            }
            let kept_back = self.grid.capacity(id, i).min(m);
            self.grid.set_mass(id, i, kept_back + left);
        }
        self.grid.touch(&moved);
    }

    /// Springs, sinks and the write-back of changed cells to the brick store.
    fn write_back(&mut self, tick: &mut Tick) {
        let started = Instant::now();
        let mut external = Vec::new();
        for &(id, i, level, hold) in &self.holds {
            let m = self.grid.mass(id, i);
            let want = match hold {
                Hold::Add => m.max(level),
                Hold::Drain => m.min(level),
                Hold::Both => level,
            };
            if want != m {
                self.added += (want - m).max(0) as u64;
                self.drained += (m - want).max(0) as u64;
                self.grid.set_mass(id, i, want);
                external.push((id, i));
            }
        }
        let mut writes: Vec<(BrickCoord, [u8; 3], Option<Material>)> = Vec::new();
        for (id, words) in self.grid.take_unwritten() {
            for (w, mut bits) in words.into_iter().enumerate() {
                while bits != 0 {
                    let i = w * 64 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let local = self.cell_local(id, i);
                    let mut m = self.grid.mass(id, i);
                    if m > 0 && self.sink.as_ref().is_some_and(|s| s(local)) {
                        self.drained += m as u64;
                        self.grid.set_mass(id, i, 0);
                        m = 0;
                        external.push((id, i));
                    }
                    // Arrived water is water that shows: half a Voxel or more.
                    if m >= 500 {
                        tick.front_x = tick.front_x.max(local[0]);
                        tick.low_h = tick.low_h.min(local[2]);
                    }
                    let kept = self.grid.kept(id, i);
                    let mut count = (m + 500) / 1000;
                    let mut want = 0u8;
                    for &o in &self.order {
                        let k = spatial(o);
                        if count > 0 && kept >> k & 1 != 0 {
                            want |= 1 << k;
                            count -= 1;
                        }
                    }
                    let mut diff = self.shown[id as usize][i] ^ want;
                    if diff == 0 {
                        continue;
                    }
                    self.shown[id as usize][i] = want;
                    let cell = self.cell(id, i);
                    while diff != 0 {
                        let k = diff.trailing_zeros() as usize;
                        diff &= diff - 1;
                        let v: [i32; 3] =
                            std::array::from_fn(|a| cell[a] * 2 + ((k >> a) & 1) as i32);
                        let at = VoxelCoord(v);
                        let new = (want >> k & 1 != 0).then_some(WATER);
                        writes.push((at.brick(), at.local(), new));
                    }
                }
            }
        }
        writes.sort_by_key(|w| w.0);
        for group in writes.chunk_by(|a, b| a.0 == b.0) {
            let changed = self.store.change_brick(group[0].0, |brick| {
                let mut changed = 0;
                for &(_, local, new) in group {
                    if brick.get(local) != new {
                        brick.set(local, new);
                        changed += 1;
                    }
                }
                changed
            });
            let changed = changed.expect("the brick is held");
            if changed > 0 {
                tick.bytes.voxels += changed;
                tick.bytes.bricks += 1;
            }
        }
        self.grid.touch(&external);
        tick.write += started.elapsed();
    }

    /// One 20 Hz tick.
    pub fn tick(&mut self) -> Tick {
        let mut t = Tick {
            front_x: f64::MIN,
            low_h: f64::MAX,
            ..Tick::default()
        };
        t.sim = self.grid.tick();
        self.write_back(&mut t);
        let started = Instant::now();
        let missing = self.grid.missing_neighbours();
        self.load(missing);
        t.load = started.elapsed();
        t
    }

    /// Water units not accounted for (0 if none was lost or made).
    pub fn error(&self) -> i64 {
        (self.loaded_units + self.added) as i64 - (self.grid.volume() + self.drained) as i64
    }

    /// Water Voxels at load that no cell holds: they stay where they are.
    pub fn unheld(&self) -> u64 {
        self.loaded_voxels - self.loaded_units / 1000
    }

    /// Calls `f` with the local position of every water Voxel in the store.
    pub fn each_water(&self, f: &mut dyn FnMut([f64; 3])) {
        for &id in self.grid.sorted() {
            for i in 0..512 {
                let cell = self.cell(id, i);
                for k in 0..8 {
                    let v: [i32; 3] = std::array::from_fn(|a| cell[a] * 2 + ((k >> a) & 1) as i32);
                    if voxel(&self.store, v) == Some(WATER) {
                        f(self.frame.local(v));
                    }
                }
            }
        }
    }

    pub fn hash(&self) -> (u64, u64) {
        (self.grid.hash(), self.store.content_hash())
    }
}
