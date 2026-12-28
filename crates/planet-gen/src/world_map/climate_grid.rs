//! The Climate grid (#320, #321, slice 3a of `docs/clouds.md`): the Climate at a coarser step
//! than the world map, about 2 km a cell, baked when the world map is built and what the Weather
//! is worked out from. A per-cell record holds the temperature, moisture, elevation, Landform
//! family, Biome, the moisture arriving on the band wind before rain-out and the uplift.
//!
//! **The grid is one fixed power-of-two cell count for a Planet's radius on every machine,** with
//! each cell at most 2 km, so every client sees the same sky (`docs/clouds.md`): 128 cells a face at
//! the 100 km home radius (98 304 cells, 768 KiB, 1.23 km cells), 256 at 320 km (393 216 cells,
//! 3.0 MiB), and 32 a face on the 40 km test Planet (the same physical cells). The floor and ceiling of the machine
//! are the weather maps' resolution and refresh rate ([`crate::weather::WeatherPlan`]), which do
//! not change the values at a place and time.
//!
//! The cells are filled in fixed pieces with `machine::par_fill` and are a pure function of the
//! world map's texels and Climate wind grid, so the grid is bit-identical at 1, 4 and all
//! threads (ADR 0003). Each cell averages the world-map texels it covers: temperature, moisture
//! and elevation are their means, and the Landform family and Biome are their majorities.

use brick_store::VOXELS_PER_METRE;
use machine::par_fill;

use super::climate::Grid as WindGrid;
use super::{ELEVATION_UNITS_PER_METRE, Family, PIECE, Texel, centre, join, locate, split};
use crate::biomes::{self, BiomeId};

/// One cell of the Climate grid. Eight bytes, packed for the grid's content hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClimateCell {
    /// Temperature in the Biome table's byte ([`crate::biomes::temperature_celsius`]).
    pub temperature: u8,
    /// Moisture of the ground, 0 to 1, in the table's byte
    /// ([`crate::biomes::moisture_share`]).
    pub moisture: u8,
    /// Relative humidity of the air arriving on the band wind before the ground rains it out,
    /// 0 to 1 as a byte.
    pub arriving: u8,
    /// The air's ascent along the band wind, 0 to 1 as a byte.
    pub uplift: u8,
    /// Elevation above sea level in the world map's units (25 cm).
    pub elevation: i16,
    /// The Landform family.
    pub family: Family,
    /// The Biome.
    pub biome: BiomeId,
}

impl ClimateCell {
    /// An empty cell, for a grid's vector before it is filled.
    pub(crate) const BLANK: ClimateCell = ClimateCell {
        temperature: 0,
        moisture: 0,
        arriving: 0,
        uplift: 0,
        elevation: 0,
        family: Family::Plains,
        biome: BiomeId(0),
    };

    pub fn temperature_celsius(self) -> f64 {
        biomes::temperature_celsius(self.temperature)
    }

    pub fn moisture_share(self) -> f64 {
        biomes::moisture_share(self.moisture)
    }

    pub fn arriving_share(self) -> f64 {
        f64::from(self.arriving) / 255.0
    }

    pub fn uplift_share(self) -> f64 {
        f64::from(self.uplift) / 255.0
    }

    pub fn elevation_metres(self) -> f64 {
        f64::from(self.elevation) / f64::from(ELEVATION_UNITS_PER_METRE)
    }

    pub(crate) fn encode(self) -> [u8; ClimateGrid::CELL_BYTES] {
        let [e0, e1] = self.elevation.to_le_bytes();
        [
            self.temperature,
            self.moisture,
            self.arriving,
            self.uplift,
            e0,
            e1,
            self.family.number(),
            self.biome.0,
        ]
    }
}

/// The Climate grid's fixed extent for a Planet's radius (each cell at most 2 km).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClimateGridPlan {
    cells_per_face: u32,
}

impl ClimateGridPlan {
    /// The Climate grid's largest cell size: 2 km (the cell count is one power of two).
    pub const CELL_METRES: f64 = 2_000.0;

    /// The fixed grid for a Planet of `radius_voxels` (each cell at most [`Self::CELL_METRES`]).
    pub fn for_radius(radius_voxels: i32) -> Self {
        Self::for_cell_metres(radius_voxels, Self::CELL_METRES)
    }

    /// A plan with `cells` along each cube face's edge: for tests and for a plan pinned by a
    /// caller.
    pub fn with_cells_per_face(cells_per_face: u32) -> Self {
        assert!(cells_per_face > 0, "a Climate grid needs at least one cell");
        Self { cells_per_face }
    }

    fn for_cell_metres(radius_voxels: i32, cell_m: f64) -> Self {
        let arc_m = f64::from(radius_voxels) / VOXELS_PER_METRE * std::f64::consts::FRAC_PI_2;
        let wanted = (arc_m / cell_m).ceil().max(1.0) as u32;
        let mut cells = 1u32;
        while cells < wanted {
            cells *= 2;
        }
        Self {
            cells_per_face: cells,
        }
    }

    pub fn cells_per_face(self) -> u32 {
        self.cells_per_face
    }

    pub fn total_cells(self) -> usize {
        6 * (self.cells_per_face as usize).pow(2)
    }

    /// The grid's bytes in memory and in the world map's cache.
    pub fn bytes(self) -> usize {
        self.total_cells() * ClimateGrid::CELL_BYTES
    }

    /// The nominal width of a cell in metres on a Planet of `radius_voxels`.
    pub fn cell_metres(self, radius_voxels: i32) -> f64 {
        let arc_m = f64::from(radius_voxels) / VOXELS_PER_METRE * std::f64::consts::FRAC_PI_2;
        arc_m / f64::from(self.cells_per_face)
    }
}

/// The baked Climate grid: six cube faces of `size` × `size` cells, `i` fastest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClimateGrid {
    size: u32,
    cells: Vec<ClimateCell>,
}

impl ClimateGrid {
    pub(crate) const CELL_BYTES: usize = 8;

    /// An empty grid of `plan`'s size (for a map before its grid is baked, and for decoding).
    pub(crate) fn empty(plan: ClimateGridPlan) -> Self {
        Self {
            size: plan.cells_per_face,
            cells: vec![ClimateCell::BLANK; plan.total_cells()],
        }
    }

    #[cfg(test)]
    pub(crate) fn from_cells(size: u32, cells: Vec<ClimateCell>) -> Self {
        assert_eq!(cells.len(), 6 * (size as usize).pow(2));
        Self { size, cells }
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    pub fn cells(&self) -> &[ClimateCell] {
        &self.cells
    }

    /// The cell `(face, i, j)`: `i` and `j` below [`ClimateGrid::size`].
    pub fn cell(&self, face: usize, i: u32, j: u32) -> ClimateCell {
        assert!(face < 6 && i < self.size && j < self.size);
        self.cells[join(self.size, face, i, j)]
    }

    /// The cell containing `direction` (the nearest cell centre; the cube's faces meet without a
    /// seam).
    pub(crate) fn at(&self, direction: [f64; 3]) -> ClimateCell {
        let (face, i, j) = locate(self.size, direction);
        self.cell(face, i, j)
    }

    /// The unit direction of the centre of cell `(face, i, j)`.
    pub fn direction_at(&self, face: usize, i: u32, j: u32) -> [f64; 3] {
        centre(self.size, face, i, j)
    }

    /// FNV-1a hash of the grid's size and every cell's bytes, face by face, row by row.
    pub fn content_hash(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for word in self
            .size
            .to_le_bytes()
            .into_iter()
            .chain(self.cells.iter().flat_map(|c| c.encode().into_iter()))
        {
            hash = (hash ^ u64::from(word)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    }

    /// Bakes the grid from the world map's `texels` and the Climate wind grid, in fixed pieces
    /// with [`par_fill`], so the same at any thread count. A cell averages the texels it covers.
    pub(crate) fn bake(
        texels: &(dyn Fn(usize) -> Texel + Sync),
        map_size: u32,
        wind: &WindGrid,
        plan: ClimateGridPlan,
        threads: usize,
    ) -> ClimateGrid {
        let mut grid = ClimateGrid::empty(plan);
        let size = grid.size;
        let exact = map_size.is_multiple_of(size);
        let scale = if exact { (map_size / size).max(1) } else { 0 };
        let samples = if exact {
            scale.min(8)
        } else {
            map_size.div_ceil(size).clamp(1, 8)
        };
        par_fill(&mut grid.cells, PIECE, threads, |index| {
            let (face, i, j) = split(size, index);
            let mut avg = CellAverage::default();
            if exact {
                for sy in 0..samples {
                    let tj = j * scale + sy * scale / samples;
                    for sx in 0..samples {
                        let ti = i * scale + sx * scale / samples;
                        avg.add(texels(join(map_size, face, ti, tj)));
                    }
                }
            } else {
                for sy in 0..samples {
                    let raw_b = (2.0 * (f64::from(j) + (f64::from(sy) + 0.5) / f64::from(samples))
                        / f64::from(size))
                        - 1.0;
                    for sx in 0..samples {
                        let raw_a = (2.0
                            * (f64::from(i) + (f64::from(sx) + 0.5) / f64::from(samples))
                            / f64::from(size))
                            - 1.0;
                        let direction = direction_at_raw(face, raw_a, raw_b);
                        let (tf, ti, tj) = locate(map_size, direction);
                        avg.add(texels(join(map_size, tf, ti, tj)));
                    }
                }
            }
            let direction = centre(size, face, i, j);
            let arriving = biomes::moisture_byte(wind.arriving_at(direction));
            let uplift = (wind.uplift_at(direction).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            ClimateCell {
                temperature: avg.temperature(),
                moisture: avg.moisture(),
                arriving,
                uplift,
                elevation: avg.elevation(),
                family: avg.family(),
                biome: avg.biome(),
            }
        });
        grid
    }
}

/// The running means and majorities of the world-map texels under one Climate cell.
struct CellAverage {
    count: u64,
    temperature: u64,
    moisture: u64,
    elevation: i64,
    families: [u32; 7],
    biomes: [BiomeId; 64],
    biome_counts: [u32; 64],
    biome_len: usize,
}

impl Default for CellAverage {
    fn default() -> Self {
        Self {
            count: 0,
            temperature: 0,
            moisture: 0,
            elevation: 0,
            families: [0; 7],
            biomes: [BiomeId(0); 64],
            biome_counts: [0; 64],
            biome_len: 0,
        }
    }
}

impl CellAverage {
    fn add(&mut self, texel: Texel) {
        self.count += 1;
        self.temperature += u64::from(texel.temperature);
        self.moisture += u64::from(texel.moisture);
        self.elevation += i64::from(texel.elevation);
        self.families[usize::from(texel.family.number())] += 1;
        for k in 0..self.biome_len {
            if self.biomes[k] == texel.biome {
                self.biome_counts[k] += 1;
                return;
            }
        }
        debug_assert!(self.biome_len < self.biomes.len());
        self.biomes[self.biome_len] = texel.biome;
        self.biome_counts[self.biome_len] = 1;
        self.biome_len += 1;
    }

    fn round_unsigned(&self, sum: u64) -> u8 {
        ((sum + self.count / 2) / self.count) as u8
    }

    fn temperature(&self) -> u8 {
        self.round_unsigned(self.temperature)
    }

    fn moisture(&self) -> u8 {
        self.round_unsigned(self.moisture)
    }

    fn elevation(&self) -> i16 {
        let count = self.count as i64;
        let rounded = if self.elevation >= 0 {
            (self.elevation + count / 2) / count
        } else {
            -((-self.elevation + count / 2) / count)
        };
        rounded as i16
    }

    fn family(&self) -> Family {
        let mut best = 0usize;
        for k in 1..self.families.len() {
            if self.families[k] > self.families[best] {
                best = k;
            }
        }
        Family::from_number(best as u8).unwrap_or(Family::Plains)
    }

    fn biome(&self) -> BiomeId {
        let order = |id| crate::biomes::table().get(id).blend_order;
        let mut best = 0usize;
        for k in 1..self.biome_len {
            if self.biome_counts[k] > self.biome_counts[best]
                || (self.biome_counts[k] == self.biome_counts[best]
                    && order(self.biomes[k]) < order(self.biomes[best]))
            {
                best = k;
            }
        }
        self.biomes[best]
    }
}

/// The unit direction on `face` from the unwarped cube coordinates `(a, b)` in `[-1, 1]`, the
/// same mapping the world map's texel centres use.
fn direction_at_raw(face: usize, a: f64, b: f64) -> [f64; 3] {
    let [n, u, v] = super::FACES[face].map(|axis| axis.map(f64::from));
    let (a, b) = (super::warp(a), super::warp(b));
    let cube: [f64; 3] = std::array::from_fn(|k| n[k] + a * u[k] + b * v[k]);
    let length = (cube[0] * cube[0] + cube[1] * cube[1] + cube[2] * cube[2]).sqrt();
    cube.map(|c| c / length)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_map::climate::Grid;
    use crate::world_map::{Extra, NO_LAKE, NO_RECEIVER, TEST_RADIUS, Texel};

    fn texel(temperature: u8, moisture: u8, elevation: i16, family: Family, biome: u8) -> Texel {
        Texel {
            elevation,
            erosion: 0,
            biome: BiomeId(biome),
            temperature,
            moisture,
            extra: Extra::default(),
            family,
            variant: 0,
            rough: 0,
            drainage: 0,
            receiver: NO_RECEIVER,
            flow: 0,
            lake: NO_LAKE,
        }
    }

    #[test]
    fn a_cell_averages_its_texels_and_takes_the_majority_family_and_biome() {
        // A 2-texel map with a 1-cell grid: the cell covers the four texels of its face.
        let map_size = 2u32;
        let mut texels = vec![texel(0, 0, 0, Family::Plains, 0); 6 * 4];
        let samples = [
            texel(10, 100, 100, Family::Range, 1),
            texel(20, 200, 300, Family::Range, 1),
            texel(30, 200, 300, Family::Range, 1),
            texel(20, 100, 100, Family::Plains, 0),
        ];
        for (k, t) in samples.into_iter().enumerate() {
            texels[join(map_size, 0, k as u32 % 2, k as u32 / 2)] = t;
        }
        let heights: Vec<i16> = texels.iter().map(|t| t.elevation).collect();
        let wind = Grid::build(
            &|i| heights[i],
            map_size,
            TEST_RADIUS,
            1,
            crate::world_map::scaling::Scaling::of(TEST_RADIUS).climate,
        );
        let grid = ClimateGrid::bake(
            &|i| texels[i],
            map_size,
            &wind,
            ClimateGridPlan::with_cells_per_face(1),
            1,
        );
        let cell = grid.cell(0, 0, 0);
        assert_eq!(cell.temperature, 20, "mean of 10, 20, 30, 20");
        assert_eq!(cell.moisture, 150, "mean of 100, 200, 200, 100");
        assert_eq!(cell.elevation, 200, "mean of 100, 300, 300, 100");
        assert_eq!(cell.family, Family::Range, "three of four");
        assert_eq!(cell.biome, BiomeId(1), "three of four");
    }
}
