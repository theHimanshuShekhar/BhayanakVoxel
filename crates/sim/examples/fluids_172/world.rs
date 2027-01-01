//! The real brick store under the automaton: cells are made from it, and changes written back.

use crate::ca::{CellInit, Cfg, FULL, Grid, StepStats, cell_of, first_open};
use brick_store::{
    Brick, BrickCoord, BrickStore, Material, VOXELS_PER_METRE as VPM, is_small_plant, is_wet,
};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

pub const WATER: Material = brick_store::WATER_MATERIAL;
/// Sand that moves. Generated sand stays static ground, so it has its own id here.
pub const LOOSE: Material = Material(999);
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
        let d: [f64; 3] = std::array::from_fn(|a| f64::from(v[a]) + 0.5 - self.origin[a]);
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
pub type Region = Box<dyn Fn([f64; 3]) -> bool + Sync>;

#[derive(Default, Clone, Copy)]
pub struct Bytes {
    pub voxels: u64,
    pub bricks: u64,
    /// The changed bricks sent or saved whole (`Brick::encode`).
    pub snapshot: u64,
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
    pub grid: Grid,
    pub store: BrickStore,
    pub frame: Frame,
    source: Source<'a>,
    /// Bounds in local metres outside which no brick is loaded (walls).
    domain: [[f64; 3]; 2],
    /// Voxel offsets of a cell in height order.
    offsets: Vec<[i32; 3]>,
    pub sink: Option<Region>,
    pub spring: Vec<(u32, usize)>,
    pub drained: u64,
    pub added: u64,
    /// Water units the grid took at load and the water Voxels the source had there.
    pub loaded_units: u64,
    pub loaded_voxels: u64,
    pub loaded_sand_voxels: u64,
    pub loaded_sand_cells: u64,
    pub count_bytes: bool,
    pub diverged: BTreeSet<BrickCoord>,
    /// Sim steps in each 20 Hz tick.
    pub substeps: u32,
}

struct Made {
    coord: [i32; 3],
    cells: Vec<CellInit>,
    units: u64,
    water_voxels: u64,
    sand_voxels: u64,
    sand_cells: u64,
}

impl<'a> World<'a> {
    pub fn new(cfg: Cfg, frame: Frame, domain: [[f64; 3]; 2], source: Source<'a>) -> World<'a> {
        let n = cfg.n;
        let mut offsets: Vec<[i32; 3]> = (0..n * n * n)
            .map(|i| [i % n, i / n % n, i / (n * n)])
            .collect();
        let h = |o: &[i32; 3]| {
            (0..3)
                .map(|a| (f64::from(o[a]) + 0.5) * cfg.up[a])
                .sum::<f64>()
        };
        offsets.sort_by(|a, b| h(a).total_cmp(&h(b)).then(a.cmp(b)));
        World {
            grid: Grid::new(cfg),
            store: BrickStore::new(),
            frame,
            source,
            domain,
            offsets,
            sink: None,
            spring: Vec::new(),
            drained: 0,
            added: 0,
            loaded_units: 0,
            loaded_voxels: 0,
            loaded_sand_voxels: 0,
            loaded_sand_cells: 0,
            count_bytes: false,
            diverged: BTreeSet::new(),
            substeps: 1,
        }
    }

    fn voxel(&self, v: [i32; 3]) -> Option<Material> {
        let c = brick_store::VoxelCoord(v);
        self.store.brick(c.brick()).and_then(|b| b.get(c.local()))
    }

    fn in_domain(&self, sim: [i32; 3]) -> bool {
        let size = 8 * self.grid.cfg.n;
        let centre = sim.map(|c| c * size + size / 2);
        let l = self.frame.local(centre);
        let half = f64::from(size) / 2.0 / VPM;
        (0..3).all(|a| l[a] + half > self.domain[0][a] && l[a] - half < self.domain[1][a])
    }

    fn cell_voxels(&self, cell: [i32; 3]) -> impl Iterator<Item = [i32; 3]> + '_ {
        let n = self.grid.cfg.n;
        self.offsets
            .iter()
            .map(move |o| std::array::from_fn(|a| cell[a] * n + o[a]))
    }

    fn make(&self, sim: [i32; 3]) -> Made {
        let n = self.grid.cfg.n;
        let half = (n * n * n) as u32;
        let mut m = Made {
            coord: sim,
            cells: Vec::with_capacity(512),
            units: 0,
            water_voxels: 0,
            sand_voxels: 0,
            sand_cells: 0,
        };
        for i in 0..512 {
            let c = cell_of(i);
            let cell: [i32; 3] = std::array::from_fn(|a| sim[a] * 8 + c[a]);
            let (mut open, mut water, mut sand, mut wet) = (0u64, 0u32, 0u32, 0u64);
            for (k, v) in self.cell_voxels(cell).enumerate() {
                match self.voxel(v) {
                    None => open |= 1 << k,
                    Some(x) if x == LOOSE => {
                        open |= 1 << k;
                        wet |= 1 << k;
                        sand += 1;
                    }
                    Some(x) if is_wet(x) => {
                        open |= 1 << k;
                        wet |= 1 << k;
                        water += 1;
                    }
                    Some(x) if is_small_plant(x) => open |= 1 << k,
                    Some(_) => {}
                }
            }
            let is_sand = sand > 0 && sand * 2 >= half;
            let passable = open.count_ones() * 2 >= half;
            m.water_voxels += u64::from(water);
            m.sand_voxels += u64::from(sand);
            if is_sand && passable {
                m.sand_cells += 1;
            } else if passable {
                m.units += u64::from(water * FULL);
            }
            m.cells.push(CellInit {
                open,
                water: water * FULL,
                sand: is_sand,
                wet,
                loose: sand > 0,
            });
        }
        m
    }

    /// Loads sim bricks: generates their Voxels into the store and makes the cells.
    pub fn load(&mut self, mut sims: Vec<[i32; 3]>) {
        sims.retain(|&s| !self.grid.map.contains_key(&s) && self.in_domain(s));
        if sims.is_empty() {
            return;
        }
        let n = self.grid.cfg.n;
        let mut want = BTreeSet::new();
        for s in &sims {
            for z in 0..n {
                for y in 0..n {
                    for x in 0..n {
                        let c = BrickCoord([s[0] * n + x, s[1] * n + y, s[2] * n + z]);
                        if self.store.brick(c).is_none() {
                            want.insert(c);
                        }
                    }
                }
            }
        }
        let want: Vec<BrickCoord> = want.into_iter().collect();
        let source = &self.source;
        let made = machine::par_map(&want, 8, machine::threads(), |&c| source(c));
        for (c, b) in want.into_iter().zip(made) {
            self.store.insert(c, b);
        }
        let cells = machine::par_map(&sims, 4, machine::threads(), |&s| self.make(s));
        let mut insert = Vec::with_capacity(cells.len());
        for m in cells {
            self.loaded_units += m.units;
            self.loaded_voxels += m.water_voxels;
            self.loaded_sand_voxels += m.sand_voxels;
            self.loaded_sand_cells += m.sand_cells;
            insert.push((m.coord, m.cells));
        }
        self.grid.insert(insert);
    }

    /// Loads every sim brick that a box of local metres touches.
    pub fn load_box(&mut self, low: [f64; 3], high: [f64; 3]) {
        let size = 8 * self.grid.cfg.n;
        let mut min = [i32::MAX; 3];
        let mut max = [i32::MIN; 3];
        for k in 0..8 {
            let p = self.frame.global(std::array::from_fn(|a| {
                if k >> a & 1 == 0 { low[a] } else { high[a] }
            }));
            for a in 0..3 {
                let s = (p[a].floor() as i32).div_euclid(size);
                min[a] = min[a].min(s);
                max[a] = max[a].max(s);
            }
        }
        let half = f64::from(size) / 2.0 / VPM;
        let mut sims = Vec::new();
        for z in min[2]..=max[2] {
            for y in min[1]..=max[1] {
                for x in min[0]..=max[0] {
                    let l = self.frame.local([x, y, z].map(|c| c * size + size / 2));
                    if (0..3).all(|a| l[a] + half > low[a] && l[a] - half < high[a]) {
                        sims.push([x, y, z]);
                    }
                }
            }
        }
        self.load(sims);
    }

    /// Changes Voxels of loaded bricks (an Edit) and wakes the cells round the change.
    pub fn edit(&mut self, f: &dyn Fn([f64; 3], Option<Material>) -> Option<Material>) {
        let n = self.grid.cfg.n;
        let mut woken = Vec::new();
        for id in self.grid.sorted().to_vec() {
            let sim = self.grid.bricks[id as usize].coord;
            for i in 0..512 {
                let c = cell_of(i);
                let cell: [i32; 3] = std::array::from_fn(|a| sim[a] * 8 + c[a]);
                let mut changed = false;
                let voxels: Vec<[i32; 3]> = self.cell_voxels(cell).collect();
                for &v in &voxels {
                    let old = self.voxel(v);
                    let new = f(self.frame.local(v), old);
                    if new != old {
                        changed = true;
                        let at = brick_store::VoxelCoord(v);
                        self.store
                            .change_brick(at.brick(), |b| b.set(at.local(), new));
                    }
                }
                if !changed {
                    continue;
                }
                let mut open = 0u64;
                for (k, &v) in voxels.iter().enumerate() {
                    let x = self.voxel(v);
                    if x.is_none_or(|x| x == LOOSE || is_wet(x) || is_small_plant(x)) {
                        open |= 1 << k;
                    }
                }
                let b = &mut self.grid.bricks[id as usize];
                b.open[i] = open;
                b.shown[i] &= open;
                let count = open.count_ones();
                b.cap[i] = if count * 2 >= (n * n * n) as u32 {
                    (count * FULL) as u16
                } else {
                    0
                };
                woken.push((id, i));
            }
        }
        self.grid.touch(&woken);
    }

    fn cell_local(&self, id: u32, i: usize) -> [f64; 3] {
        let n = self.grid.cfg.n;
        let s = self.grid.bricks[id as usize].coord;
        let c = cell_of(i);
        self.frame
            .local(std::array::from_fn(|a| (s[a] * 8 + c[a]) * n + n / 2))
    }

    /// Springs, sinks and the write-back of changed cells to the brick store.
    fn write_back(&mut self, tick: &mut Tick) {
        let started = Instant::now();
        let n = self.grid.cfg.n;
        let mut external = Vec::new();
        for &(id, i) in &self.spring {
            let b = &mut self.grid.bricks[id as usize];
            let cap = u32::from(b.cap[i]);
            let have = b.water(i);
            if have < cap {
                self.added += u64::from(cap - have);
                b.fill[i].store(cap as u16, std::sync::atomic::Ordering::Relaxed);
                b.unwritten[i / 64] |= 1 << (i % 64);
                external.push((id, i));
            }
        }
        let mut touched: BTreeSet<BrickCoord> = BTreeSet::new();
        tick.front_x = f64::MIN;
        tick.low_h = f64::MAX;
        for id in self.grid.sorted().to_vec() {
            if self.grid.bricks[id as usize].unwritten == [0; 8] {
                continue;
            }
            let words = std::mem::take(&mut self.grid.bricks[id as usize].unwritten);
            // Voxels to change, by store brick.
            let mut writes: Vec<(BrickCoord, [u8; 3], Option<Material>)> = Vec::new();
            for (w, mut bits) in words.into_iter().enumerate() {
                while bits != 0 {
                    let i = w * 64 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let local = self.cell_local(id, i);
                    let b = &mut self.grid.bricks[id as usize];
                    let mut water = b.water(i);
                    if water > 0 && self.sink.as_ref().is_some_and(|s| s(local)) {
                        self.drained += u64::from(water);
                        b.fill[i].store(0, std::sync::atomic::Ordering::Relaxed);
                        water = 0;
                        external.push((id, i));
                    }
                    if water > 0 {
                        tick.front_x = tick.front_x.max(local[0]);
                        tick.low_h = tick.low_h.min(local[2]);
                    }
                    let (want, material) = if b.is_sand(i) {
                        (b.open[i], LOOSE)
                    } else {
                        (first_open(b.open[i], (water + FULL / 2) / FULL), WATER)
                    };
                    // Voxels whose state differs. Where sand came or went, every one is looked at.
                    let was_sand = b.shown_sand[i / 64] >> (i % 64) & 1 != 0;
                    let is_sand = b.is_sand(i);
                    let mut diff = if was_sand || is_sand {
                        b.shown[i] | want
                    } else {
                        b.shown[i] ^ want
                    };
                    b.shown_sand[i / 64] &= !(1 << (i % 64));
                    b.shown_sand[i / 64] |= u64::from(is_sand) << (i % 64);
                    let cell = cell_of(i);
                    let s = b.coord;
                    b.shown[i] = want;
                    while diff != 0 {
                        let k = diff.trailing_zeros() as usize;
                        diff &= diff - 1;
                        let v: [i32; 3] =
                            std::array::from_fn(|a| (s[a] * 8 + cell[a]) * n + self.offsets[k][a]);
                        let at = brick_store::VoxelCoord(v);
                        let new = (want >> k & 1 != 0).then_some(material);
                        writes.push((at.brick(), at.local(), new));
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
                    touched.insert(group[0].0);
                }
            }
        }
        tick.bytes.bricks += touched.len() as u64;
        if self.count_bytes {
            for c in &touched {
                tick.bytes.snapshot += self.store.brick(*c).expect("held").encode().len() as u64;
            }
            self.diverged.extend(touched);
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
        for _ in 0..self.substeps {
            let s = self.grid.step();
            t.sim.active = t.sim.active.max(s.active);
            t.sim.active_bricks = t.sim.active_bricks.max(s.active_bricks);
            t.sim.changed += s.changed;
            t.sim.total += s.total;
            t.sim.serial += s.serial;
            t.sim.merge += s.merge;
            t.sim.deferred += s.deferred;
            let mut one = Tick::default();
            self.write_back(&mut one);
            t.write += one.write;
            t.front_x = t.front_x.max(one.front_x);
            t.low_h = t.low_h.min(one.low_h);
            t.bytes.voxels += one.bytes.voxels;
            t.bytes.bricks += one.bytes.bricks;
            t.bytes.snapshot += one.bytes.snapshot;
            let started = Instant::now();
            let missing = self.grid.missing_neighbours();
            self.load(missing);
            t.load += started.elapsed();
        }
        t
    }

    /// The centre of every cell that holds loose sand.
    pub fn sand_cells(&self) -> Vec<[f64; 3]> {
        let mut out = Vec::new();
        for &id in self.grid.sorted() {
            for i in 0..512 {
                if self.grid.bricks[id as usize].is_sand(i) {
                    out.push(self.cell_local(id, i));
                }
            }
        }
        out
    }

    pub fn asleep(&self) -> bool {
        self.grid.is_asleep()
    }

    /// Water units not accounted for, and that as a share of what there was.
    pub fn error(&self) -> (i64, f64) {
        let (water, _) = self.grid.volume();
        let had = self.loaded_units + self.added;
        let diff = had as i64 - (water + self.drained) as i64;
        (diff, diff as f64 / had.max(1) as f64)
    }

    /// Water or loose sand Voxels in the store.
    pub fn store_voxels(&self, material: Material) -> u64 {
        let mut n = 0;
        for &id in self.grid.sorted() {
            let s = self.grid.bricks[id as usize].coord;
            for i in 0..512 {
                let c = cell_of(i);
                let cell: [i32; 3] = std::array::from_fn(|a| s[a] * 8 + c[a]);
                n += self
                    .cell_voxels(cell)
                    .filter(|&v| self.voxel(v) == Some(material))
                    .count() as u64;
            }
        }
        n
    }

    /// Calls `f` with the local position of every Voxel of the material in the store.
    pub fn each_voxel(&self, material: Material, f: &mut dyn FnMut([f64; 3])) {
        for &id in self.grid.sorted() {
            let s = self.grid.bricks[id as usize].coord;
            for i in 0..512 {
                let c = cell_of(i);
                let cell: [i32; 3] = std::array::from_fn(|a| s[a] * 8 + c[a]);
                for v in self.cell_voxels(cell) {
                    if self.voxel(v) == Some(material) {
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
