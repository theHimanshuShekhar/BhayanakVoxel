//! Trial #561, not for main: where today's brick time goes, stage by stage.

use std::time::Instant;

use super::*;

/// Nanoseconds spent in each stage of making bricks, summed over whoever made them.
#[derive(Clone, Copy, Debug, Default)]
pub struct Split {
    /// `solid_below`, `air_below` and the loader's other questions of a brick.
    pub proofs: u64,
    /// The ground of a brick: its shortcuts, Voxels, exposed Voxels and caves.
    pub terrain: u64,
    /// The trees, giants included.
    pub trees: u64,
    /// Crystals, the smaller Plants and the water entries.
    pub rest: u64,
}

impl Split {
    pub fn add(&mut self, other: Split) {
        self.proofs += other.proofs;
        self.terrain += other.terrain;
        self.trees += other.trees;
        self.rest += other.rest;
    }
}

/// Adds the time of `f` to `into`.
pub fn timed<R>(into: &mut u64, f: impl FnOnce() -> R) -> R {
    let started = Instant::now();
    let result = f();
    *into += started.elapsed().as_nanos() as u64;
    result
}

impl Planet {
    /// [`Planet::generate`] with each stage timed into `split`: the same brick.
    pub fn brick_split(&self, level: usize, coord: BrickCoord, split: &mut Split) -> Brick {
        let mut brick = timed(&mut split.terrain, || self.terrain(level, coord));
        let open = |brick: &Brick| brick.is_air() || !brick.is_uniform();
        timed(&mut split.rest, || {
            if level <= CRYSTAL_MAX_LEVEL && open(&brick) {
                self.plant_crystals(level, coord, &mut brick);
            }
        });
        timed(&mut split.trees, || {
            if level <= PLANT_MAX_LEVEL && open(&brick) {
                self.plant_layer(trees::Layer::Giants, level, coord, &mut brick);
                self.plant_trees(level, coord, &mut brick);
            }
        });
        timed(&mut split.rest, || {
            if level <= MIDDLE_MAX_LEVEL && open(&brick) {
                self.plant_layer(trees::Layer::Middle, level, coord, &mut brick);
            }
            if level <= COVER_MAX_LEVEL && open(&brick) {
                self.plant_layer(trees::Layer::Undergrowth, level, coord, &mut brick);
            }
            self.grow_curtains(level, coord, &mut brick);
            self.grow_mangroves(level, coord, &mut brick);
            self.grow_blades(level, coord, &mut brick);
            self.grow_seagrass(level, coord, &mut brick);
            self.grow_kelp(level, coord, &mut brick);
        });
        brick
    }
}

impl Planet {
    /// The terrain of a brick alone, with no Plants: what [`Planet::brick_from_tiles`] stands for.
    pub fn terrain_only(&self, level: usize, coord: BrickCoord) -> Brick {
        self.terrain(level, coord)
    }
}
