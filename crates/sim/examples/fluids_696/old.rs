//! The earlier 10 cm cellular automaton (#172, `fluids_172/ca.rs`, unchanged) behind the same
//! face, for the side-by-side table.

use crate::ca;
use crate::method::{CellIn, StepStats, Water, height_order, spatial};
use std::sync::atomic::Ordering::Relaxed;

pub struct Old {
    grid: ca::Grid,
    /// The bit in a spatial mask of the `k`th Voxel in height order.
    order: [usize; 8],
}

impl Old {
    pub fn new(up: [f64; 3], threads: usize) -> Old {
        Old {
            grid: ca::Grid::new(ca::Cfg {
                n: 2,
                up,
                all26: true,
                reach: 1,
                merge: true,
                threads,
            }),
            order: height_order(up).map(spatial),
        }
    }

    fn to_height(&self, mask: u8) -> u64 {
        (0..8).fold(0, |m, k| m | u64::from(mask >> self.order[k] & 1) << k)
    }

    fn to_space(&self, mask: u64) -> u8 {
        (0..8).fold(0, |m, k| m | ((mask >> k & 1) as u8) << self.order[k])
    }
}

impl Water for Old {
    fn insert(&mut self, new: Vec<([i32; 3], Vec<CellIn>)>) {
        let new = new
            .into_iter()
            .map(|(coord, cells)| {
                let cells = cells
                    .iter()
                    .map(|c| ca::CellInit {
                        open: self.to_height(c.open),
                        water: (c.wet & c.open).count_ones() * ca::FULL,
                        sand: false,
                        wet: 0,
                        loose: false,
                    })
                    .collect();
                (coord, cells)
            })
            .collect();
        self.grid.insert(new);
    }

    fn holds(&self, coord: [i32; 3]) -> bool {
        self.grid.map.contains_key(&coord)
    }

    fn brick_count(&self) -> usize {
        self.grid.bricks.len()
    }

    fn sorted(&self) -> &[u32] {
        self.grid.sorted()
    }

    fn coord(&self, id: u32) -> [i32; 3] {
        self.grid.bricks[id as usize].coord
    }

    fn kept(&self, id: u32, i: usize) -> u8 {
        let b = &self.grid.bricks[id as usize];
        if b.cap[i] == 0 {
            0
        } else {
            self.to_space(b.open[i])
        }
    }

    fn capacity(&self, id: u32, i: usize) -> i32 {
        i32::from(self.grid.bricks[id as usize].cap[i])
    }

    fn mass(&self, id: u32, i: usize) -> i32 {
        self.grid.bricks[id as usize].water(i) as i32
    }

    fn set_mass(&mut self, id: u32, i: usize, m: i32) {
        let b = &mut self.grid.bricks[id as usize];
        b.fill[i].store(m as u16, Relaxed);
        b.unwritten[i / 64] |= 1 << (i % 64);
    }

    fn set_open(&mut self, cells: &[(u32, usize, u8)]) {
        for &(id, i, open) in cells {
            let open = self.to_height(open);
            let b = &mut self.grid.bricks[id as usize];
            b.open[i] = open;
            let count = open.count_ones();
            b.cap[i] = if count >= 4 {
                (count * ca::FULL) as u16
            } else {
                0
            };
        }
        let woken: Vec<(u32, usize)> = cells.iter().map(|c| (c.0, c.1)).collect();
        self.grid.touch(&woken);
    }

    fn touch(&mut self, cells: &[(u32, usize)]) {
        self.grid.touch(cells);
    }

    fn wake_all(&mut self) {
        self.grid.wake_all();
    }

    fn tick(&mut self) -> StepStats {
        let s = self.grid.step();
        StepStats {
            active: s.active,
            active_bricks: s.active_bricks,
            total: s.total,
            serial: s.serial,
        }
    }

    fn take_unwritten(&mut self) -> Vec<(u32, [u64; 8])> {
        let mut out = Vec::new();
        for id in self.grid.sorted().to_vec() {
            let words = std::mem::take(&mut self.grid.bricks[id as usize].unwritten);
            if words != [0; 8] {
                out.push((id, words));
            }
        }
        out
    }

    fn missing_neighbours(&self) -> Vec<[i32; 3]> {
        self.grid.missing_neighbours()
    }

    fn asleep(&self) -> bool {
        self.grid.is_asleep()
    }

    fn hash(&self) -> u64 {
        self.grid.hash()
    }

    fn bytes_per_brick(&self) -> usize {
        self.grid.bytes_per_brick().0
    }
}
