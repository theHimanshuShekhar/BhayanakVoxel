//! What the world asks of a flow method, so that the old automaton and the new method run the
//! same scenes.

use std::time::Duration;

/// A 10 cm cell as the world sees it: masks of its 2×2×2 Voxels, bit `x | y << 1 | z << 2`.
#[derive(Clone, Copy)]
pub struct CellIn {
    /// The Voxels water could be in.
    pub open: u8,
    /// The Voxels the store holds as water.
    pub wet: u8,
}

#[derive(Default, Clone, Copy)]
pub struct StepStats {
    /// Awake cells that held water, at the sub-step with most.
    pub active: u64,
    pub active_bricks: u64,
    pub total: Duration,
    /// The part of `total` that one thread does (not counted by the threads).
    pub serial: Duration,
}

/// Bricks are 8³ cells. A brick's id is its place in the order of insertion.
pub trait Water {
    fn insert(&mut self, new: Vec<([i32; 3], Vec<CellIn>)>);
    fn holds(&self, coord: [i32; 3]) -> bool;
    fn brick_count(&self) -> usize;
    /// Ids in coordinate order.
    fn sorted(&self) -> &[u32];
    fn coord(&self, id: u32) -> [i32; 3];
    /// The Voxels the cell holds water in.
    fn kept(&self, id: u32, i: usize) -> u8;
    fn capacity(&self, id: u32, i: usize) -> i32;
    /// Water units in the cell: 1,000 a Voxel.
    fn mass(&self, id: u32, i: usize) -> i32;
    fn set_mass(&mut self, id: u32, i: usize, m: i32);
    /// Cells whose open Voxels changed.
    fn set_open(&mut self, cells: &[(u32, usize, u8)]);
    /// Wakes cells and their neighbours.
    fn touch(&mut self, cells: &[(u32, usize)]);
    fn wake_all(&mut self);
    /// One 20 Hz tick.
    fn tick(&mut self) -> StepStats;
    /// Cells whose water changed since the last call.
    fn take_unwritten(&mut self) -> Vec<(u32, [u64; 8])>;
    fn missing_neighbours(&self) -> Vec<[i32; 3]>;
    fn asleep(&self) -> bool;
    fn hash(&self) -> u64;
    fn bytes_per_brick(&self) -> usize;
    /// A river's set flow, in metres a second along a unit vector in grid axes.
    fn set_flow(&mut self, _speed: f64, _dir: [f64; 3]) {}
    fn rebuild_faces(&mut self) {}
    fn volume(&self) -> u64 {
        self.sorted()
            .iter()
            .map(|&id| (0..512).map(|i| self.mass(id, i) as u64).sum::<u64>())
            .sum()
    }

    /// Water held above what cells can hold: it does not show as Voxels.
    /// Cells visited by the flux, mass and speed passes, heads and outflow sums worked out,
    /// since the grid was made.
    fn work(&self) -> [u64; 5] {
        [0; 5]
    }
    fn hidden(&self) -> u64 {
        self.sorted()
            .iter()
            .map(|&id| {
                (0..512)
                    .map(|i| (self.mass(id, i) - self.capacity(id, i)).max(0) as u64)
                    .sum::<u64>()
            })
            .sum()
    }
}

/// The cell of index `i` within a brick.
pub fn cell_of(i: usize) -> [i32; 3] {
    [(i & 7) as i32, (i >> 3 & 7) as i32, (i >> 6 & 7) as i32]
}

/// The Voxels of a 2×2×2 cell as offsets, lowest first along `up` (the order water fills them).
pub fn height_order(up: [f64; 3]) -> [[i32; 3]; 8] {
    let mut order: [[i32; 3]; 8] =
        std::array::from_fn(|i| [(i & 1) as i32, (i >> 1 & 1) as i32, (i >> 2 & 1) as i32]);
    let h = |o: &[i32; 3]| (0..3).map(|a| (f64::from(o[a]) + 0.5) * up[a]).sum::<f64>();
    order.sort_by(|a, b| h(a).total_cmp(&h(b)).then(a.cmp(b)));
    order
}

/// The bit of a Voxel offset in a cell's masks.
pub fn spatial(o: [i32; 3]) -> usize {
    (o[0] | o[1] << 1 | o[2] << 2) as usize
}
