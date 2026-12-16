//! The Climate grid (#320, #321, slice 3a of `docs/clouds.md`): the Climate at a coarser step
//! than the world map, about 2 km a cell, baked when the world map is built and what the Weather
//! is worked out from. A per-cell record holds the temperature, moisture, elevation, Landform
//! family, Biome, the moisture arriving on the band wind before rain-out and the uplift.
//!
//! **The extent is the machine's, with a floor and a ceiling** (`AGENTS.md`, "Use the whole
//! machine"): the low-end profile gets 4 km cells (128 a face of the 320 km Planet, 0.8 MiB), an
//! ordinary machine 2 km (256 a face, 3.0 MiB), and a big one (12 threads and 24 GiB) 1 km (512 a
//! face, 12.0 MiB). The size is rounded to a power of two a face, and the test Planet's faces
//! are an eighth of the real Planet's, so its cells are the same physical sizes.
//!
//! The cells are filled in fixed pieces with `machine::par_fill` and the cells are a pure
//! function of the world map's texels and Climate wind grid, so the grid is bit-identical at 1, 4
//! and all threads (ADR 0003).

use brick_store::VOXELS_PER_METRE;
use machine::par_fill;

use super::climate::Grid as WindGrid;
use super::{ELEVATION_UNITS_PER_METRE, Family, PIECE, Texel, centre, join, locate, split};
use crate::biomes::{self, BiomeId};

/// One cell of the Climate grid. Eight bytes, stored packed in the world map's cache.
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

    pub(crate) fn decode(bytes: &[u8; ClimateGrid::CELL_BYTES]) -> Option<ClimateCell> {
        let family = Family::from_number(bytes[6])?;
        let biome = BiomeId(bytes[7]);
        if !biomes::table().contains(biome) {
            return None;
        }
        Some(ClimateCell {
            temperature: bytes[0],
            moisture: bytes[1],
            arriving: bytes[2],
            uplift: bytes[3],
            elevation: i16::from_le_bytes([bytes[4], bytes[5]]),
            family,
            biome,
        })
    }
}

/// How the Climate grid is sized for a machine and a Planet's radius.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClimateGridPlan {
    cells_per_face: u32,
}

impl ClimateGridPlan {
    /// The low-end floor's cell size: 4 km.
    pub const FLOOR_CELL_METRES: f64 = 4_000.0;
    /// An ordinary machine's cell size: 2 km.
    pub const DEFAULT_CELL_METRES: f64 = 2_000.0;
    /// The ceiling's cell size: 1 km.
    pub const CEILING_CELL_METRES: f64 = 1_000.0;
    /// The threads and memory that make a machine the ceiling's (as the cloud shadow plan's and
    /// the cloud controller's classes).
    pub const CEILING_THREADS: usize = 12;
    pub const CEILING_MEMORY: u64 = 24 * machine::GIB;

    /// The plan for a machine: the floor's 4 km cells on the low end, 2 km on an ordinary
    /// machine, and 1 km on one with 12 threads and 24 GiB free.
    pub fn for_machine(profile: &machine::Profile, radius_voxels: i32) -> Self {
        let cell_m = if profile.is_low_end() {
            Self::FLOOR_CELL_METRES
        } else if profile.threads >= Self::CEILING_THREADS && profile.memory >= Self::CEILING_MEMORY
        {
            Self::CEILING_CELL_METRES
        } else {
            Self::DEFAULT_CELL_METRES
        };
        Self::for_cell_metres(radius_voxels, cell_m)
    }

    /// The floor's extent for a Planet of `radius_voxels`.
    pub fn floor(radius_voxels: i32) -> Self {
        Self::for_cell_metres(radius_voxels, Self::FLOOR_CELL_METRES)
    }

    /// The ceiling's extent for a Planet of `radius_voxels`.
    pub fn ceiling(radius_voxels: i32) -> Self {
        Self::for_cell_metres(radius_voxels, Self::CEILING_CELL_METRES)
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

/// The baked 2 km Climate grid: six cube faces of `size` × `size` cells, `i` fastest.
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
    /// with [`par_fill`], so the same at any thread count.
    pub(crate) fn bake(
        texels: &[Texel],
        map_size: u32,
        wind: &WindGrid,
        plan: ClimateGridPlan,
        threads: usize,
    ) -> ClimateGrid {
        let mut grid = ClimateGrid::empty(plan);
        let size = grid.size;
        par_fill(&mut grid.cells, PIECE, threads, |index| {
            let (face, i, j) = split(size, index);
            let direction = centre(size, face, i, j);
            let (tf, ti, tj) = locate(map_size, direction);
            let texel = texels[join(map_size, tf, ti, tj)];
            let arriving = biomes::moisture_byte(wind.arriving_at(direction));
            let uplift = (wind.uplift_at(direction).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            ClimateCell {
                temperature: texel.temperature,
                moisture: texel.moisture,
                arriving,
                uplift,
                elevation: texel.elevation,
                family: texel.family,
                biome: texel.biome,
            }
        });
        grid
    }
}
