//! The world map as the tour's searches read it (#288): directions on the sphere, heights in metres,
//! walking a distance along a bearing, and a **survey**, a lattice of nodes 2 km apart that is
//! scanned in a fixed order for the places a shot is about.
//!
//! Everything here depends on the map alone, never on the threads: the work is cut into pieces of
//! [`PIECE`] nodes, whatever the number of threads, each piece reads the map and nothing else, and
//! the pieces' answers are folded in piece order, with the lowest node index winning a tie. The
//! tests run each search at 1, 4 and all threads and hold the answers to be equal.

use brick_store::VOXELS_PER_METRE;
use planet_gen::planet::Planet;
use planet_gen::world_map::{Family, WorldMap};

pub type V3 = [f64; 3];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn mul(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn norm(a: V3) -> V3 {
    mul(a, 1.0 / dot(a, a).sqrt())
}

/// East and north at a unit direction (the pole axis is y).
pub fn frame(d: V3) -> (V3, V3) {
    let reference = if d[1].abs() > 0.99 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let east = norm(cross(reference, d));
    (east, cross(d, east))
}

/// Latitude and longitude of a direction, in degrees.
pub fn lat_lon(d: V3) -> (f64, f64) {
    (d[1].asin().to_degrees(), d[2].atan2(d[0]).to_degrees())
}

/// The peak, in metres, of the relief the shots' thresholds were written for: the landform
/// prototype's (#246), and the terrain spec's ("PEAK 8 km").
const REFERENCE_PEAK_M: f64 = 8_000.0;

/// Nodes of the survey in a piece of work.
pub const PIECE: usize = 256;

/// Texels between two nodes of the survey: 8, about 616 m on the 100 km home Planet.
const STRIDE: u32 = 8;

/// A cell of the survey's grid, in km.
const CELL_KM: f64 = 6.0;

/// The Planet (its world map, and its ground, which has the detail that the map leaves out) and the
/// number of threads to read it on.
pub struct World<'a> {
    pub planet: &'a Planet,
    pub map: &'a WorldMap,
    pub threads: usize,
    /// Distance from the centre to sea level, in metres.
    radius_m: f64,
    /// The map's peak over [`REFERENCE_PEAK_M`]: what a height that the prototype wrote for 8 km
    /// ranges is multiplied by, so that "a range is 6 km" means "three quarters of the peak"
    /// whatever the relief is.
    scale: f64,
}

impl<'a> World<'a> {
    pub fn new(planet: &'a Planet, threads: usize) -> World<'a> {
        let map = planet.map();
        World {
            planet,
            map,
            threads: threads.max(1),
            radius_m: f64::from(map.radius()) / VOXELS_PER_METRE,
            scale: f64::from(map.relief().peak) / VOXELS_PER_METRE / REFERENCE_PEAK_M,
        }
    }

    /// Height above sea level, in metres, at a unit direction.
    pub fn height(&self, d: V3) -> f64 {
        self.map.elevation_at(d) / VOXELS_PER_METRE
    }

    /// `metres`, a height of the 8 km relief, as a height of this map's relief.
    pub fn relief(&self, metres: f64) -> f64 {
        metres * self.scale
    }

    /// Distance from the centre to sea level, in Voxels.
    pub fn sea_voxels(&self) -> f64 {
        f64::from(self.map.radius())
    }

    /// The direction `km` kilometres from `d` along `bearing` (radians clockwise from north).
    pub fn walk(&self, d: V3, bearing: f64, km: f64) -> V3 {
        let (east, north) = frame(d);
        let t = add(mul(north, bearing.cos()), mul(east, bearing.sin()));
        let a = km * 1000.0 / self.radius_m;
        norm(add(mul(d, a.cos()), mul(t, a.sin())))
    }

    /// The bearing of `to` from `from`.
    #[cfg(test)]
    pub fn bearing(&self, from: V3, to: V3) -> f64 {
        let (east, north) = frame(from);
        let t = add(to, mul(from, -dot(from, to)));
        dot(t, east).atan2(dot(t, north))
    }

    /// The distance along the surface between two unit directions, in km.
    pub fn km_between(&self, a: V3, b: V3) -> f64 {
        dot(a, b).clamp(-1.0, 1.0).acos() * self.radius_m / 1000.0
    }

    /// Area of the sphere, in km2.
    pub fn area_km2(&self) -> f64 {
        4.0 * std::f64::consts::PI * (self.radius_m / 1000.0).powi(2)
    }

    /// The bearings of eight evenly spaced headings from north, clockwise.
    pub fn headings(count: u32) -> impl Iterator<Item = f64> {
        (0..count).map(move |b| f64::from(b) * std::f64::consts::TAU / f64::from(count))
    }

    /// The point `alt` metres above sea level in direction `d`, in Voxels from the centre.
    pub fn above_sea(&self, d: V3, alt: f64) -> V3 {
        mul(norm(d), self.sea_voxels() + alt * VOXELS_PER_METRE)
    }

    /// The point `alt` metres above the map's elevation in direction `d`: for a camera that is
    /// hundreds of metres up, which the ground's detail (23 m) does not reach.
    pub fn above_map(&self, d: V3, alt: f64) -> V3 {
        self.above_sea(d, self.height(norm(d)) + alt)
    }

    /// The point `alt` metres above the ground of the Planet in direction `d` (the detail and all),
    /// or above the sea if the ground is under it: for a camera that stands on the ground.
    pub fn eye(&self, d: V3, alt: f64) -> V3 {
        let up = norm(d);
        let ground = self.planet.ground_height(mul(up, self.sea_voxels()));
        mul(
            up,
            self.sea_voxels() + ground.max(0.0) + alt * VOXELS_PER_METRE,
        )
    }
}

/// The nodes of the survey, with the height of the ground at each (metres) and the map's family
/// there (#290: what the landform model made the ground into).
pub struct Survey<'a> {
    pub world: &'a World<'a>,
    pub dirs: Vec<V3>,
    pub height: Vec<f64>,
    pub family: Vec<Family>,
    grid: Grid,
}

impl<'a> Survey<'a> {
    /// Surveys `world`: one node for each block of `STRIDE` x `STRIDE` texels of a face, in the
    /// order face, row, column, at the block's middle.
    pub fn new(world: &'a World<'a>) -> Survey<'a> {
        let size = world.map.size();
        let blocks = size.div_ceil(STRIDE);
        let count = 6 * (blocks * blocks) as usize;
        let at = |k: usize| {
            let block = (blocks * blocks) as usize;
            let (face, rest) = (k / block, k % block);
            let (j, i) = (rest / blocks as usize, rest % blocks as usize);
            let middle = |n: usize| (n as u32 * STRIDE + STRIDE / 2).min(size - 1);
            world.map.texel_direction(face, middle(i), middle(j))
        };
        let nodes: Vec<usize> = (0..count).collect();
        let dirs = machine::par_map(&nodes, PIECE, world.threads, |&k| at(k));
        let height = machine::par_map(&dirs, PIECE, world.threads, |&d| world.height(d));
        let family = machine::par_map(&dirs, PIECE, world.threads, |&d| world.map.sample(d).family);
        let grid = Grid::new(world, &dirs);
        Survey {
            world,
            dirs,
            height,
            family,
            grid,
        }
    }

    pub fn len(&self) -> usize {
        self.dirs.len()
    }

    /// The nodes within `km` of `d`, by index.
    pub fn near(&self, d: V3, km: f64) -> Vec<usize> {
        self.grid.near(self.world, &self.dirs, d, km)
    }

    /// The node for which `score` is greatest, with its score and what the score came with; the
    /// lowest index if two tie. `score` is asked about every node in `0..len`, on the world's
    /// threads in pieces of [`PIECE`] nodes, and it is the one place a search folds what the
    /// pieces found, in piece order. `None` from `score` (or a NaN) is a node that does not count.
    pub fn best<T: Send>(
        &self,
        len: usize,
        score: impl Fn(usize) -> Option<(f64, T)> + Sync,
    ) -> Option<(usize, f64, T)> {
        self.best_in(PIECE, len, score)
    }

    /// [`Survey::best`] in pieces of `piece` items: for a search whose items are dear, like a
    /// cave, so that the pieces are not too few to share between the threads.
    pub fn best_in<T: Send>(
        &self,
        piece: usize,
        len: usize,
        score: impl Fn(usize) -> Option<(f64, T)> + Sync,
    ) -> Option<(usize, f64, T)> {
        let piece = piece.max(1);
        let pieces = machine::par_pieces(len.div_ceil(piece), self.world.threads, |n| {
            let mut best: Option<(usize, f64, T)> = None;
            for k in n * piece..((n + 1) * piece).min(len) {
                if let Some((s, what)) = score(k)
                    && !s.is_nan()
                    && best.as_ref().is_none_or(|b| s > b.1)
                {
                    best = Some((k, s, what));
                }
            }
            best
        });
        let mut best: Option<(usize, f64, T)> = None;
        for found in pieces.into_iter().flatten() {
            if best.as_ref().is_none_or(|b| found.1 > b.1) {
                best = Some(found);
            }
        }
        best
    }
}

/// The nodes in cubes of [`CELL_KM`], for the nodes near a point: a dense table of the cubes in
/// the box round the Planet, each with its nodes in index order.
struct Grid {
    cells: i32,
    /// Where each cube's nodes start in `items`; one more than the cubes.
    start: Vec<u32>,
    items: Vec<u32>,
    /// Km from the centre to sea level, which a direction is scaled by.
    reach_km: f64,
}

impl Grid {
    fn new(world: &World, dirs: &[V3]) -> Grid {
        let reach_km = world.radius_m / 1000.0;
        let cells = (2.0 * reach_km / CELL_KM).ceil() as i32 + 1;
        let mut grid = Grid {
            cells,
            start: vec![0; (cells as usize).pow(3) + 1],
            items: vec![0; dirs.len()],
            reach_km,
        };
        // A counting sort, which keeps a cube's nodes in index order.
        let cube: Vec<usize> = dirs.iter().map(|&d| grid.cube_of(grid.coords(d))).collect();
        for &c in &cube {
            grid.start[c + 1] += 1;
        }
        for c in 0..grid.start.len() - 1 {
            grid.start[c + 1] += grid.start[c];
        }
        let mut next = grid.start.clone();
        for (k, &c) in cube.iter().enumerate() {
            grid.items[next[c] as usize] = k as u32;
            next[c] += 1;
        }
        grid
    }

    fn coords(&self, d: V3) -> [i32; 3] {
        d.map(|c| {
            (((c * self.reach_km + self.reach_km) / CELL_KM).floor() as i32)
                .clamp(0, self.cells - 1)
        })
    }

    fn cube_of(&self, [x, y, z]: [i32; 3]) -> usize {
        ((x * self.cells + y) * self.cells + z) as usize
    }

    fn near(&self, world: &World, dirs: &[V3], d: V3, km: f64) -> Vec<usize> {
        let angle = (km * 1000.0 / world.radius_m).min(3.0);
        let min_dot = angle.cos();
        let reach = (km / CELL_KM).ceil() as i32 + 1;
        let [cx, cy, cz] = self.coords(d);
        let range = |c: i32| (c - reach).max(0)..=(c + reach).min(self.cells - 1);
        let mut out = Vec::new();
        for x in range(cx) {
            for y in range(cy) {
                for z in range(cz) {
                    let cube = self.cube_of([x, y, z]);
                    let nodes = self.start[cube] as usize..self.start[cube + 1] as usize;
                    for &k in &self.items[nodes] {
                        if dot(dirs[k as usize], d) >= min_dot {
                            out.push(k as usize);
                        }
                    }
                }
            }
        }
        out.sort_unstable();
        out
    }
}
